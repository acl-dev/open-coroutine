use std::ffi::c_int;

impl_unpreemptive_syscall!(
    SocketpairSyscall,
    SocketpairSyscallFacade -> NioSocketpairSyscall -> RawSocketpairSyscall
    impl_facade!(SocketpairSyscallFacade),
    NioSocketpairSyscall,
    impl_raw!(RawSocketpairSyscall),
    socketpair(domain: c_int, ty: c_int, protocol: c_int, sv: *mut c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioSocketpairSyscall<I: SocketpairSyscall> {
    inner: I,
}

impl<I: SocketpairSyscall> SocketpairSyscall for NioSocketpairSyscall<I> {
    fn socketpair(&self, domain: c_int, ty: c_int, protocol: c_int, sv: *mut c_int) -> c_int {
        let r = self.inner.socketpair(domain, ty, protocol, sv);
        if r == 0 && !sv.is_null() {
            #[allow(clippy::bad_bit_mask)]
            let non_blocking = ty & crate::common::constants::SOCK_NONBLOCK != 0;
            for i in 0..2 {
                let fd = unsafe { *sv.add(i) };
                _ = crate::common::fd::set_is_socket(fd);
                crate::common::fd::set_is_non_blocking(fd, non_blocking);
            }
        }
        r
    }
}
