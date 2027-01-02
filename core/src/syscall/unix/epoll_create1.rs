use std::ffi::c_int;

impl_unpreemptive_syscall!(
    EpollCreate1Syscall,
    EpollCreate1SyscallFacade -> NioEpollCreate1Syscall -> RawEpollCreate1Syscall
    impl_facade!(EpollCreate1SyscallFacade),
    NioEpollCreate1Syscall,
    impl_raw!(RawEpollCreate1Syscall),
    epoll_create1(flags: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioEpollCreate1Syscall<I: EpollCreate1Syscall> {
    inner: I,
}

impl<I: EpollCreate1Syscall> EpollCreate1Syscall for NioEpollCreate1Syscall<I> {
    fn epoll_create1(&self, flags: c_int) -> c_int {
        let r = self.inner.epoll_create1(flags);
        if r >= 0 {
            _ = crate::common::fd::set_fd_kind(
                r,
                crate::common::fd::FdKind::Other,
                crate::common::fd::FdCaps::empty(),
            );
        }
        r
    }
}
