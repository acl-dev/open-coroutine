use crate::common::constants::windows;
use std::ffi::c_int;
use windows_sys::Win32::Networking::WinSock::SOCKET;

trait ClosesocketSyscall {
    extern "system" fn closesocket(&self, s: SOCKET) -> c_int;
}

impl_syscall!(ClosesocketSyscallFacade, RawClosesocketSyscall,
    closesocket(s: SOCKET) -> c_int
);

impl_facade!(ClosesocketSyscallFacade, ClosesocketSyscall,
    closesocket(s: SOCKET) -> c_int
);

/// Raw layer plus bookkeeping cleanup. `closesocket` is the only point where
/// a `SOCKET` value stops being valid, and Windows recycles socket values —
/// a stale entry would let a recycled non-overlapped socket pass the IOCP
/// eligibility check or inherit a stale non-blocking flag / timeout.
#[repr(C)]
#[derive(Debug, Copy, Clone, Default)]
struct RawClosesocketSyscall {}

impl ClosesocketSyscall for RawClosesocketSyscall {
    extern "system" fn closesocket(&self, s: SOCKET) -> c_int {
        // Invoke the original entry point resolved once in
        // `constants::windows` — the minhook trampoline registered by
        // open-coroutine-hook, or the direct import when unhooked.
        let r = unsafe { (*windows::closesocket)(s) };
        if r == 0 {
            _ = super::NON_BLOCKING.remove(&s);
            _ = super::SEND_TIME_LIMIT.remove(&s);
            _ = super::RECV_TIME_LIMIT.remove(&s);
            #[cfg(feature = "iocp")]
            {
                _ = crate::net::operator::OVERLAPPED_SOCKETS.remove(&s);
                _ = crate::net::operator::BOUND_SOCKETS.remove(&s);
            }
        }
        r
    }
}
