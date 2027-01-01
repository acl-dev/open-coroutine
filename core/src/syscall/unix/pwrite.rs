use libc::{off_t, size_t, ssize_t};
use std::ffi::{c_int, c_void};

impl_unpreemptive_syscall!(
    PwriteSyscall,
    PwriteSyscallFacade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] IoUringPwriteSyscall -> NioPwriteSyscall -> RawPwriteSyscall
    impl_facade!(PwriteSyscallFacade),
    impl_io_uring_write!(IoUringPwriteSyscall),
    impl_nio_write_buf!(NioPwriteSyscall),
    impl_raw!(RawPwriteSyscall),
    pwrite(fd: c_int, buf: *const c_void, len: size_t, offset: off_t) -> ssize_t
);
