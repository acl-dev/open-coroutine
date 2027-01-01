use std::ffi::c_int;
use windows_sys::Win32::Networking::WinSock::SOCKET;

impl_unpreemptive_syscall!(
    ListenSyscall,
    ListenSyscallFacade -> RawListenSyscall
    impl_facade!(ListenSyscallFacade),
    impl_raw!(RawListenSyscall),
    listen(fd: SOCKET, backlog: c_int) -> c_int
);
