use libc::{size_t, ssize_t};
use std::ffi::{c_int, c_void};

impl_unpreemptive_syscall!(
    ReadSyscall,
    ReadSyscallFacade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] IoUringReadSyscall -> NioReadSyscall -> RawReadSyscall
    impl_facade!(ReadSyscallFacade),
    impl_io_uring_read!(IoUringReadSyscall),
    impl_nio_read_buf!(NioReadSyscall),
    impl_raw!(RawReadSyscall),
    read(fd: c_int, buf: *mut c_void, len: size_t) -> ssize_t
);
