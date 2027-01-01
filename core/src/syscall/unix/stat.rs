use libc::{c_char, c_int};

impl_unpreemptive_syscall!(
    StatPathSyscall,
    StatPathSyscallFacade -> RawStatPathSyscall
    impl_facade!(StatPathSyscallFacade),
    impl_raw!(RawStatPathSyscall),
    stat(path: *const c_char, buf: *mut libc::stat) -> c_int
);
