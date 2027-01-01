use libc::{size_t, sockaddr, socklen_t, ssize_t};
use std::ffi::{c_int, c_void};

impl_unpreemptive_syscall!(
    SendtoSyscall,
    SendtoSyscallFacade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] IoUringSendtoSyscall -> NioSendtoSyscall -> RawSendtoSyscall
    impl_facade!(SendtoSyscallFacade),
    impl_io_uring_write!(IoUringSendtoSyscall),
    impl_nio_write_buf!(NioSendtoSyscall),
    impl_raw!(RawSendtoSyscall),
    sendto(
        fd: c_int,
        buf: *const c_void,
        len: size_t,
        flags: c_int,
        addr: *const sockaddr,
        addrlen: socklen_t
    ) -> ssize_t
);
