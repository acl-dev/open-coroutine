use libc::{size_t, ssize_t};
use std::ffi::{c_int, c_void};

impl_unpreemptive_syscall!(
    SendSyscall,
    SendSyscallFacade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] IoUringSendSyscall -> NioSendSyscall -> RawSendSyscall
    impl_facade!(SendSyscallFacade),
    impl_io_uring_write!(IoUringSendSyscall),
    impl_nio_write_buf!(NioSendSyscall),
    impl_raw!(RawSendSyscall),
    send(fd: c_int, buf: *const c_void, len: size_t, flags: c_int) -> ssize_t
);
