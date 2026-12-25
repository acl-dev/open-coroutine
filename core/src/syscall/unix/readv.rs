use libc::{iovec, ssize_t};
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    ReadvSyscall,
    ReadvSyscallFacade,
    impl_io_uring_read!(IoUringReadvSyscall),
    impl_nio_read_iovec!(NioReadvSyscall),
    RawReadvSyscall,
    readv(fd: c_int, iov: *const iovec, iovcnt: c_int,) -> ssize_t
);
