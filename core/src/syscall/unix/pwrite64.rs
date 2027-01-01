use libc::{off64_t, size_t, ssize_t};
use std::ffi::{c_int, c_void};

impl_unpreemptive_syscall!(
    Pwrite64Syscall,
    Pwrite64SyscallFacade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] IoUringPwrite64Syscall -> NioPwrite64Syscall -> RawPwrite64Syscall
    impl_facade!(Pwrite64SyscallFacade),
    impl_io_uring_write!(IoUringPwrite64Syscall),
    impl_nio_write_buf!(NioPwrite64Syscall),
    impl_raw!(RawPwrite64Syscall),
    pwrite64(fd: c_int, buf: *const c_void, len: size_t, offset: off64_t) -> ssize_t
);
