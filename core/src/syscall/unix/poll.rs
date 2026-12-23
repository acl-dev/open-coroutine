use crate::io::EventLoops;
use libc::{nfds_t, pollfd};
use std::ffi::c_int;
use std::time::Duration;

impl_unpreemptive_syscall!(
    PollSyscall,
    PollSyscallFacade,
    NioPollSyscall,
    RawPollSyscall,
    poll(fds: *mut pollfd, nfds: nfds_t, timeout: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioPollSyscall<I: PollSyscall> {
    inner: I,
}

impl<I: PollSyscall> PollSyscall for NioPollSyscall<I> {
    extern "C" fn poll(
        &self,
        fds: *mut pollfd,
        nfds: nfds_t,
        timeout: c_int,
    ) -> c_int {
        if crate::syscall::is_bypass() {
            return self.inner.poll(fds, nfds, timeout);
        }
        let mut t = if timeout < 0 { c_int::MAX } else { timeout };
        let mut x = 1;
        let mut r;
        // just check poll every x ms
        loop {
            r = self.inner.poll(fds, nfds, 0);
            if r != 0 || t == 0 {
                break;
            }
            _ = EventLoops::wait_event(Some(Duration::from_millis(t.min(x).try_into().expect("overflow"))));
            if t != c_int::MAX {
                t = if t > x { t - x } else { 0 };
            }
            if x < 16 {
                x <<= 1;
            }
        }
        r
    }
}
