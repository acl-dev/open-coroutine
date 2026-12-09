use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::IO::OVERLAPPED;

trait ReadFileSyscall {
    extern "system" fn ReadFile(
        &self,
        hfile: HANDLE,
        lpbuffer: *mut u8,
        nnumberofbytestoread: u32,
        lpnumberofbytesread: *mut u32,
        lpoverlapped: *mut OVERLAPPED,
    ) -> BOOL;
}

impl_syscall!(ReadFileSyscallFacade, IocpReadFileSyscall, NioReadFileSyscall, RawReadFileSyscall,
    ReadFile(
        hfile: HANDLE,
        lpbuffer: *mut u8,
        nnumberofbytestoread: u32,
        lpnumberofbytesread: *mut u32,
        lpoverlapped: *mut OVERLAPPED
    ) -> BOOL
);

impl_facade!(ReadFileSyscallFacade, ReadFileSyscall,
    ReadFile(
        hfile: HANDLE,
        lpbuffer: *mut u8,
        nnumberofbytestoread: u32,
        lpnumberofbytesread: *mut u32,
        lpoverlapped: *mut OVERLAPPED
    ) -> BOOL
);

#[repr(C)]
#[derive(Debug, Default)]
#[cfg(all(windows, feature = "iocp"))]
struct IocpReadFileSyscall<I: ReadFileSyscall> {
    inner: I,
}

#[cfg(all(windows, feature = "iocp"))]
impl<I: ReadFileSyscall> ReadFileSyscall for IocpReadFileSyscall<I> {
    extern "system" fn ReadFile(
        &self,
        hfile: HANDLE,
        lpbuffer: *mut u8,
        nnumberofbytestoread: u32,
        lpnumberofbytesread: *mut u32,
        lpoverlapped: *mut OVERLAPPED,
    ) -> BOOL {
        use crate::common::constants::{CoroutineState, SyscallState};
        use crate::scheduler::{SchedulableCoroutine, SchedulableSuspender};

        // A caller-provided OVERLAPPED keeps the real asynchronous
        // semantics, and handles not opened with FILE_FLAG_OVERLAPPED
        // (e.g. CreatePipe) cannot take overlapped submissions at all.
        if !lpoverlapped.is_null()
            || !crate::net::operator::OVERLAPPED_HANDLES.contains(&(hfile as usize))
        {
            return self.inner.ReadFile(
                hfile,
                lpbuffer,
                nnumberofbytestoread,
                lpnumberofbytesread,
                lpoverlapped,
            );
        }
        match crate::net::EventLoops::ReadFile(hfile, lpbuffer, nnumberofbytestoread) {
            Ok(arc) => {
                if let Some(co) = SchedulableCoroutine::current()
                    && let CoroutineState::Syscall((), syscall, SyscallState::Executing) =
                        co.state()
                {
                    // File operations carry no socket timeout; a synchronous
                    // ReadFile may block indefinitely, so the deadline is
                    // effectively infinite.
                    let new_state = SyscallState::Suspend(u64::MAX);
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
                                windows_sys::Win32::Foundation::ERROR_TIMEOUT,
                            );
                            return 0;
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
                    return 0;
                }
                if !lpnumberofbytesread.is_null() {
                    unsafe {
                        *lpnumberofbytesread =
                            u32::try_from(syscall_result).expect("bytes overflow");
                    }
                }
                1
            }
            // The handle is tracked as overlapped-capable, so an operator
            // failure is a genuine submission error — report it instead of
            // falling back, which would fail with ERROR_INVALID_PARAMETER on
            // the real overlapped handle anyway.
            Err(e) => {
                crate::syscall::set_errno(
                    e.raw_os_error()
                        .and_then(|e| u32::try_from(e).ok())
                        .unwrap_or(windows_sys::Win32::Foundation::ERROR_INVALID_PARAMETER),
                );
                0
            }
        }
    }
}

/// Files have no NIO emulation: untracked handles and caller-managed
/// overlapped pass straight through to the real syscall.
#[repr(C)]
#[derive(Debug, Default)]
struct NioReadFileSyscall<I: ReadFileSyscall> {
    inner: I,
}

impl<I: ReadFileSyscall> ReadFileSyscall for NioReadFileSyscall<I> {
    extern "system" fn ReadFile(
        &self,
        hfile: HANDLE,
        lpbuffer: *mut u8,
        nnumberofbytestoread: u32,
        lpnumberofbytesread: *mut u32,
        lpoverlapped: *mut OVERLAPPED,
    ) -> BOOL {
        self.inner.ReadFile(
            hfile,
            lpbuffer,
            nnumberofbytestoread,
            lpnumberofbytesread,
            lpoverlapped,
        )
    }
}

impl_raw!(RawReadFileSyscall, ReadFileSyscall,
    ReadFile(
        hfile: HANDLE,
        lpbuffer: *mut u8,
        nnumberofbytestoread: u32,
        lpnumberofbytesread: *mut u32,
        lpoverlapped: *mut OVERLAPPED
    ) -> BOOL
);
