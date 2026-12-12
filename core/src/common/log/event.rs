//! Wakeup primitive for the log writer thread.
//!
//! A self-pipe (unix) or auto-reset event (windows) avoids
//! `pthread_cond_timedwait`, which the hook interposes, and keeps the wakeup
//! valid inside the logger's own syscall-free path.

#[cfg(unix)]
mod imp {
    use crate::common::constants;
    use std::io;
    use std::os::fd::RawFd;
    use std::time::Duration;

    /// A pipe used as a level-triggered wakeup.
    #[derive(Debug)]
    pub(crate) struct Event {
        read: RawFd,
        write: RawFd,
    }

    fn set_flags(fd: RawFd) -> io::Result<()> {
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            if flags < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
                return Err(io::Error::last_os_error());
            }
            let flags = libc::fcntl(fd, libc::F_GETFD);
            if flags < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) < 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    impl Event {
        pub(crate) fn new() -> io::Result<Self> {
            let mut fds = [0_i32; 2];
            if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
                return Err(io::Error::last_os_error());
            }
            let [read, write] = fds;
            if let Err(error) = set_flags(read).and_then(|()| set_flags(write)) {
                _ = unsafe { (*constants::unix::close)(read) };
                _ = unsafe { (*constants::unix::close)(write) };
                return Err(error);
            }
            Ok(Self { read, write })
        }

        pub(crate) fn notify(&self) {
            let byte = [1_u8];
            loop {
                let written = unsafe {
                    (*constants::unix::write)(self.write, byte.as_ptr().cast(), byte.len())
                };
                if written >= 0 {
                    return;
                }
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(libc::EAGAIN) {
                    // A wakeup is already pending.
                    return;
                }
                if error.raw_os_error() != Some(libc::EINTR) {
                    return;
                }
            }
        }

        pub(crate) fn wait(&self, timeout: Duration) {
            let timeout = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
            let mut pollfd = libc::pollfd {
                fd: self.read,
                events: libc::POLLIN,
                revents: 0,
            };
            loop {
                let ready = unsafe { (*constants::unix::poll)(&raw mut pollfd, 1, timeout) };
                if ready >= 0 {
                    break;
                }
                if io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                    break;
                }
            }
            let mut buf = [0_u8; 128];
            loop {
                let read = unsafe {
                    (*constants::unix::read)(self.read, buf.as_mut_ptr().cast(), buf.len())
                };
                if read > 0 {
                    continue;
                }
                break;
            }
        }
    }

    impl Drop for Event {
        fn drop(&mut self) {
            _ = unsafe { (*constants::unix::close)(self.read) };
            _ = unsafe { (*constants::unix::close)(self.write) };
        }
    }
}

#[cfg(windows)]
mod imp {
    use crate::common::constants;
    use std::io;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};

    /// An auto-reset event.
    #[derive(Debug)]
    pub(crate) struct Event {
        handle: HANDLE,
    }

    unsafe impl Send for Event {}
    unsafe impl Sync for Event {}

    impl Event {
        pub(crate) fn new() -> io::Result<Self> {
            let handle = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
            if handle.is_null() {
                Err(io::Error::last_os_error())
            } else {
                Ok(Self { handle })
            }
        }

        pub(crate) fn notify(&self) {
            _ = unsafe { SetEvent(self.handle) };
        }

        pub(crate) fn wait(&self, timeout: Duration) {
            let timeout = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
            _ = unsafe { WaitForSingleObject(self.handle, timeout) };
        }
    }

    impl Drop for Event {
        fn drop(&mut self) {
            _ = unsafe { (*constants::windows::CloseHandle)(self.handle) };
        }
    }
}

pub(crate) use imp::Event;

#[cfg(test)]
mod tests {
    use super::Event;
    use std::time::Duration;

    #[test]
    fn wait_returns_immediately_after_notify() -> std::io::Result<()> {
        let event = Event::new()?;
        event.notify();
        event.wait(Duration::from_secs(5));
        // A timed wait with no pending notification still returns.
        event.wait(Duration::from_millis(1));
        Ok(())
    }
}
