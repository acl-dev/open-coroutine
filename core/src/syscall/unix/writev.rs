use libc::{iovec, ssize_t};
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    WritevSyscall,
    WritevSyscallFacade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] IoUringWritevSyscall -> NioWritevSyscall -> RawWritevSyscall
    impl_facade!(WritevSyscallFacade),
    impl_io_uring_write!(IoUringWritevSyscall),
    impl_nio_write_iovec!(NioWritevSyscall),
    impl_raw!(RawWritevSyscall),
    writev(fd: c_int, iov: *const iovec, iovcnt: c_int,) -> ssize_t
);
