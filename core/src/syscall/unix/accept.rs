use libc::{sockaddr, socklen_t};
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    AcceptSyscall,
    AcceptSyscallFacade,
    impl_io_uring_read!(IoUringAcceptSyscall),
    impl_nio_accept!(NioAcceptSyscall),
    RawAcceptSyscall,
    accept(fd: c_int, address: *mut sockaddr, address_len: *mut socklen_t) -> c_int
);
