use std::ffi::c_int;
use windows_sys::Win32::Networking::WinSock::{SOCKET, WSAPROTOCOL_INFOW};

impl_unpreemptive_syscall!(
    WSADuplicateSocketWSyscall,
    WSADuplicateSocketWSyscallFacade -> RawWSADuplicateSocketWSyscall
    impl_facade!(WSADuplicateSocketWSyscallFacade),
    impl_raw!(RawWSADuplicateSocketWSyscall),
    WSADuplicateSocketW(
        s: SOCKET,
        dwprocessid: u32,
        lpprotocolinfo: *mut WSAPROTOCOL_INFOW
    ) -> c_int
);
