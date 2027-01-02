use std::ffi::c_int;

impl_unpreemptive_syscall!(
    PipeSyscall,
    PipeSyscallFacade -> NioPipeSyscall -> RawPipeSyscall
    impl_facade!(PipeSyscallFacade),
    NioPipeSyscall,
    impl_raw!(RawPipeSyscall),
    pipe(fds: *mut c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioPipeSyscall<I: PipeSyscall> {
    inner: I,
}

impl<I: PipeSyscall> PipeSyscall for NioPipeSyscall<I> {
    fn pipe(&self, fds: *mut c_int) -> c_int {
        let r = self.inner.pipe(fds);
        if r == 0 && !fds.is_null() {
            for i in 0..2 {
                // SAFETY: a successful `pipe` wrote both descriptors.
                let fd = unsafe { *fds.add(i) };
                _ = crate::common::fd::set_fd_kind(
                    fd,
                    crate::common::fd::FdKind::Pipe,
                    crate::common::fd::FdCaps::EVENTABLE,
                );
            }
        }
        r
    }
}
