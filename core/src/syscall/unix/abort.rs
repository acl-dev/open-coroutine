impl_unpreemptive_syscall!(
    AbortSyscall,
    AbortSyscallFacade,
    RawAbortSyscall,
    abort() -> !
);
