use std::ffi::c_int;

impl_unpreemptive_syscall!(
    Dup3Syscall,
    Dup3SyscallFacade -> NioDup3Syscall -> RawDup3Syscall
    impl_facade!(Dup3SyscallFacade),
    NioDup3Syscall,
    impl_raw!(RawDup3Syscall),
    dup3(oldfd: c_int, newfd: c_int, flags: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioDup3Syscall<I: Dup3Syscall> {
    inner: I,
}

impl<I: Dup3Syscall> Dup3Syscall for NioDup3Syscall<I> {
    fn dup3(&self, oldfd: c_int, newfd: c_int, flags: c_int) -> c_int {
        let r = self.inner.dup3(oldfd, newfd, flags);
        if r == newfd {
            if oldfd != newfd {
                crate::common::fd::remove_fd(newfd);
            }
            crate::common::fd::duplicate_fd(oldfd, newfd);
        }
        r
    }
}
