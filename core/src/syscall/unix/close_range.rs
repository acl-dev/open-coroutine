use libc::c_uint;
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    CloseRangeSyscall,
    CloseRangeSyscallFacade -> NioCloseRangeSyscall -> RawCloseRangeSyscall
    impl_facade!(CloseRangeSyscallFacade),
    NioCloseRangeSyscall,
    impl_raw!(RawCloseRangeSyscall),
    close_range(first: c_uint, last: c_uint, flags: c_int) -> c_int
);

// `CLOSE_RANGE_CLOEXEC` sets FD_CLOEXEC without closing the ranged fds.
const CLOSE_RANGE_CLOEXEC: c_int = 1 << 2;

#[repr(C)]
#[derive(Debug, Default)]
struct NioCloseRangeSyscall<I: CloseRangeSyscall> {
    inner: I,
}

impl<I: CloseRangeSyscall> CloseRangeSyscall for NioCloseRangeSyscall<I> {
    fn close_range(&self, first: c_uint, last: c_uint, flags: c_int) -> c_int {
        let r = self.inner.close_range(first, last, flags);
        if r == 0 && flags & CLOSE_RANGE_CLOEXEC == 0 {
            crate::common::fd::remove_fd_range(first, last);
        }
        r
    }
}
