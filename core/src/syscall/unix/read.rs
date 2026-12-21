use libc::{size_t, ssize_t};
use std::ffi::{c_int, c_void};

impl_unpreemptive_syscall!(
    ReadSyscall,
    ReadSyscallFacade,
    impl_io_uring_read!(IoUringReadSyscall),
    impl_nio_read_buf!(NioReadSyscall),
    RawReadSyscall,
    read(fd: c_int, buf: *mut c_void, len: size_t) -> ssize_t
);
