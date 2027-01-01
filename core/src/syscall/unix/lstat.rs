use libc::{c_char, c_int};

impl_unpreemptive_syscall!(
    LstatPathSyscall,
    LstatPathSyscallFacade -> RawLstatPathSyscall
    impl_facade!(LstatPathSyscallFacade),
    impl_raw!(RawLstatPathSyscall),
    lstat(path: *const c_char, buf: *mut libc::stat) -> c_int
);
