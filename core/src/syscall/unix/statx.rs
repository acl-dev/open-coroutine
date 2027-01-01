use libc::{c_char, c_int};

impl_unpreemptive_syscall!(
    StatxSyscall,
    StatxSyscallFacade -> RawStatxSyscall
    impl_facade!(StatxSyscallFacade),
    impl_raw!(RawStatxSyscall),
    statx(
        dirfd: c_int,
        pathname: *const c_char,
        flags: c_int,
        mask: libc::c_uint,
        statxbuf: *mut libc::statx,
    ) -> c_int
);
