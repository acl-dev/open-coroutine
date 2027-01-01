use crate::common::now;
use crate::io::EventLoops;
use crate::common::fd::{is_blocking, set_blocking, set_non_blocking, get_send_time_limit};
use crate::syscall::{reset_errno, set_errno};
use std::ffi::c_int;
use std::io::Error;
use windows_sys::Win32::Networking::WinSock::{getpeername, getsockopt, SO_ERROR, SOCKADDR, SOCKET, SOL_SOCKET, WSAEALREADY, WSAEINPROGRESS, WSAEINTR, WSAETIMEDOUT, WSAEWOULDBLOCK};

impl_unpreemptive_syscall!(
    ConnectSyscall,
    ConnectSyscallFacade -> NioConnectSyscall -> RawConnectSyscall
    impl_facade!(ConnectSyscallFacade),
    NioConnectSyscall,
    impl_raw!(RawConnectSyscall),
    connect(fd: SOCKET, address: *const SOCKADDR, len: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioConnectSyscall<I: ConnectSyscall> {
    inner: I,
}

impl<I: ConnectSyscall> ConnectSyscall for NioConnectSyscall<I> {
    fn connect(
        &self,
        fd: SOCKET,
        address: *const SOCKADDR,
        len: c_int,
    ) -> c_int {
        if crate::syscall::is_bypass() {
            return self.inner.connect(fd, address, len);
        }
        let blocking = is_blocking(fd);
        if blocking {
            set_non_blocking(fd);
        }
        let start_time = now();
        let mut left_time = get_send_time_limit(fd);
        let mut r = self.inner.connect(fd, address, len);
        while left_time > 0 {
            if r == 0 {
                reset_errno();
                break;
            }
            let errno = Error::last_os_error().raw_os_error();
            if errno == Some(WSAEINPROGRESS) || errno == Some(WSAEALREADY) || errno == Some(WSAEWOULDBLOCK) {
                //阻塞，直到写事件发生
                left_time = start_time
                    .saturating_add(get_send_time_limit(fd))
                    .saturating_sub(now());
                let wait_time = std::time::Duration::from_nanos(left_time)
                    .min(crate::common::constants::SLICE);
                if EventLoops::wait_write_event(
                    fd.try_into().expect("overflow"),
                    Some(wait_time)
                ).is_err() {
                    break;
                }
                unsafe {
                    let mut address = std::mem::zeroed();
                    let mut address_len = c_int::try_from(size_of_val(&address)).expect("overflow");
                    r = getpeername(fd, &raw mut address, &raw mut address_len);
                }
                let connected = r == 0;
                let mut err = 0;
                unsafe {
                    let mut len = c_int::try_from(size_of_val(&err)).expect("overflow");
                    r = getsockopt(
                        fd,
                        SOL_SOCKET,
                        SO_ERROR,
                        std::ptr::addr_of_mut!(err).cast::<u8>(),
                        &raw mut len,
                    );
                }
                if r != 0 {
                    r = -1;
                    break;
                }
                if err != 0 {
                    set_errno(err);
                    r = -1;
                    break;
                }
                if !connected {
                    set_errno(WSAEINPROGRESS.try_into().expect("overflow"));
                    r = -1;
                }
            } else if errno != Some(WSAEINTR) {
                break;
            }
        }
        if r == -1 && Error::last_os_error().raw_os_error() == Some(WSAETIMEDOUT) {
            set_errno(WSAEINPROGRESS.try_into().expect("overflow"));
        }
        if blocking {
            set_blocking(fd);
        }
        r
    }
}
