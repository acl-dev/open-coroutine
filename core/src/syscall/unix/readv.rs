use libc::{iovec, ssize_t};
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    ReadvSyscall,
    ReadvSyscallFacade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] IoUringReadvSyscall -> NioReadvSyscall -> RawReadvSyscall
    impl_facade!(ReadvSyscallFacade),
    impl_io_uring_read!(IoUringReadvSyscall),
    impl_nio_read_iovec!(NioReadvSyscall),
    impl_raw!(RawReadvSyscall),
    readv(fd: c_int, iov: *const iovec, iovcnt: c_int,) -> ssize_t
);
