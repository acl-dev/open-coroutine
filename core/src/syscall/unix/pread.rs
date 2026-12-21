use libc::{off_t, size_t, ssize_t};
use std::ffi::{c_int, c_void};

impl_unpreemptive_syscall!(
    PreadSyscall,
    PreadSyscallFacade,
    impl_io_uring_read!(IoUringPreadSyscall),
    impl_nio_read_buf!(NioPreadSyscall),
    RawPreadSyscall,
    pread(fd: c_int, buf: *mut c_void, len: size_t, offset: off_t) -> ssize_t
);
