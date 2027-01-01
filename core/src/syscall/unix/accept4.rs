use libc::{sockaddr, socklen_t};
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    Accept4Syscall,
    Accept4SyscallFacade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] IoUringAccept4Syscall -> NioAccept4Syscall -> RawAccept4Syscall
    impl_facade!(Accept4SyscallFacade),
    impl_io_uring!(IoUringAccept4Syscall),
    impl_nio_accept!(NioAccept4Syscall),
    impl_raw!(RawAccept4Syscall),
    accept4(fd: c_int, address: *mut sockaddr, address_len: *mut socklen_t, flg: c_int) -> c_int
);
