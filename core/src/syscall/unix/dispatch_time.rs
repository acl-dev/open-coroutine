impl_unpreemptive_syscall!(
    DispatchTimeSyscall,
    DispatchTimeSyscallFacade -> RawDispatchTimeSyscall
    impl_facade!(DispatchTimeSyscallFacade),
    impl_raw!(RawDispatchTimeSyscall),
    dispatch_time(when: u64, delta: i64) -> u64
);
