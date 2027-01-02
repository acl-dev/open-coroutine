use std::ffi::c_int;

impl_unpreemptive_syscall!(
    SignalfdSyscall,
    SignalfdSyscallFacade -> NioSignalfdSyscall -> RawSignalfdSyscall
    impl_facade!(SignalfdSyscallFacade),
    NioSignalfdSyscall,
    impl_raw!(RawSignalfdSyscall),
    signalfd(fd: c_int, mask: *const libc::sigset_t, flags: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioSignalfdSyscall<I: SignalfdSyscall> {
    inner: I,
}

impl<I: SignalfdSyscall> SignalfdSyscall for NioSignalfdSyscall<I> {
    fn signalfd(&self, fd: c_int, mask: *const libc::sigset_t, flags: c_int) -> c_int {
        let r = self.inner.signalfd(fd, mask, flags);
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
