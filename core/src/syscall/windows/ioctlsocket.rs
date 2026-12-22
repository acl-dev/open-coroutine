use std::ffi::{c_int, c_uint};
use windows_sys::Win32::Networking::WinSock::SOCKET;

impl_unpreemptive_syscall!(
    IoctlsocketSyscall,
    IoctlsocketSyscallFacade,
    NioIoctlsocketSyscall,
    RawIoctlsocketSyscall,
    ioctlsocket(fd: SOCKET, cmd: c_int, argp: *mut c_uint) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioIoctlsocketSyscall<I: IoctlsocketSyscall> {
    inner: I,
}

impl<I: IoctlsocketSyscall> IoctlsocketSyscall for NioIoctlsocketSyscall<I> {
    extern "system" fn ioctlsocket(
        &self,
        fd: SOCKET,
        cmd: c_int,
        argp: *mut c_uint,
    ) -> c_int {
        let r = self.inner.ioctlsocket(fd, cmd, argp);
        if 0 == r {
            let non_blocking = unsafe { *argp } != 0;
            crate::common::fd_info::set_non_blocking_cache(fd, non_blocking);
        }
        r
    }
}
