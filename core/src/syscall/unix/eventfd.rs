use std::ffi::{c_int, c_uint};

impl_unpreemptive_syscall!(
    EventfdSyscall,
    EventfdSyscallFacade -> NioEventfdSyscall -> RawEventfdSyscall
    impl_facade!(EventfdSyscallFacade),
    NioEventfdSyscall,
    impl_raw!(RawEventfdSyscall),
    eventfd(initval: c_uint, flags: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioEventfdSyscall<I: EventfdSyscall> {
    inner: I,
}

impl<I: EventfdSyscall> EventfdSyscall for NioEventfdSyscall<I> {
    fn eventfd(&self, initval: c_uint, flags: c_int) -> c_int {
        let r = self.inner.eventfd(initval, flags);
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
