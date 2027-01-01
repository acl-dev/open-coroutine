use std::ffi::c_int;
use windows_sys::Win32::Networking::WinSock::{SOCKET, WSAEVENT};

impl_unpreemptive_syscall!(
    WSAEventSelectSyscall,
    WSAEventSelectSyscallFacade -> NioWSAEventSelectSyscall -> RawWSAEventSelectSyscall
    impl_facade!(WSAEventSelectSyscallFacade),
    NioWSAEventSelectSyscall,
    impl_raw!(RawWSAEventSelectSyscall),
    WSAEventSelect(s: SOCKET, heventobject: WSAEVENT, lnetworkevents: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioWSAEventSelectSyscall<I: WSAEventSelectSyscall> {
    inner: I,
}

impl<I: WSAEventSelectSyscall> WSAEventSelectSyscall for NioWSAEventSelectSyscall<I> {
    fn WSAEventSelect(
        &self,
        s: SOCKET,
        heventobject: WSAEVENT,
        lnetworkevents: c_int,
    ) -> c_int {
        let r = self.inner.WSAEventSelect(s, heventobject, lnetworkevents);
        // WinSock switches the socket to non-blocking mode on success,
        // regardless of lnetworkevents (including 0 to disable the event).
        if r == 0 {
            crate::common::fd::set_is_non_blocking(s, true);
        }
        r
    }
}
