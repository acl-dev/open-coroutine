use libc::{c_int, sigset_t};

impl_unpreemptive_syscall!(
    SigaddsetSyscall,
    SigaddsetSyscallFacade -> RawSigaddsetSyscall
    impl_facade!(SigaddsetSyscallFacade),
    impl_raw!(RawSigaddsetSyscall),
    sigaddset(set: *mut sigset_t, signum: c_int) -> c_int
);
