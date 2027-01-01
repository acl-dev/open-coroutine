use std::ffi::c_int;

impl_unpreemptive_syscall!(
    Dup2Syscall,
    Dup2SyscallFacade -> NioDup2Syscall -> RawDup2Syscall
    impl_facade!(Dup2SyscallFacade),
    NioDup2Syscall,
    impl_raw!(RawDup2Syscall),
    dup2(oldfd: c_int, newfd: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioDup2Syscall<I: Dup2Syscall> {
    inner: I,
}

impl<I: Dup2Syscall> Dup2Syscall for NioDup2Syscall<I> {
    fn dup2(&self, oldfd: c_int, newfd: c_int) -> c_int {
        let r = self.inner.dup2(oldfd, newfd);
        if r == newfd {
            if oldfd != newfd {
                crate::common::fd::remove_fd(newfd);
            }
            crate::common::fd::duplicate_fd(oldfd, newfd);
        }
        r
    }
}
