use std::ffi::c_int;
use windows_sys::core::PSTR;
use windows_sys::Win32::Networking::WinSock::{SEND_RECV_FLAGS, SOCKET};

impl_unpreemptive_syscall!(
    RecvSyscall,
    RecvSyscallFacade,
    impl_iocp_read!(IocpRecvSyscall),
    impl_nio_read_buf!(NioRecvSyscall),
    RawRecvSyscall,
    recv(fd: SOCKET, buf: PSTR, len: c_int, flags: SEND_RECV_FLAGS) -> c_int
);
