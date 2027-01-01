use libc::{c_char, c_int};

impl_unpreemptive_syscall!(
    Fstatat64Syscall,
    Fstatat64SyscallFacade -> RawFstatat64Syscall
    impl_facade!(Fstatat64SyscallFacade),
    impl_raw!(RawFstatat64Syscall),
    fstatat64(dirfd: c_int, pathname: *const c_char, buf: *mut libc::stat64, flags: c_int) -> c_int
);
