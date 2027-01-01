use libc::{c_int, sigset_t};

impl_unpreemptive_syscall!(
    SigprocmaskSyscall,
    SigprocmaskSyscallFacade -> RawSigprocmaskSyscall
    impl_facade!(SigprocmaskSyscallFacade),
    impl_raw!(RawSigprocmaskSyscall),
    sigprocmask(how: c_int, set: *const sigset_t, oldset: *mut sigset_t) -> c_int
);
