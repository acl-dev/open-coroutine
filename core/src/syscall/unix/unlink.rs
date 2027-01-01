use std::ffi::{c_char, c_int};

impl_unpreemptive_syscall!(
    UnlinkSyscall,
    UnlinkSyscallFacade -> RawUnlinkSyscall
    impl_facade!(UnlinkSyscallFacade),
    impl_raw!(RawUnlinkSyscall),
    unlink(path: *const c_char) -> c_int
);
