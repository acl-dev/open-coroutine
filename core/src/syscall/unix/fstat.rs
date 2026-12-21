use libc::c_int;

impl_unpreemptive_syscall!(
    FstatFdSyscall,
    FstatFdSyscallFacade,
    RawFstatFdSyscall,
    fstat(fildes: c_int, buf: *mut libc::stat) -> c_int
);
