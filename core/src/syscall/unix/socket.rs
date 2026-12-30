use std::ffi::c_int;

impl_unpreemptive_syscall!(
    SocketSyscall,
    SocketSyscallFacade,
    impl_io_uring!(IoUringSocketSyscall),
    NioSocketSyscall,
    RawSocketSyscall,
    socket(domain: c_int, ty: c_int, protocol: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioSocketSyscall<I: SocketSyscall> {
    inner: I,
}

impl<I: SocketSyscall> SocketSyscall for NioSocketSyscall<I> {
    fn socket(&self, domain: c_int, ty: c_int, protocol: c_int) -> c_int {
        let r = self.inner.socket(domain, ty, protocol);
        if r >= 0 {
            _ = crate::common::fd::set_is_socket(r);
        }
        r
    }

    fn socket_result(&self, result: c_int, _: c_int, _: c_int, _: c_int) {
        if result >= 0 {
            _ = crate::common::fd::set_is_socket(result);
        }
    }
}
