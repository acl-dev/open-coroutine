use libc::{pthread_cond_t, pthread_mutex_t, timespec};
use std::ffi::c_int;
use std::time::Duration;
use crate::common::constants::SLICE;
use crate::common::wall_now;
use crate::io::EventLoops;

impl_unpreemptive_syscall!(
    PthreadCondWaitSyscall,
    PthreadCondWaitSyscallFacade -> NioPthreadCondWaitSyscall -> RawPthreadCondWaitSyscall
    impl_facade!(PthreadCondWaitSyscallFacade),
    NioPthreadCondWaitSyscall,
    impl_raw!(RawPthreadCondWaitSyscall),
    pthread_cond_wait(cond: *mut pthread_cond_t, lock: *mut pthread_mutex_t) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioPthreadCondWaitSyscall<I: PthreadCondWaitSyscall> {
    inner: I,
}

impl<I: PthreadCondWaitSyscall> PthreadCondWaitSyscall for NioPthreadCondWaitSyscall<I> {
    fn pthread_cond_wait(&self, cond: *mut pthread_cond_t, lock: *mut pthread_mutex_t) -> c_int {
        if crate::syscall::is_bypass() {
            return self.inner.pthread_cond_wait(cond, lock);
        }
        // `pthread_cond_wait` is `pthread_cond_timedwait` with an infinite
        // deadline; reuse its SLICE-based loop so the coroutine yields between
        // slices instead of blocking the event-loop thread in the kernel.
        // The inner call still takes a CLOCK_REALTIME abstime, so build each
        // slice deadline from the wall clock.
        let slice = u64::try_from(Duration::from_millis(1).as_nanos()).unwrap_or(u64::MAX);
        loop {
            let next_timeout = wall_now().saturating_add(slice);
            let r = unsafe {
                (*crate::common::constants::unix::pthread_cond_timedwait)(
                    cond,
                    lock,
                    &timespec {
                        tv_sec: next_timeout.saturating_div(1_000_000_000).try_into().expect("overflow"),
                        tv_nsec: next_timeout.wrapping_rem(1_000_000_000).try_into().expect("overflow"),
                    },
                )
            };
            if libc::ETIMEDOUT != r {
                return r;
            }
            if EventLoops::wait_event(Some(SLICE)).is_err() {
                return r;
            }
        }
    }
}
