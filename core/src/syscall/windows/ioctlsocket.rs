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
        let syscall = SyscallName::ioctlsocket;
        // Keep the same ownership rules as `impl_facade!`: a nested
        // ioctlsocket must not overwrite or clear the outer syscall's state.
        if crate::common::reentrancy::is_guarded() {
            return self.inner.ioctlsocket(fd, cmd, argp);
        }
        let Some(co) = SchedulableCoroutine::current() else {
            return self.inner.ioctlsocket(fd, cmd, argp);
        };
        info!("enter syscall {}", syscall);
        let owned = if CoroutineState::Running == co.state() {
            co.syscall((), syscall, SyscallState::Executing)
                .inspect_err(|_| {
                    error!("{} change to syscall {} {:?} failed !",
                        co.name(), syscall, SyscallState::Executing
                    );
                })
                .is_ok()
        } else {
            false
        };
        let r = self.inner.ioctlsocket(fd, cmd, argp);
        if owned && co.running().is_err() {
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
