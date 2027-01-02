use std::ffi::c_int;

impl_unpreemptive_syscall!(
    InotifyInit1Syscall,
    InotifyInit1SyscallFacade -> NioInotifyInit1Syscall -> RawInotifyInit1Syscall
    impl_facade!(InotifyInit1SyscallFacade),
    NioInotifyInit1Syscall,
    impl_raw!(RawInotifyInit1Syscall),
    inotify_init1(flags: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioInotifyInit1Syscall<I: InotifyInit1Syscall> {
    inner: I,
}

impl<I: InotifyInit1Syscall> InotifyInit1Syscall for NioInotifyInit1Syscall<I> {
    fn inotify_init1(&self, flags: c_int) -> c_int {
        let r = self.inner.inotify_init1(flags);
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
