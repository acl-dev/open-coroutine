use std::ffi::c_int;
use windows_sys::core::PCSTR;
use windows_sys::Win32::Networking::WinSock::{SEND_RECV_FLAGS, SOCKET};

trait SendSyscall {
    extern "system" fn send(
        &self,
        fd: SOCKET,
        buf: PCSTR,
        len: c_int,
        flags: SEND_RECV_FLAGS,
    ) -> c_int;
}

impl_syscall!(SendSyscallFacade, IocpSendSyscall, NioSendSyscall, RawSendSyscall,
    send(fd: SOCKET, buf: PCSTR, len: c_int, flags: SEND_RECV_FLAGS) -> c_int
);

impl_facade!(SendSyscallFacade, SendSyscall,
    send(fd: SOCKET, buf: PCSTR, len: c_int, flags: SEND_RECV_FLAGS) -> c_int
);

impl_iocp_write!(IocpSendSyscall, SendSyscall,
    send(fd: SOCKET, buf: PCSTR, len: c_int, flags: SEND_RECV_FLAGS) -> c_int
);

impl_nio_write_buf!(NioSendSyscall, SendSyscall,
    send(fd: SOCKET, buf: PCSTR, len: c_int, flags: SEND_RECV_FLAGS) -> c_int
);

impl_raw!(RawSendSyscall, SendSyscall,
    send(fd: SOCKET, buf: PCSTR, len: c_int, flags: SEND_RECV_FLAGS) -> c_int
);
