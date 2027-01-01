use libc::c_int;

impl_unpreemptive_syscall!(
    Fstat64FdSyscall,
    Fstat64FdSyscallFacade -> RawFstat64FdSyscall
    impl_facade!(Fstat64FdSyscallFacade),
    impl_raw!(RawFstat64FdSyscall),
    fstat64(fildes: c_int, buf: *mut libc::stat64) -> c_int
);
