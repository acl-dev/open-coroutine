use libc::{sockaddr, socklen_t};
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    Accept4Syscall,
    Accept4SyscallFacade,
    RecordAccept4Syscall,
    impl_io_uring!(IoUringAccept4Syscall),
    impl_nio_read!(NioAccept4Syscall),
    RawAccept4Syscall,
    accept4(fd: c_int, address: *mut sockaddr, address_len: *mut socklen_t, flg: c_int) -> c_int
);

impl_record_socket!(
    RecordAccept4Syscall,
    Accept4Syscall,
    accept4(fd: c_int, address: *mut sockaddr, address_len: *mut socklen_t, flg: c_int) -> c_int
);
