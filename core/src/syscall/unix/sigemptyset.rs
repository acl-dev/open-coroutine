use libc::{c_int, sigset_t};

impl_unpreemptive_syscall!(
    SigemptysetSyscall,
    SigemptysetSyscallFacade,
    RawSigemptysetSyscall,
    sigemptyset(set: *mut sigset_t) -> c_int
);
