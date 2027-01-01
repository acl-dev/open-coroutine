use std::ffi::c_int;

impl_unpreemptive_syscall!(
    SocketSyscall,
    SocketSyscallFacade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] IoUringSocketSyscall -> NioSocketSyscall -> RawSocketSyscall
    impl_facade!(SocketSyscallFacade),
    impl_io_uring!(IoUringSocketSyscall),
    NioSocketSyscall,
    impl_raw!(RawSocketSyscall),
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
            #[allow(clippy::bad_bit_mask)]
            let non_blocking = ty & crate::common::constants::SOCK_NONBLOCK != 0;
            crate::common::fd::set_is_non_blocking(r, non_blocking);
        }
        r
    }

    fn socket_result(&self, result: c_int, _: c_int, ty: c_int, _: c_int) {
        if result >= 0 {
            _ = crate::common::fd::set_is_socket(result);
            #[allow(clippy::bad_bit_mask)]
            let non_blocking = ty & crate::common::constants::SOCK_NONBLOCK != 0;
            crate::common::fd::set_is_non_blocking(result, non_blocking);
        }
    }
}
