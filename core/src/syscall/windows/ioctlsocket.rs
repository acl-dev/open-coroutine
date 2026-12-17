use crate::common::constants::{CoroutineState, SyscallName, SyscallState};
use crate::scheduler::SchedulableCoroutine;
use crate::syscall::windows::NON_BLOCKING;
use crate::{error, info};
use std::ffi::{c_int, c_uint};
use windows_sys::Win32::Networking::WinSock::SOCKET;

trait IoctlsocketSyscall {
    extern "system" fn ioctlsocket(
        &self,
        fd: SOCKET,
        cmd: c_int,
        argp: *mut c_uint,
    ) -> c_int;
}

impl_syscall!(IoctlsocketSyscallFacade, NioIoctlsocketSyscall, RawIoctlsocketSyscall,
    ioctlsocket(fd: SOCKET, cmd: c_int, argp: *mut c_uint) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct IoctlsocketSyscallFacade<I: IoctlsocketSyscall> {
    inner: I,
}

impl<I: IoctlsocketSyscall> IoctlsocketSyscall for IoctlsocketSyscallFacade<I> {
    extern "system" fn ioctlsocket(
        &self,
        fd: SOCKET,
        cmd: c_int,
        argp: *mut c_uint,
    ) -> c_int {
        if !crate::syscall::should_dispatch() {
            return unsafe { (*crate::common::constants::windows::ioctlsocket)(fd, cmd, argp) };
        }
        let _guard = crate::syscall::DispatchGuard::new();
        let syscall = SyscallName::ioctlsocket;
        info!("enter syscall {}", syscall);
        if let Some(co) = SchedulableCoroutine::current() {
            _ = co.syscall((), syscall, SyscallState::Executing);
        }
        let r = self.inner.ioctlsocket(fd, cmd, argp);
        if let Some(co) = SchedulableCoroutine::current()
            && let CoroutineState::Syscall((), SyscallName::ioctlsocket, SyscallState::Executing) =
                co.state()
            && co.running().is_err()
        {
            error!("{} change to running state failed !", co.name());
        }
        info!("exit syscall {}", syscall);
        r
    }
}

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
            if 0 == unsafe { *argp } {
                _ = NON_BLOCKING.remove(&fd);
            } else {
                _ = NON_BLOCKING.insert(fd);
            }
        }
        r
    }
}

impl_raw!(RawIoctlsocketSyscall, IoctlsocketSyscall,
    ioctlsocket(fd: SOCKET, cmd: c_int, argp: *mut c_uint) -> c_int
);
