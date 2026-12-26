use crate::common::constants::SLICE;
use crate::common::{duration_from_timespec, now};
use crate::io::EventLoops;
use libc::{pthread_cond_t, pthread_mutex_t, timespec};
use std::ffi::c_int;
use std::time::Duration;

impl_unpreemptive_syscall!(
    PthreadCondTimedwaitRelativeNpSyscall,
    PthreadCondTimedwaitRelativeNpSyscallFacade,
    NioPthreadCondTimedwaitRelativeNpSyscall,
    RawPthreadCondTimedwaitRelativeNpSyscall,
    pthread_cond_timedwait_relative_np(
        cond: *mut pthread_cond_t,
        lock: *mut pthread_mutex_t,
        reltime: *const timespec
    ) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioPthreadCondTimedwaitRelativeNpSyscall<I: PthreadCondTimedwaitRelativeNpSyscall> {
    inner: I,
}

impl<I: PthreadCondTimedwaitRelativeNpSyscall> PthreadCondTimedwaitRelativeNpSyscall
    for NioPthreadCondTimedwaitRelativeNpSyscall<I>
{
    fn pthread_cond_timedwait_relative_np(
        &self,
        cond: *mut pthread_cond_t,
        lock: *mut pthread_mutex_t,
        reltime: *const timespec,
    ) -> c_int {
        if crate::syscall::is_bypass() || reltime.is_null() {
            return self
                .inner
                .pthread_cond_timedwait_relative_np(cond, lock, reltime);
        }
        // `reltime` is a monotonic relative duration (Apple's std
        // `Condvar::wait_timeout` uses this entry point for that reason).
        // Work against an absolute deadline so each inner slice's timeout or
        // event-loop wait never pushes completion past the caller's budget.
        let reltime = match duration_from_timespec(unsafe { &*reltime }) {
            Ok(d) => d,
            Err(e) => return e,
        };
        let deadline = now().saturating_add(u64::try_from(reltime.as_nanos()).unwrap_or(u64::MAX));
        loop {
            let left_time = deadline.saturating_sub(now());
            if left_time == 0 {
                return libc::ETIMEDOUT;
            }
            let slice = left_time.min(u64::try_from(SLICE.as_nanos()).unwrap_or(u64::MAX));
            let r = self.inner.pthread_cond_timedwait_relative_np(
                cond,
                lock,
                &timespec {
                    tv_sec: (slice / 1_000_000_000).try_into().expect("overflow"),
                    tv_nsec: (slice % 1_000_000_000).try_into().expect("overflow"),
                },
            );
            if libc::ETIMEDOUT != r {
                return r;
            }
            let left_time = deadline.saturating_sub(now());
            if left_time == 0 {
                return libc::ETIMEDOUT;
            }
            let slice = left_time.min(u64::try_from(SLICE.as_nanos()).unwrap_or(u64::MAX));
            if EventLoops::wait_event(Some(Duration::from_nanos(slice))).is_err() {
                return r;
            }
        }
    }
}
