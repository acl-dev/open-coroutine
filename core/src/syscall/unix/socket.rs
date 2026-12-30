use std::ffi::c_int;

impl_unpreemptive_syscall!(
    SocketSyscall,
    SocketSyscallFacade,
    impl_io_uring!(IoUringSocketSyscall),
    impl_nio_socket!(NioSocketSyscall),
    RawSocketSyscall,
    socket(domain: c_int, ty: c_int, protocol: c_int) -> c_int
);
