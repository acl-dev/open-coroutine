use libc::{off64_t, size_t, ssize_t};
use std::ffi::{c_int, c_void};

impl_unpreemptive_syscall!(
    Pread64Syscall,
    Pread64SyscallFacade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] IoUringPread64Syscall -> NioPread64Syscall -> RawPread64Syscall
    impl_facade!(Pread64SyscallFacade),
    impl_io_uring_read!(IoUringPread64Syscall),
    impl_nio_read_buf!(NioPread64Syscall),
    impl_raw!(RawPread64Syscall),
    pread64(fd: c_int, buf: *mut c_void, len: size_t, offset: off64_t) -> ssize_t
);
