use libc::{iovec, ssize_t};
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    WritevSyscall,
    WritevSyscallFacade,
    impl_io_uring_write!(IoUringWritevSyscall),
    impl_nio_write_iovec!(NioWritevSyscall),
    RawWritevSyscall,
    writev(fd: c_int, iov: *const iovec, iovcnt: c_int,) -> ssize_t
);
