use libc::{c_int, pthread_t};

impl_unpreemptive_syscall!(
    PthreadKillSyscall,
    PthreadKillSyscallFacade -> RawPthreadKillSyscall
    impl_facade!(PthreadKillSyscallFacade),
    impl_raw!(RawPthreadKillSyscall),
    pthread_kill(thread: pthread_t, sig: c_int) -> c_int
);
