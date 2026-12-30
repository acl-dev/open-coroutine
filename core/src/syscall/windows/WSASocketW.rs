use std::ffi::{c_int, c_uint};
use windows_sys::Win32::Networking::WinSock::{
    IPPROTO, SOCKET, WINSOCK_SOCKET_TYPE, WSAPROTOCOL_INFOW,
};

impl_unpreemptive_syscall!(
    WSASocketWSyscall,
    WSASocketWSyscallFacade,
    RecordWSASocketWSyscall,
    NioWSASocketWSyscall,
    RawWSASocketWSyscall,
    WSASocketW(
        domain: c_int,
        ty: WINSOCK_SOCKET_TYPE,
        protocol: IPPROTO,
        lpprotocolinfo: *const WSAPROTOCOL_INFOW,
        g: c_uint,
        dw_flags: c_uint
    ) -> SOCKET
);

impl_record_socket!(
    RecordWSASocketWSyscall,
    WSASocketWSyscall,
    WSASocketW(
        domain: c_int,
        ty: WINSOCK_SOCKET_TYPE,
        protocol: IPPROTO,
        lpprotocolinfo: *const WSAPROTOCOL_INFOW,
        g: c_uint,
        dw_flags: c_uint
    ) -> SOCKET
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioWSASocketWSyscall<I: WSASocketWSyscall> {
    inner: I,
}

impl<I: WSASocketWSyscall> WSASocketWSyscall for NioWSASocketWSyscall<I> {
    fn WSASocketW(
        &self,
        domain: c_int,
        ty: WINSOCK_SOCKET_TYPE,
        protocol: IPPROTO,
        lpprotocolinfo: *const WSAPROTOCOL_INFOW,
        g: c_uint,
        dw_flags: c_uint,
    ) -> SOCKET {
        #[cfg(all(windows, feature = "completion_io"))]
        let dw_flags = dw_flags | windows_sys::Win32::Networking::WinSock::WSA_FLAG_OVERLAPPED;
        let r = self.inner.WSASocketW(
            domain,
            ty,
            protocol,
            lpprotocolinfo,
            g,
            dw_flags,
        );
        #[cfg(all(windows, feature = "completion_io"))]
        if windows_sys::Win32::Networking::WinSock::INVALID_SOCKET != r {
            _ = crate::io::operator::OVERLAPPED_SOCKETS.insert(r);
        }
        r
    }
}
