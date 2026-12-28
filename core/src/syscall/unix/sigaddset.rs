use libc::{c_int, sigset_t};

impl_unpreemptive_syscall!(
    SigaddsetSyscall,
    SigaddsetSyscallFacade,
    RawSigaddsetSyscall,
    sigaddset(set: *mut sigset_t, signum: c_int) -> c_int
);
