use libc::{size_t, ssize_t};
use std::ffi::{c_int, c_void};

impl_unpreemptive_syscall!(
    SendSyscall,
    SendSyscallFacade,
    impl_io_uring_write!(IoUringSendSyscall),
    impl_nio_write_buf!(NioSendSyscall),
    RawSendSyscall,
    send(fd: c_int, buf: *const c_void, len: size_t, flags: c_int) -> ssize_t
);
