impl_unpreemptive_syscall!(
    DispatchTimeSyscall,
    DispatchTimeSyscallFacade,
    RawDispatchTimeSyscall,
    dispatch_time(when: u64, delta: i64) -> u64
);
