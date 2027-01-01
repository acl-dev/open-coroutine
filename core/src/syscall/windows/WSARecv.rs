use std::ffi::{c_int, c_uint};
use windows_sys::Win32::Networking::WinSock::{LPWSAOVERLAPPED_COMPLETION_ROUTINE, SOCKET, WSABUF};
use windows_sys::Win32::System::IO::OVERLAPPED;

impl_unpreemptive_syscall!(
    WSARecvSyscall,
    WSARecvSyscallFacade -> #[cfg(all(windows, feature = "completion_io"))] IocpWSARecvSyscall -> NioWSARecvSyscall -> RawWSARecvSyscall
    impl_facade!(WSARecvSyscallFacade),
    IocpWSARecvSyscall,
    impl_nio_read_iovec!(NioWSARecvSyscall),
    impl_raw!(RawWSARecvSyscall),
    WSARecv(
        fd: SOCKET,
        buf: *const WSABUF,
        dwbuffercount: c_uint,
        lpnumberofbytesrecvd: *mut c_uint,
        lpflags: *mut c_uint,
        lpoverlapped: *mut OVERLAPPED,
        lpcompletionroutine: LPWSAOVERLAPPED_COMPLETION_ROUTINE
    ) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
#[cfg(all(windows, feature = "completion_io"))]
struct IocpWSARecvSyscall<I: WSARecvSyscall> {
    inner: I,
}

#[cfg(all(windows, feature = "completion_io"))]
impl<I: WSARecvSyscall> WSARecvSyscall for IocpWSARecvSyscall<I> {
    fn WSARecv(
        &self,
        fd: SOCKET,
        buf: *const WSABUF,
        dwbuffercount: c_uint,
        lpnumberofbytesrecvd: *mut c_uint,
        lpflags: *mut c_uint,
        lpoverlapped: *mut OVERLAPPED,
        lpcompletionroutine: LPWSAOVERLAPPED_COMPLETION_ROUTINE,
    ) -> c_int {
        use crate::common::constants::{CoroutineState, SyscallState};
        use crate::scheduler::{SchedulableCoroutine, SchedulableSuspender};

        if crate::syscall::is_bypass() {
            return self.inner.WSARecv(
                fd,
                buf,
                dwbuffercount,
                lpnumberofbytesrecvd,
                lpflags,
                lpoverlapped,
                lpcompletionroutine,
            );
        }
        if let Ok(arc) = crate::io::EventLoops::WSARecv(
            fd,
            buf,
            dwbuffercount,
            lpnumberofbytesrecvd,
            lpflags,
            lpoverlapped,
            lpcompletionroutine,
        ) {
            if let Some(co) = SchedulableCoroutine::current()
                && let CoroutineState::Syscall((), syscall, SyscallState::Executing) = co.state()
            {
                let new_state = SyscallState::Suspend(
                    crate::common::now()
                        .saturating_add(crate::common::fd::get_recv_time_limit(fd)),
                );
                if co.syscall((), syscall, new_state).is_err() {
                    crate::error!(
                        "{} change to syscall {} {} failed !",
                        co.name(),
                        syscall,
                        new_state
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
                            return -1;
                        }
                        SyscallState::Callback => {
                            let new_state = SyscallState::Executing;
                            if co.syscall((), syscall, new_state).is_err() {
                                crate::error!(
                                    "{} change to syscall {} {} failed !",
                                    co.name(),
                                    syscall,
                                    new_state
                                );
                            }
                        }
                        _ => {}
                }
            }
            let (lock, cvar) = &*arc;
            let syscall_result = cvar
                .wait_while(lock.lock().expect("lock failed"), |&mut result| {
                    result.is_none()
                })
                .expect("lock failed")
                .expect("no syscall result");
            if syscall_result < 0 {
                crate::syscall::set_errno(
                    (-syscall_result).try_into().expect("errno overflow"),
                );
                return -1;
            }
            // WSARecv reports the transferred byte count through
            // `lpnumberofbytesrecvd` and returns 0 on success.
            if !lpnumberofbytesrecvd.is_null() {
                unsafe {
                    *lpnumberofbytesrecvd =
                        c_uint::try_from(syscall_result).expect("bytes overflow");
                }
            }
            return 0;
        }
        self.inner.WSARecv(
            fd,
            buf,
            dwbuffercount,
            lpnumberofbytesrecvd,
            lpflags,
            lpoverlapped,
            lpcompletionroutine,
        )
    }
}
