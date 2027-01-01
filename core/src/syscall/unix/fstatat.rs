use libc::{c_char, c_int};

impl_unpreemptive_syscall!(
    FstatatSyscall,
    FstatatSyscallFacade -> RawFstatatSyscall
    impl_facade!(FstatatSyscallFacade),
    impl_raw!(RawFstatatSyscall),
    fstatat(dirfd: c_int, pathname: *const c_char, buf: *mut libc::stat, flags: c_int) -> c_int
);
