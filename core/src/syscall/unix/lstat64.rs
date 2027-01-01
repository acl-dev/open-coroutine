use libc::{c_char, c_int};

impl_unpreemptive_syscall!(
    Lstat64PathSyscall,
    Lstat64PathSyscallFacade -> RawLstat64PathSyscall
    impl_facade!(Lstat64PathSyscallFacade),
    impl_raw!(RawLstat64PathSyscall),
    lstat64(path: *const c_char, buf: *mut libc::stat64) -> c_int
);
