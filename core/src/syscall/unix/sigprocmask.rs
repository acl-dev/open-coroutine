use libc::{c_int, sigset_t};

impl_unpreemptive_syscall!(
    SigprocmaskSyscall,
    SigprocmaskSyscallFacade,
    RawSigprocmaskSyscall,
    sigprocmask(how: c_int, set: *const sigset_t, oldset: *mut sigset_t) -> c_int
);
