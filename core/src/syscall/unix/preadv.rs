use libc::{iovec, off_t, ssize_t};
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    PreadvSyscall,
    PreadvSyscallFacade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] IoUringPreadvSyscall -> NioPreadvSyscall -> RawPreadvSyscall
    impl_facade!(PreadvSyscallFacade),
    impl_io_uring_read!(IoUringPreadvSyscall),
    impl_nio_read_iovec!(NioPreadvSyscall),
    impl_raw!(RawPreadvSyscall),
    preadv(fd: c_int, iov: *const iovec, iovcnt: c_int, offset: off_t) -> ssize_t
);
