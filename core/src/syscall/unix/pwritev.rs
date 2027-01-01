use libc::{iovec, off_t, ssize_t};
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    PwritevSyscall,
    PwritevSyscallFacade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] IoUringPwritevSyscall -> NioPwritevSyscall -> RawPwritevSyscall
    impl_facade!(PwritevSyscallFacade),
    impl_io_uring_write!(IoUringPwritevSyscall),
    impl_nio_write_iovec!(NioPwritevSyscall),
    impl_raw!(RawPwritevSyscall),
    pwritev(fd: c_int, iov: *const iovec, iovcnt: c_int, offset: off_t) -> ssize_t
);
