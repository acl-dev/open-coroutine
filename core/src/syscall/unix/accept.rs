use libc::{sockaddr, socklen_t};
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    AcceptSyscall,
    AcceptSyscallFacade,
    RecordAcceptSyscall,
    impl_io_uring_read!(IoUringAcceptSyscall),
    impl_nio_read!(NioAcceptSyscall),
    RawAcceptSyscall,
    accept(fd: c_int, address: *mut sockaddr, address_len: *mut socklen_t) -> c_int
);

impl_record_socket!(
    RecordAcceptSyscall,
    AcceptSyscall,
    accept(fd: c_int, address: *mut sockaddr, address_len: *mut socklen_t) -> c_int
);
