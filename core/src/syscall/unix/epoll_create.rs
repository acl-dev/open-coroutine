use std::ffi::c_int;

impl_unpreemptive_syscall!(
    EpollCreateSyscall,
    EpollCreateSyscallFacade -> NioEpollCreateSyscall -> RawEpollCreateSyscall
    impl_facade!(EpollCreateSyscallFacade),
    NioEpollCreateSyscall,
    impl_raw!(RawEpollCreateSyscall),
    epoll_create(size: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioEpollCreateSyscall<I: EpollCreateSyscall> {
    inner: I,
}

impl<I: EpollCreateSyscall> EpollCreateSyscall for NioEpollCreateSyscall<I> {
    fn epoll_create(&self, size: c_int) -> c_int {
        let r = self.inner.epoll_create(size);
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
