use std::ffi::c_int;

impl_unpreemptive_syscall!(
    ListenSyscall,
    ListenSyscallFacade,
    RawListenSyscall,
    listen(fd: c_int, backlog: c_int) -> c_int
);
