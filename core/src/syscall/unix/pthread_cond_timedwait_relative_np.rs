use crate::common::constants::SLICE;
use crate::common::duration_from_timespec;
use crate::io::EventLoops;
use libc::{pthread_cond_t, pthread_mutex_t, timespec};
use std::ffi::c_int;
use std::time::Instant;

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

        // todo 完成重构后，这里不会再收到信号
        #[cfg(feature = "preemptive")]
        if crate::monitor::Monitor::current().is_some() {
            return self.inner.pthread_cond_timedwait_relative_np(
                cond,
                lock,
                reltime,
            );
        }
        // `reltime` is a monotonic relative timeout — this is the only entry
        // point Apple's std `Condvar::wait_timeout`/`park_timeout` reaches the
        // kernel through on `target_vendor = "apple"`. The budget is tracked
        // against `Instant` (the same monotonic clock the kernel measures
        // `reltime` on, unlike the wall-clock `now()` used for absolute
        // deadlines) and re-issued to the real call in SLICE-sized pieces so
        // the coroutine yields between slices.
        let budget = match duration_from_timespec(unsafe { &*reltime }) {
            Ok(d) => d,
            Err(e) => return e,
        };
        let start = Instant::now();
        loop {
            let left_time = budget.saturating_sub(start.elapsed());
            if left_time.is_zero() {
                return libc::ETIMEDOUT;
            }
            let slice = left_time.min(SLICE);
            let slice_ns = u64::try_from(slice.as_nanos()).unwrap_or(u64::MAX);
            let r = self.inner.pthread_cond_timedwait_relative_np(
                cond,
                lock,
                &timespec {
                    tv_sec: slice_ns.saturating_div(1_000_000_000).try_into().expect("overflow"),
                    tv_nsec: slice_ns.wrapping_rem(1_000_000_000).try_into().expect("overflow"),
                },
            );
            if libc::ETIMEDOUT != r {
                return r;
            }
            let left_time = budget.saturating_sub(start.elapsed());
            if left_time.is_zero() {
                return libc::ETIMEDOUT;
            }
            if EventLoops::wait_event(Some(left_time.min(SLICE))).is_err() {
                return r;
            }
        }
    }
}
