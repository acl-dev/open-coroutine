use crate::io::EventLoops;
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    CloseSyscall,
    CloseSyscallFacade -> NioCloseSyscall -> RawCloseSyscall
    impl_facade!(CloseSyscallFacade),
    NioCloseSyscall,
    impl_raw!(RawCloseSyscall),
    close(fd: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioCloseSyscall<I: CloseSyscall> {
    inner: I,
}

impl<I: CloseSyscall> CloseSyscall for NioCloseSyscall<I> {
    fn close(&self, fd: c_int) -> c_int {
        // Drop metadata before the kernel releases the fd number: another
        // thread can allocate and populate the same slot as soon as the
        // syscall returns, so clearing afterwards could erase the new
        // tenant's state. Clearing even on bypass/failure is safe — a stale
        // slot would misclassify the next tenant, and a failed close leaves
        // the fd to be classified again on next use.
        crate::common::fd::remove_fd(fd);
        if crate::syscall::is_bypass() {
            return self.inner.close(fd);
        }
        _ = EventLoops::del_event(fd);
        self.inner.close(fd)
    }
}
