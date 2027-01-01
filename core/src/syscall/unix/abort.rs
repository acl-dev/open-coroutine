impl_unpreemptive_syscall!(
    AbortSyscall,
    AbortSyscallFacade -> RawAbortSyscall
    impl_facade!(AbortSyscallFacade),
    impl_raw!(RawAbortSyscall),
    abort() -> !
);
