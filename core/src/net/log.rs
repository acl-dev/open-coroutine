/// Writes log lines straight to stdout through unhooked OS entry points,
/// bypassing std's `Stdout` `ReentrantLock` and buffering. The lock is backed
/// by a hooked primitive on macOS (`pthread_mutex_t`) and Windows
/// (`WaitOnAddress` when contended), and logging from inside a hooked syscall
/// facade must not acquire any hooked lock: logging a state transition while
/// `pthread_mutex_lock` is being dispatched would otherwise re-enter the same
/// non-recursive mutex and deadlock.
#[cfg(feature = "log")]
#[derive(Debug, Copy, Clone, Default)]
pub struct RawStdout;

#[cfg(all(feature = "log", unix))]
impl std::io::Write for RawStdout {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        use std::io::{Error, ErrorKind};
        let mut written = 0;
        while written < buf.len() {
            let n = unsafe {
                (*crate::common::constants::unix::write)(
                    libc::STDOUT_FILENO,
                    buf[written..].as_ptr().cast(),
                    buf.len() - written,
                )
            };
            if n < 0 {
                let e = Error::last_os_error();
                if e.kind() == ErrorKind::Interrupted {
                    continue;
                }
                return Err(e);
            }
            if n == 0 {
                return Err(Error::new(ErrorKind::WriteZero, "failed to write log"));
            }
            written += n.cast_unsigned();
        }
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(all(feature = "log", windows))]
impl std::io::Write for RawStdout {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        use std::io::{Error, ErrorKind};
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::System::Console::{
            GetConsoleMode, GetStdHandle, STD_OUTPUT_HANDLE, WriteConsoleW,
        };

        if buf.is_empty() {
            return Ok(0);
        }
        let handle = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            // Detached console: match std's no-op behavior.
            return Ok(buf.len());
        }

        let mut mode = 0;
        if unsafe { GetConsoleMode(handle, &raw mut mode) } != 0 {
            // Console handles consume UTF-16 through `WriteConsoleW`; writing
            // UTF-8 bytes via `WriteFile` depends on the console code page and
            // is wrong on older Windows versions.
            let text = String::from_utf8_lossy(buf);
            let utf16: Vec<u16> = text.encode_utf16().collect();
            let mut written = 0;
            while written < utf16.len() {
                let mut n = 0u32;
                let ok = unsafe {
                    WriteConsoleW(
                        handle,
                        utf16[written..].as_ptr(),
                        u32::try_from(utf16.len() - written).unwrap_or(u32::MAX),
                        &raw mut n,
                        std::ptr::null(),
                    )
                };
                if ok == 0 {
                    return Err(Error::last_os_error());
                }
                if n == 0 {
                    return Err(Error::new(ErrorKind::WriteZero, "failed to write log"));
                }
                written += usize::try_from(n).expect("console write count overflow");
            }
            return Ok(buf.len());
        }

        let mut written = 0;
        while written < buf.len() {
            let remaining = buf.len() - written;
            let chunk = u32::try_from(remaining).unwrap_or(u32::MAX);
            let mut n = 0u32;
            let ok = unsafe {
                (*crate::common::constants::windows::WriteFile)(
                    handle,
                    buf[written..].as_ptr(),
                    chunk,
                    &raw mut n,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(Error::last_os_error());
            }
            if n == 0 {
                return Err(Error::new(ErrorKind::WriteZero, "failed to write log"));
            }
            written += usize::try_from(n).expect("WriteFile count overflow");
        }
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
