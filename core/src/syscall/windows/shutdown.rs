use crate::io::EventLoops;
use crate::syscall::set_errno;
use std::ffi::c_int;
use windows_sys::Win32::Networking::WinSock::{SOCKET, WINSOCK_SHUTDOWN_HOW, SD_RECEIVE, SD_SEND, SD_BOTH, WSAEINVAL};

impl_unpreemptive_syscall!(
    ShutdownSyscall,
    ShutdownSyscallFacade -> NioShutdownSyscall -> RawShutdownSyscall
    impl_facade!(ShutdownSyscallFacade),
    NioShutdownSyscall,
    impl_raw!(RawShutdownSyscall),
    shutdown(fd: SOCKET, how: WINSOCK_SHUTDOWN_HOW) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioShutdownSyscall<I: ShutdownSyscall> {
    inner: I,
}

impl<I: ShutdownSyscall> ShutdownSyscall for NioShutdownSyscall<I> {
    fn shutdown(
        &self,
        fd: SOCKET,
        how: WINSOCK_SHUTDOWN_HOW,
    ) -> c_int {
        if crate::syscall::is_bypass() {
            return self.inner.shutdown(fd, how);
        }
        {
            let fd = fd.try_into().expect("overflow");
            _ = match how {
                SD_RECEIVE => EventLoops::del_read_event(fd),
                SD_SEND => EventLoops::del_write_event(fd),
                SD_BOTH => EventLoops::del_event(fd),
                _ => {
                    set_errno(WSAEINVAL.try_into().expect("overflow"));
                    return -1;
                }
            };
        }
        self.inner.shutdown(fd, how)
    }
}
