use std::ffi::{c_char, c_int};

impl_unpreemptive_syscall!(
    RmdirSyscall,
    RmdirSyscallFacade -> RawRmdirSyscall
    impl_facade!(RmdirSyscallFacade),
    impl_raw!(RawRmdirSyscall),
    rmdir(path: *const c_char) -> c_int
);
