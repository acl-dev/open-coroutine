use std::ffi::{c_int, c_uint};
use windows_sys::Win32::Networking::WinSock::{QOS, SOCKADDR, SOCKET, WSABUF};

impl_unpreemptive_syscall!(
    WSAJoinLeafSyscall,
    WSAJoinLeafSyscallFacade,
    RawWSAJoinLeafSyscall,
    WSAJoinLeaf(
        s: SOCKET,
        name: *const SOCKADDR,
        namelen: c_int,
        lpcallerdata: *const WSABUF,
        lpcalleedata: *mut WSABUF,
        lpsqos: *const QOS,
        lpgqos: *const QOS,
        dwflags: c_uint
    ) -> SOCKET
);
