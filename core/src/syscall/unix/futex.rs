//! `futex` dispatch — reachable only through `syscall(SYS_futex, ...)`,
//! since libc exports no `futex` symbol.
//!
//! `FUTEX_WAIT`/`FUTEX_WAIT_BITSET` are emulated by polling the futex word
//! between `EventLoops::wait_event` slices instead of entering the kernel
//! wait: a coroutine blocked in the real syscall sits in
//! `SyscallState::Executing`, which the preemptive monitor never signals,
//! so an unbounded kernel wait can deadlock the event loop — std's
//! `Mutex`/`Condvar` reach exactly this path. Every other command
//! (`WAKE`, `REQUEUE`, the PI family, ...) returns promptly in the kernel
//! and passes through untouched.
//!
//! Emulation divergences from the kernel, all in the accepted class:
//! - wake detection is the observed word change, not the `FUTEX_WAKE`
//!   call — reported as return `0`, a legal spurious wakeup since callers
//!   must re-check the word anyway;
//! - `FUTEX_WAIT_BITSET`'s `val3` mask is ignored — any change wakes;
//! - signal interruption is absorbed by the polling loop instead of
//!   returning `-EINTR` — equivalent to the caller's retry;
//! - an invalid `uaddr` faults instead of returning `EFAULT`.

use crate::io::EventLoops;
use libc::{c_int, timespec, FUTEX_CLOCK_REALTIME, FUTEX_CMD_MASK, FUTEX_WAIT, FUTEX_WAIT_BITSET};
use std::time::Duration;

impl_unpreemptive_syscall!(
    FutexSyscall,
    FutexSyscallFacade,
    NioFutexSyscall,
    RawFutexSyscall,
    futex(
        uaddr: *mut u32,
        op: c_int,
        val: u32,
        timeout: *const timespec,
        uaddr2: *mut u32,
        val3: u32,
    ) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioFutexSyscall<I: FutexSyscall> {
    inner: I,
}

impl<I: FutexSyscall> FutexSyscall for NioFutexSyscall<I> {
    fn futex(
        &self,
        uaddr: *mut u32,
        op: c_int,
        val: u32,
        timeout: *const timespec,
        uaddr2: *mut u32,
        val3: u32,
    ) -> c_int {
        if crate::syscall::is_bypass() {
            return self.inner.futex(uaddr, op, val, timeout, uaddr2, val3);
        }
        let cmd = op & FUTEX_CMD_MASK;
        if cmd != FUTEX_WAIT && cmd != FUTEX_WAIT_BITSET {
            return self.inner.futex(uaddr, op, val, timeout, uaddr2, val3);
        }
        // The kernel validates the timeout before queueing: EINVAL on a
        // negative tv_sec or a tv_nsec outside [0, 1e9).
        //
        // `FUTEX_WAIT` takes a relative timeout. `FUTEX_WAIT_BITSET` takes
        // an absolute timeout — `CLOCK_MONOTONIC` by default, or
        // `CLOCK_REALTIME` with `FUTEX_CLOCK_REALTIME`. An already-expired
        // absolute deadline maps to `0` so the loop returns `ETIMEDOUT`
        // immediately.
        let deadline = if timeout.is_null() {
            u64::MAX
        } else {
            // SAFETY: `timeout` is the caller's non-null timespec.
            let ts = unsafe { &*timeout };
            let Ok(timeout) = crate::common::duration_from_timespec(ts) else {
                crate::syscall::set_errno(libc::EINVAL);
                return -1;
            };
            if cmd == FUTEX_WAIT {
                crate::common::get_timeout_time(timeout)
            } else if op & FUTEX_CLOCK_REALTIME != 0 {
                // Absolute CLOCK_REALTIME — the same UNIX_EPOCH base as
                // `common::now()`.
                u64::try_from(timeout.as_nanos()).unwrap_or(u64::MAX)
            } else {
                // Absolute CLOCK_MONOTONIC: turn the instant into the time
                // remaining from now, then into the CLOCK_REALTIME-based
                // deadline the wait loop compares against.
                let mut mono = timespec {
                    tv_sec: 0,
                    tv_nsec: 0,
                };
                // SAFETY: `mono` is a valid out pointer; CLOCK_MONOTONIC
                // needs no per-process setup.
                if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut mono) } != 0 {
                    crate::syscall::set_errno(
                        std::io::Error::last_os_error()
                            .raw_os_error()
                            .unwrap_or(libc::EINVAL),
                    );
                    return -1;
                }
                let Ok(mono_now) = crate::common::duration_from_timespec(&mono) else {
                    crate::syscall::set_errno(libc::EINVAL);
                    return -1;
                };
                timeout
                    .checked_sub(mono_now)
                    .map_or(0, crate::common::get_timeout_time)
            }
        };
        // Kernel order: the word is compared once before queueing —
        // mismatch is -EAGAIN — then the waiter sleeps.
        // SAFETY: `uaddr` is the caller's futex word; an invalid pointer
        // faults here where the kernel would return EFAULT — the same
        // accepted divergence as the pselect6 argpack dereference.
        if unsafe { *uaddr } != val {
            crate::syscall::set_errno(libc::EAGAIN);
            return -1;
        }
        // There is no kernel wait queue to sleep on, so the word itself is
        // the wake source: any observed change reports a wake (`0`). A
        // change that flips back between slices leaves the logical state
        // unchanged, so continuing to wait stays correct for lock and
        // condvar protocols.
        let mut x = 1_u64;
        loop {
            let now = crate::common::now();
            if now >= deadline {
                crate::syscall::set_errno(libc::ETIMEDOUT);
                return -1;
            }
            let remaining = deadline.saturating_sub(now);
            _ = EventLoops::wait_event(Some(Duration::from_nanos(
                remaining.min(x.saturating_mul(1_000_000)),
            )));
            // SAFETY: same `uaddr` dereference as the entry check above.
            if unsafe { *uaddr } != val {
                return 0;
            }
            if x < 16 {
                x <<= 1;
            }
        }
    }
}
