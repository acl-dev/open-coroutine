use libc::{size_t, sockaddr, socklen_t, ssize_t};
use std::ffi::{c_int, c_void};

impl_unpreemptive_syscall!(
    RecvfromSyscall,
    RecvfromSyscallFacade -> NioRecvfromSyscall -> RawRecvfromSyscall
    impl_facade!(RecvfromSyscallFacade),
    impl_nio_read_buf!(NioRecvfromSyscall),
    impl_raw!(RawRecvfromSyscall),
    recvfrom(
        fd: c_int,
        buf: *mut c_void,
        len: size_t,
        flags: c_int,
        addr: *mut sockaddr,
        addrlen: *mut socklen_t
    ) -> ssize_t
);
