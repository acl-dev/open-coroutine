use crate::io::EventLoops;
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    CloseSyscall,
    CloseSyscallFacade,
    impl_io_uring!(IoUringCloseSyscall),
    NioCloseSyscall,
    RawCloseSyscall,
    close(fd: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioCloseSyscall<I: CloseSyscall> {
    inner: I,
}

impl<I: CloseSyscall> CloseSyscall for NioCloseSyscall<I> {
    fn close(&self, fd: c_int) -> c_int {
        if crate::syscall::is_bypass() {
            return self.inner.close(fd);
        }
        _ = EventLoops::del_event(fd);
        let r = self.inner.close(fd);
        if 0 == r {
            crate::common::fd::remove_fd(fd);
        }
        r
    }

    fn note_result(&self, result: c_int, fd: c_int) {
        if 0 == result {
            crate::common::fd::remove_fd(fd);
        }
    }
}
