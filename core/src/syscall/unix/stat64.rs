use libc::{c_char, c_int};

impl_unpreemptive_syscall!(
    Stat64PathSyscall,
    Stat64PathSyscallFacade -> RawStat64PathSyscall
    impl_facade!(Stat64PathSyscallFacade),
    impl_raw!(RawStat64PathSyscall),
    stat64(path: *const c_char, buf: *mut libc::stat64) -> c_int
);
