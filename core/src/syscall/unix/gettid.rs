use libc::pid_t;

impl_unpreemptive_syscall!(
    GettidSyscall,
    GettidSyscallFacade -> RawGettidSyscall
    impl_facade!(GettidSyscallFacade),
    impl_raw!(RawGettidSyscall),
    gettid() -> pid_t
);
