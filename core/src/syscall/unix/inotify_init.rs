use std::ffi::c_int;

impl_unpreemptive_syscall!(
    InotifyInitSyscall,
    InotifyInitSyscallFacade -> NioInotifyInitSyscall -> RawInotifyInitSyscall
    impl_facade!(InotifyInitSyscallFacade),
    NioInotifyInitSyscall,
    impl_raw!(RawInotifyInitSyscall),
    inotify_init() -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioInotifyInitSyscall<I: InotifyInitSyscall> {
    inner: I,
}

impl<I: InotifyInitSyscall> InotifyInitSyscall for NioInotifyInitSyscall<I> {
    fn inotify_init(&self) -> c_int {
        let r = self.inner.inotify_init();
        if r >= 0 {
            _ = crate::common::fd::set_fd_kind(
                r,
                crate::common::fd::FdKind::Other,
                crate::common::fd::FdCaps::EVENTABLE,
            );
        }
        r
    }
}
