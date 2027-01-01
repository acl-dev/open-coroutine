use std::ffi::c_int;

impl_unpreemptive_syscall!(
    DupSyscall,
    DupSyscallFacade -> NioDupSyscall -> RawDupSyscall
    impl_facade!(DupSyscallFacade),
    NioDupSyscall,
    impl_raw!(RawDupSyscall),
    dup(fd: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioDupSyscall<I: DupSyscall> {
    inner: I,
}

impl<I: DupSyscall> DupSyscall for NioDupSyscall<I> {
    fn dup(&self, fd: c_int) -> c_int {
        let r = self.inner.dup(fd);
        if r >= 0 {
            crate::common::fd::duplicate_fd(fd, r);
        }
        r
    }
}
