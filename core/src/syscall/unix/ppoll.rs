use crate::common::constants::SLICE;
use crate::common::wait_slices;
use crate::io::EventLoops;
use libc::{nfds_t, pollfd, sigset_t, timespec};
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    PpollSyscall,
    PpollSyscallFacade -> NioPpollSyscall -> RawPpollSyscall
    impl_facade!(PpollSyscallFacade),
    NioPpollSyscall,
    impl_raw!(RawPpollSyscall),
    ppoll(
        fds: *mut pollfd,
        nfds: nfds_t,
        timeout: *const timespec,
        sigmask: *const sigset_t
    ) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioPpollSyscall<I: PpollSyscall> {
    inner: I,
}

impl<I: PpollSyscall> PpollSyscall for NioPpollSyscall<I> {
    fn ppoll(
        &self,
        fds: *mut pollfd,
        nfds: nfds_t,
        timeout: *const timespec,
        sigmask: *const sigset_t,
    ) -> c_int {
        if crate::syscall::is_bypass() {
            return self.inner.ppoll(fds, nfds, timeout, sigmask);
        }
        // The kernel rejects invalid timespecs with EINVAL before waiting.
        let budget = if timeout.is_null() {
            None
        } else {
            // SAFETY: `timeout` is non-null and points at the caller's timespec.
            match crate::common::duration_from_timespec(unsafe { &*timeout }) {
                Ok(budget) => Some(budget),
                Err(errno) => {
                    crate::syscall::set_errno(errno);
                    return -1;
                }
            }
        };
        // The real ppoll holds `sigmask` for the whole wait; this loop only
        // applies it during each instant probe — an accepted approximation,
        // same class as the select emulation's fd_set restoration.
        let zero = timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let mut slices = wait_slices(budget, SLICE);
        let mut r;
        loop {
            r = self.inner.ppoll(fds, nfds, &raw const zero, sigmask);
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
