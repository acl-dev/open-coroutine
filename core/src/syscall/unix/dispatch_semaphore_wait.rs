use crate::common::constants::SLICE;
use crate::io::EventLoops;
use std::ffi::c_void;

const DISPATCH_TIME_NOW: u64 = 0;
const DISPATCH_TIME_FOREVER: u64 = u64::MAX;

impl_unpreemptive_syscall!(
    DispatchSemaphoreWaitSyscall,
    DispatchSemaphoreWaitSyscallFacade -> NioDispatchSemaphoreWaitSyscall -> RawDispatchSemaphoreWaitSyscall
    impl_facade!(DispatchSemaphoreWaitSyscallFacade),
    NioDispatchSemaphoreWaitSyscall,
    impl_raw!(RawDispatchSemaphoreWaitSyscall),
    dispatch_semaphore_wait(dsema: *mut c_void, timeout: u64) -> isize
);

#[repr(C)]
#[derive(Debug, Copy, Clone, Default)]
struct NioDispatchSemaphoreWaitSyscall<I: DispatchSemaphoreWaitSyscall> {
    inner: I,
}

impl<I: DispatchSemaphoreWaitSyscall> DispatchSemaphoreWaitSyscall
    for NioDispatchSemaphoreWaitSyscall<I>
{
    fn dispatch_semaphore_wait(&self, dsema: *mut c_void, timeout: u64) -> isize {
        if crate::syscall::is_bypass() || timeout == DISPATCH_TIME_NOW {
            return self.inner.dispatch_semaphore_wait(dsema, timeout);
        }
        // Apple's `std::sync::RwLock` (queue backend) parks its waiters through
        // `Parker::park` -> `dispatch_semaphore_wait(..., DISPATCH_TIME_FOREVER)`.
        // Polling the real semaphore with `DISPATCH_TIME_NOW` and yielding via
        // `EventLoops::wait_event` keeps the event-loop thread free for the lock
        // holder. `dispatch_time_t` is in Darwin's clock units, so finite
        // deadlines are compared against `dispatch_time_now()` instead of
        // converting to nanoseconds.
        let forever = timeout == DISPATCH_TIME_FOREVER;
        loop {
            let r = self.inner.dispatch_semaphore_wait(dsema, DISPATCH_TIME_NOW);
            if r == 0
                || (!forever
                    // `DISPATCH_TIME_NOW` == 0: `dispatch_time(0, 0)` returns
                    // the current clock in the same units as `timeout`.
                    && unsafe { (*crate::common::constants::unix::dispatch_time)(0, 0) }
                        >= timeout)
            {
                return r;
            }
            if EventLoops::wait_event(Some(SLICE)).is_err() {
                // Preserve blocking semantics instead of returning a spurious
                // timeout or busy-spinning when the event loop is gone.
                return self.inner.dispatch_semaphore_wait(dsema, timeout);
            }
        }
    }
}
