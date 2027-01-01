use std::convert::TryInto;
use std::ffi::c_int;
use windows_sys::Win32::Networking::WinSock::{SOCKADDR, SOCKET};

impl_unpreemptive_syscall!(
    AcceptSyscall,
    AcceptSyscallFacade -> #[cfg(all(windows, feature = "completion_io"))] IocpAcceptSyscall -> NioAcceptSyscall -> RawAcceptSyscall
    impl_facade!(AcceptSyscallFacade),
    IocpAcceptSyscall,
    impl_nio_accept!(NioAcceptSyscall),
    impl_raw!(RawAcceptSyscall),
    accept(fd: SOCKET, address: *mut SOCKADDR, address_len: *mut c_int) -> SOCKET
);

#[repr(C)]
#[derive(Debug, Default)]
#[cfg(all(windows, feature = "completion_io"))]
struct IocpAcceptSyscall<I: AcceptSyscall> {
    inner: I,
}

#[cfg(all(windows, feature = "completion_io"))]
impl<I: AcceptSyscall> AcceptSyscall for IocpAcceptSyscall<I> {
    fn accept(
        &self,
        fd: SOCKET,
        address: *mut SOCKADDR,
        address_len: *mut c_int
    ) -> SOCKET {
        use crate::common::constants::{CoroutineState, SyscallState};
        use crate::scheduler::{SchedulableCoroutine, SchedulableSuspender};
        use windows_sys::Win32::Networking::WinSock::{INVALID_SOCKET, getsockopt, SOL_SOCKET, SO_PROTOCOL_INFO, WSAPROTOCOL_INFOW};

        if crate::syscall::is_bypass() {
            return self.inner.accept(fd, address, address_len);
        }
        if let Ok(arc) = crate::io::EventLoops::accept(fd, address, address_len) {
            if let Some(co) = SchedulableCoroutine::current()
                && let CoroutineState::Syscall((), syscall, SyscallState::Executing) = co.state()
            {
                let new_state = SyscallState::Suspend(
                    crate::common::now()
                        .saturating_add(crate::common::fd::get_recv_time_limit(fd))
                );
                if co.syscall((), syscall, new_state).is_err() {
                    crate::error!(
                        "{} change to syscall {} {} failed !",
                        co.name(), syscall, new_state
                    );
                }
            }
            if let Some(suspender) = SchedulableSuspender::current() {
                suspender.suspend();
                //回来的时候，系统调用已经执行完了
            }
            if let Some(co) = SchedulableCoroutine::current()
                && let CoroutineState::Syscall((), syscall, syscall_state) = co.state()
            {
                match syscall_state {
                    SyscallState::Timeout => {
                        crate::syscall::set_errno(
                            windows_sys::Win32::Networking::WinSock::WSAETIMEDOUT
                                .try_into()
                                .expect("errno overflow"),
                        );
                        return INVALID_SOCKET;
                    }
                    SyscallState::Callback => {
                        let new_state = SyscallState::Executing;
                        if co.syscall((), syscall, new_state).is_err() {
                            crate::error!(
                                "{} change to syscall {} {} failed !",
                                co.name(), syscall, new_state
                            );
                        }
                    }
                    _ => {}
                }
            }
            let (lock, cvar) = &*arc;
            let syscall_result = cvar
                .wait_while(lock.lock().expect("lock failed"),
                            |&mut result| result.is_none()
                )
                .expect("lock failed")
                .expect("no syscall result");
            if syscall_result < 0 {
                crate::syscall::set_errno((-syscall_result).try_into().expect("errno overflow"));
                return INVALID_SOCKET;
            }
            unsafe {
                let mut sock_info: WSAPROTOCOL_INFOW = std::mem::zeroed();
                let mut sock_info_len = size_of::<WSAPROTOCOL_INFOW>()
                    .try_into()
                    .expect("sock_info_len overflow");
                if getsockopt(
                    fd,
                    SOL_SOCKET,
                    SO_PROTOCOL_INFO,
                    std::ptr::from_mut(&mut sock_info).cast(),
                    &raw mut sock_info_len,
                ) != 0
                {
                    return INVALID_SOCKET;
                }
                (*address).sa_family = sock_info.iAddressFamily.try_into().expect("iAddressFamily overflow");
            }
            let r = SOCKET::try_from(syscall_result).expect("overflow");
            _ = crate::common::fd::set_is_socket(r);
            return r;
        }
        self.inner.accept(fd, address, address_len)
    }
}
