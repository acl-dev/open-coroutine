use std::ffi::c_int;
use windows_sys::Win32::Networking::WinSock::SOCKET;

impl_unpreemptive_syscall!(
    ClosesocketSyscall,
    ClosesocketSyscallFacade,
    NioClosesocketSyscall,
    RawClosesocketSyscall,
    closesocket(s: SOCKET) -> c_int
);

/// Raw layer plus bookkeeping cleanup. `closesocket` is the only point where
/// a `SOCKET` value stops being valid, and Windows recycles socket values —
/// a stale entry would let a recycled non-overlapped socket pass the IOCP
/// eligibility check or inherit a stale non-blocking flag / timeout.
#[repr(C)]
#[derive(Debug, Copy, Clone, Default)]
struct NioClosesocketSyscall<I: ClosesocketSyscall>  {
    inner: I,
}

impl<I: ClosesocketSyscall> ClosesocketSyscall for NioClosesocketSyscall<I>  {
    fn closesocket(&self, s: SOCKET) -> c_int {
        // Invoke the original entry point resolved once in
        // `constants::windows` — the minhook trampoline registered by
        // open-coroutine-hook, or the direct import when unhooked.
        let r = self.inner.closesocket(s);
        if r == 0 {
            let fd = s.into();
            _ = crate::common::fd::NON_BLOCKING.remove(&fd);
            _ = crate::common::fd::SEND_TIME_LIMIT.remove(&fd);
            _ = crate::common::fd::RECV_TIME_LIMIT.remove(&fd);
            #[cfg(feature = "completion_io")]
            {
                _ = crate::io::operator::OVERLAPPED_SOCKETS.remove(&s);
                _ = crate::io::operator::BOUND_SOCKETS.remove(&s);
            }
        }
        r
    }
}
