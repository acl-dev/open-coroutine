use std::ffi::c_int;
use windows_sys::core::PCSTR;
use windows_sys::Win32::Networking::WinSock::{SEND_RECV_FLAGS, SOCKET};

impl_unpreemptive_syscall!(
    SendSyscall,
    SendSyscallFacade -> #[cfg(all(windows, feature = "completion_io"))] IocpSendSyscall -> NioSendSyscall -> RawSendSyscall
    impl_facade!(SendSyscallFacade),
    impl_iocp_write!(IocpSendSyscall),
    impl_nio_write_buf!(NioSendSyscall),
    impl_raw!(RawSendSyscall),
    send(fd: SOCKET, buf: PCSTR, len: c_int, flags: SEND_RECV_FLAGS) -> c_int
);
