use libc::c_int;

impl_unpreemptive_syscall!(
    SigactionSyscall,
    SigactionSyscallFacade,
    RawSigactionSyscall,
    sigaction(signum: c_int, act: *const libc::sigaction, oldact: *mut libc::sigaction) -> c_int
);
