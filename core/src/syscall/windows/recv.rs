use std::ffi::c_int;
use windows_sys::core::PSTR;
use windows_sys::Win32::Networking::WinSock::{SEND_RECV_FLAGS, SOCKET};

impl_unpreemptive_syscall!(
    RecvSyscall,
    RecvSyscallFacade -> #[cfg(all(windows, feature = "completion_io"))] IocpRecvSyscall -> NioRecvSyscall -> RawRecvSyscall
    impl_facade!(RecvSyscallFacade),
    impl_iocp_read!(IocpRecvSyscall),
    impl_nio_read_buf!(NioRecvSyscall),
    impl_raw!(RawRecvSyscall),
    recv(fd: SOCKET, buf: PSTR, len: c_int, flags: SEND_RECV_FLAGS) -> c_int
);
