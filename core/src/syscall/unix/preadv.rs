use libc::{iovec, off_t, ssize_t};
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    PreadvSyscall,
    PreadvSyscallFacade,
    impl_io_uring_read!(IoUringPreadvSyscall),
    impl_nio_read_iovec!(NioPreadvSyscall),
    RawPreadvSyscall,
    preadv(fd: c_int, iov: *const iovec, iovcnt: c_int, offset: off_t) -> ssize_t
);
