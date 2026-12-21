use libc::{c_char, c_int};

impl_unpreemptive_syscall!(
    LstatPathSyscall,
    LstatPathSyscallFacade,
    RawLstatPathSyscall,
    lstat(path: *const c_char, buf: *mut libc::stat) -> c_int
);
