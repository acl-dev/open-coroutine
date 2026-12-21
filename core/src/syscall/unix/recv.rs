use libc::{size_t, ssize_t};
use std::ffi::{c_int, c_void};

impl_unpreemptive_syscall!(
    RecvSyscall,
    RecvSyscallFacade,
    impl_io_uring_read!(IoUringRecvSyscall),
    impl_nio_read_buf!(NioRecvSyscall),
    RawRecvSyscall,
    recv(fd: c_int, buf: *mut c_void, len: size_t, flags: c_int) -> ssize_t
);
