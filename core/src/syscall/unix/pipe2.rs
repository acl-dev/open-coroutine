use std::ffi::c_int;

impl_unpreemptive_syscall!(
    Pipe2Syscall,
    Pipe2SyscallFacade -> NioPipe2Syscall -> RawPipe2Syscall
    impl_facade!(Pipe2SyscallFacade),
    NioPipe2Syscall,
    impl_raw!(RawPipe2Syscall),
    pipe2(fds: *mut c_int, flags: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioPipe2Syscall<I: Pipe2Syscall> {
    inner: I,
}

impl<I: Pipe2Syscall> Pipe2Syscall for NioPipe2Syscall<I> {
    fn pipe2(&self, fds: *mut c_int, flags: c_int) -> c_int {
        let r = self.inner.pipe2(fds, flags);
        if r == 0 && !fds.is_null() {
            for i in 0..2 {
                // SAFETY: a successful `pipe2` wrote both descriptors.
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
