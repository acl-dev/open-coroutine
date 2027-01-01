use libc::{c_int, sigset_t};

impl_unpreemptive_syscall!(
    PthreadSigmaskSyscall,
    PthreadSigmaskSyscallFacade -> RawPthreadSigmaskSyscall
    impl_facade!(PthreadSigmaskSyscallFacade),
    impl_raw!(RawPthreadSigmaskSyscall),
    pthread_sigmask(how: c_int, set: *const sigset_t, oldset: *mut sigset_t) -> c_int
);
