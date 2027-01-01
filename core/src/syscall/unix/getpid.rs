use libc::pid_t;

impl_unpreemptive_syscall!(
    GetpidSyscall,
    GetpidSyscallFacade -> RawGetpidSyscall
    impl_facade!(GetpidSyscallFacade),
    impl_raw!(RawGetpidSyscall),
    getpid() -> pid_t
);
