use libc::mode_t;
use std::ffi::{c_char, c_int};

impl_unpreemptive_syscall!(
    MkdirSyscall,
    MkdirSyscallFacade -> RawMkdirSyscall
    impl_facade!(MkdirSyscallFacade),
    impl_raw!(RawMkdirSyscall),
    mkdir(path: *const c_char, mode: mode_t) -> c_int
);
