use libc::{sockaddr, socklen_t};
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    Accept4Syscall,
    Accept4SyscallFacade,
    impl_io_uring!(IoUringAccept4Syscall),
    impl_nio_accept!(NioAccept4Syscall),
    RawAccept4Syscall,
    accept4(fd: c_int, address: *mut sockaddr, address_len: *mut socklen_t, flg: c_int) -> c_int
);
