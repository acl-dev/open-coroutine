use libc::{size_t, ssize_t};
use std::ffi::{c_int, c_void};

impl_unpreemptive_syscall!(
    RecvSyscall,
    RecvSyscallFacade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] IoUringRecvSyscall -> NioRecvSyscall -> RawRecvSyscall
    impl_facade!(RecvSyscallFacade),
    impl_io_uring_read!(IoUringRecvSyscall),
    impl_nio_read_buf!(NioRecvSyscall),
    impl_raw!(RawRecvSyscall),
    recv(fd: c_int, buf: *mut c_void, len: size_t, flags: c_int) -> ssize_t
);
