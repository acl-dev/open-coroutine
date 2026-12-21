use std::ffi::{c_char, c_int};

impl_unpreemptive_syscall!(
    RmdirSyscall,
    RmdirSyscallFacade,
    RawRmdirSyscall,
    rmdir(path: *const c_char) -> c_int
);
