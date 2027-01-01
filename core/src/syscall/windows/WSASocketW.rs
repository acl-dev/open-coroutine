use std::ffi::{c_int, c_uint};
use windows_sys::Win32::Networking::WinSock::{
    IPPROTO, SOCKET, WINSOCK_SOCKET_TYPE, WSAPROTOCOL_INFOW,
};

impl_unpreemptive_syscall!(
    WSASocketWSyscall,
    WSASocketWSyscallFacade -> NioWSASocketWSyscall -> RawWSASocketWSyscall
    impl_facade!(WSASocketWSyscallFacade),
    NioWSASocketWSyscall,
    impl_raw!(RawWSASocketWSyscall),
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
        cfg_if::cfg_if! {
            if #[cfg(all(windows, feature = "completion_io"))] {
                if windows_sys::Win32::Networking::WinSock::INVALID_SOCKET != r {
                    _ = crate::common::fd::set_is_socket(r);
                    _ = crate::io::operator::OVERLAPPED_SOCKETS.insert(r);
                }
            } else {
                if windows_sys::Win32::Networking::WinSock::INVALID_SOCKET != r {
                    _ = crate::common::fd::set_is_socket(r);
                }
            }
        }
        r
    }
}
