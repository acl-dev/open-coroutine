use std::ffi::c_int;

impl_unpreemptive_syscall!(
    TimerfdCreateSyscall,
    TimerfdCreateSyscallFacade -> NioTimerfdCreateSyscall -> RawTimerfdCreateSyscall
    impl_facade!(TimerfdCreateSyscallFacade),
    NioTimerfdCreateSyscall,
    impl_raw!(RawTimerfdCreateSyscall),
    timerfd_create(clockid: libc::clockid_t, flags: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioTimerfdCreateSyscall<I: TimerfdCreateSyscall> {
    inner: I,
}

impl<I: TimerfdCreateSyscall> TimerfdCreateSyscall for NioTimerfdCreateSyscall<I> {
    fn timerfd_create(&self, clockid: libc::clockid_t, flags: c_int) -> c_int {
        let r = self.inner.timerfd_create(clockid, flags);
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
