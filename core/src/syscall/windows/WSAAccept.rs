use std::ffi::c_int;
use windows_sys::Win32::Networking::WinSock::{LPCONDITIONPROC, SOCKADDR, SOCKET};

impl_unpreemptive_syscall!(
    WSAAcceptSyscall,
    WSAAcceptSyscallFacade -> #[cfg(all(windows, feature = "completion_io"))] IocpWSAAcceptSyscall -> NioWSAAcceptSyscall -> RawWSAAcceptSyscall
    impl_facade!(WSAAcceptSyscallFacade),
    impl_iocp_read!(IocpWSAAcceptSyscall),
    impl_nio_accept!(NioWSAAcceptSyscall),
    impl_raw!(RawWSAAcceptSyscall),
    WSAAccept(
        fd: SOCKET,
        address: *mut SOCKADDR,
        address_len: *mut c_int,
        lpfncondition: LPCONDITIONPROC,
        dwcallbackdata: usize
    ) -> SOCKET
);
