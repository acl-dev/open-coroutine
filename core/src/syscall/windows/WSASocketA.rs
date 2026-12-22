use std::ffi::{c_int, c_uint};
use windows_sys::Win32::Networking::WinSock::{
    IPPROTO, SOCKET, WINSOCK_SOCKET_TYPE, WSAPROTOCOL_INFOA,
};

impl_unpreemptive_syscall!(
    WSASocketASyscall,
    WSASocketASyscallFacade,
    NioWSASocketASyscall,
    RawWSASocketASyscall,
    WSASocketA(
        domain: c_int,
        ty: WINSOCK_SOCKET_TYPE,
        protocol: IPPROTO,
        lpprotocolinfo: *const WSAPROTOCOL_INFOA,
        g: c_uint,
        dw_flags: c_uint
    ) -> SOCKET
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioWSASocketASyscall<I: WSASocketASyscall> {
    inner: I,
}

impl<I: WSASocketASyscall> WSASocketASyscall for NioWSASocketASyscall<I> {
    extern "system" fn WSASocketA(
        &self,
        domain: c_int,
        ty: WINSOCK_SOCKET_TYPE,
        protocol: IPPROTO,
        lpprotocolinfo: *const WSAPROTOCOL_INFOA,
        g: c_uint,
        dw_flags: c_uint,
    ) -> SOCKET {
        #[cfg(all(windows, feature = "iocp"))]
        let dw_flags = dw_flags | windows_sys::Win32::Networking::WinSock::WSA_FLAG_OVERLAPPED;
        let r = self.inner.WSASocketA(
            domain,
            ty,
            protocol,
            lpprotocolinfo,
            g,
            dw_flags,
        );
        #[cfg(all(windows, feature = "iocp"))]
        if windows_sys::Win32::Networking::WinSock::INVALID_SOCKET != r {
            _ = crate::io::operator::OVERLAPPED_SOCKETS.insert(r);
        }
        r
    }
}
