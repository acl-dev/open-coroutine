use libc::{sockaddr, socklen_t};
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    AcceptSyscall,
    AcceptSyscallFacade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] IoUringAcceptSyscall -> NioAcceptSyscall -> RawAcceptSyscall
    impl_facade!(AcceptSyscallFacade),
    impl_io_uring_read!(IoUringAcceptSyscall),
    impl_nio_accept!(NioAcceptSyscall),
    impl_raw!(RawAcceptSyscall),
    accept(fd: c_int, address: *mut sockaddr, address_len: *mut socklen_t) -> c_int
);
