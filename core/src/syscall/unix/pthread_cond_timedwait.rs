use crate::common::constants::SLICE;
use crate::common::{get_timeout_time, now, wall_now};
use crate::io::EventLoops;
use libc::{pthread_cond_t, pthread_mutex_t, timespec};
use std::ffi::c_int;
use std::time::Duration;

impl_unpreemptive_syscall!(
    PthreadCondTimedwaitSyscall,
    PthreadCondTimedwaitSyscallFacade -> NioPthreadCondTimedwaitSyscall -> RawPthreadCondTimedwaitSyscall
    impl_facade!(PthreadCondTimedwaitSyscallFacade),
    NioPthreadCondTimedwaitSyscall,
    impl_raw!(RawPthreadCondTimedwaitSyscall),
    pthread_cond_timedwait(
        cond: *mut pthread_cond_t,
        lock: *mut pthread_mutex_t,
        abstime: *const timespec
    ) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioPthreadCondTimedwaitSyscall<I: PthreadCondTimedwaitSyscall> {
    inner: I,
}

impl<I: PthreadCondTimedwaitSyscall> PthreadCondTimedwaitSyscall
    for NioPthreadCondTimedwaitSyscall<I>
{
    fn pthread_cond_timedwait(
        &self,
        cond: *mut pthread_cond_t,
        lock: *mut pthread_mutex_t,
        abstime: *const timespec,
    ) -> c_int {
        if crate::syscall::is_bypass() {
            return self.inner.pthread_cond_timedwait(cond, lock, abstime);
        }
        // `abstime` is a CLOCK_REALTIME ABI timestamp; convert it once to a
        // monotonic budget so wall-clock jumps cannot extend or cut the wait.
        let deadline = if abstime.is_null() {
            u64::MAX
        } else {
            let abstime = unsafe { *abstime };
            if abstime.tv_sec < 0 || abstime.tv_nsec < 0 || abstime.tv_nsec > 999_999_999 {
                return libc::EINVAL;
            }
            let abstimeout = u64::try_from(Duration::new(
                    abstime.tv_sec.try_into().expect("overflow"),
                    abstime.tv_nsec.try_into().expect("overflow")
                ).as_nanos()
            ).unwrap_or(u64::MAX);
            let left_time = abstimeout.saturating_sub(wall_now());
            if 0 == left_time {
                return libc::ETIMEDOUT;
            }
            get_timeout_time(Duration::from_nanos(left_time))
        };
        let slice = u64::try_from(SLICE.as_nanos()).unwrap_or(u64::MAX);
        loop {
            let left_time = deadline.saturating_sub(now());
            if 0 == left_time {
                return libc::ETIMEDOUT;
            }
            let next_timeout = wall_now().saturating_add(left_time.min(slice));
            let r = self.inner.pthread_cond_timedwait(
                cond,
                lock,
                &timespec {
                    tv_sec: next_timeout.saturating_div(1_000_000_000).try_into().expect("overflow"),
                    tv_nsec: next_timeout.wrapping_rem(1_000_000_000).try_into().expect("overflow"),
                },
            );
            if libc::ETIMEDOUT != r {
                return r;
            }
            let left_time = deadline.saturating_sub(now());
            if 0 == left_time {
                return libc::ETIMEDOUT;
            }
            let wait_time = Duration::from_nanos(left_time.min(slice));
            if EventLoops::wait_event(Some(wait_time)).is_err() {
                return r;
            }
        }
    }
}
