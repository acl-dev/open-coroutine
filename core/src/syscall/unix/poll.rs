use crate::common::constants::SLICE;
use crate::common::wait_slices;
use crate::io::EventLoops;
use libc::{nfds_t, pollfd};
use std::ffi::c_int;
use std::time::Duration;

impl_unpreemptive_syscall!(
    PollSyscall,
    PollSyscallFacade -> NioPollSyscall -> RawPollSyscall
    impl_facade!(PollSyscallFacade),
    NioPollSyscall,
    impl_raw!(RawPollSyscall),
    poll(fds: *mut pollfd, nfds: nfds_t, timeout: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioPollSyscall<I: PollSyscall> {
    inner: I,
}

impl<I: PollSyscall> PollSyscall for NioPollSyscall<I> {
    fn poll(
        &self,
        fds: *mut pollfd,
        nfds: nfds_t,
        timeout: c_int,
    ) -> c_int {
        if crate::syscall::is_bypass() {
            return self.inner.poll(fds, nfds, timeout);
        }
        // Negative timeout waits forever; every non-negative value —
        // including `c_int::MAX` — is a finite budget.
        let budget = (timeout >= 0).then(|| {
            Duration::from_millis(u64::try_from(timeout).expect("timeout checked non-negative"))
        });
        let mut slices = wait_slices(budget, SLICE);
        let mut r;
        loop {
            r = self.inner.poll(fds, nfds, 0);
            if r != 0 {
                break;
            }
            let Some(wait) = slices.next() else {
                break;
            };
            _ = EventLoops::wait_event(Some(wait));
        }
        r
    }
}
