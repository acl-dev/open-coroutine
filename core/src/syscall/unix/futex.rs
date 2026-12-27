//! Cooperative `SYS_futex` waits for Linux/Android.
//!
//! Reached only through `unix::syscall`'s `SYS_futex` route — Linux exposes no
//! `libc::futex` symbol. `FUTEX_WAIT` and `FUTEX_WAIT_BITSET` keep the kernel
//! futex authoritative via zero-timeout probes and yield the coroutine through
//! `EventLoops::wait_event` between slices (matching `ppoll`/`pselect`), so
//! waiting never blocks the event-loop thread. Every other op (`WAKE`,
//! `REQUEUE`, PI ops, ...) passes straight through to the real syscall.

use crate::common::constants::SLICE;
use crate::io::EventLoops;
use libc::timespec;
use std::ffi::c_int;
use std::time::Duration;

impl_trait!(
    FutexSyscall,
    futex(
        uaddr: *mut u32,
        op: c_int,
        val: u32,
        timeout: *const timespec,
        uaddr2: *mut u32,
        val3: u32
    ) -> c_int
);

impl_syscall!(FutexSyscallFacade, NioFutexSyscall, RawFutexSyscall,
    futex(
        uaddr: *mut u32,
        op: c_int,
        val: u32,
        timeout: *const timespec,
        uaddr2: *mut u32,
        val3: u32
    ) -> c_int
);

/// Hand-written facade matching `WriteSyscallFacade`: both bypass and true
/// reentrancy (e.g. a `std::sync::Mutex` acquired inside another hooked
/// syscall's facade/logging path) must short-circuit straight to
/// `RawFutexSyscall` instead of entering `NioFutexSyscall` and yielding.
#[repr(C)]
#[derive(Debug, Default)]
struct FutexSyscallFacade<I: FutexSyscall> {
    inner: I,
}

impl<I: FutexSyscall> FutexSyscall for FutexSyscallFacade<I> {
    fn futex(
        &self,
        uaddr: *mut u32,
        op: c_int,
        val: u32,
        timeout: *const timespec,
        uaddr2: *mut u32,
        val3: u32,
    ) -> c_int {
        if crate::syscall::is_bypass() || crate::syscall::is_reentrant() {
            return RawFutexSyscall::default().futex(uaddr, op, val, timeout, uaddr2, val3);
        }
        let _guard = crate::syscall::ReentrantGuard::new();
        let syscall_name = crate::common::constants::SyscallName::futex;
        crate::info!("enter syscall {}", syscall_name);
        if let Some(co) = crate::scheduler::SchedulableCoroutine::current() {
            let new_state = crate::common::constants::SyscallState::Executing;
            if co.syscall((), syscall_name, new_state).is_err() {
                crate::error!(
                    "{} change to syscall {} {} failed !",
                    co.name(),
                    syscall_name,
                    new_state
                );
            }
        }
        let r = self.inner.futex(uaddr, op, val, timeout, uaddr2, val3);
        // Coroutine bookkeeping and logging run below the syscall layers and
        // can clobber errno, so preserve it across them.
        let saved_errno = std::io::Error::last_os_error();
        if let Some(co) = crate::scheduler::SchedulableCoroutine::current()
            && co.running().is_err()
        {
            crate::error!("{} change to running state failed !", co.name());
        }
        crate::info!("exit syscall {} {:?} {}", syscall_name, r, saved_errno);
        if let Some(e) = saved_errno.raw_os_error() {
            crate::syscall::set_errno(e);
        }
        r
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum WaitClock {
    Monotonic,
    Realtime,
}

fn clock_now(clock: WaitClock) -> Duration {
    let clock_id = match clock {
        WaitClock::Monotonic => libc::CLOCK_MONOTONIC,
        WaitClock::Realtime => libc::CLOCK_REALTIME,
    };
    let mut ts = timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // `clock_gettime` is not hooked.
    if unsafe { libc::clock_gettime(clock_id, &raw mut ts) } != 0 {
        return Duration::ZERO;
    }
    Duration::new(
        u64::try_from(ts.tv_sec).unwrap_or(0),
        u32::try_from(ts.tv_nsec).unwrap_or(0),
    )
}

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
        let cmd = op & libc::FUTEX_CMD_MASK;
        let clock = match cmd {
            libc::FUTEX_WAIT => {
                // Linux rejects FUTEX_CLOCK_REALTIME on FUTEX_WAIT (ENOSYS);
                // pass through so the kernel reports the error unchanged.
                if op & libc::FUTEX_CLOCK_REALTIME != 0 {
                    return self.inner.futex(uaddr, op, val, timeout, uaddr2, val3);
                }
                WaitClock::Monotonic
            }
            libc::FUTEX_WAIT_BITSET => {
                if op & libc::FUTEX_CLOCK_REALTIME != 0 {
                    WaitClock::Realtime
                } else {
                    WaitClock::Monotonic
                }
            }
            _ => return self.inner.futex(uaddr, op, val, timeout, uaddr2, val3),
        };
        let deadline = if timeout.is_null() {
            None
        } else {
            // SAFETY: `timeout` is non-null and points at the caller's timespec.
            let dur = match crate::common::duration_from_timespec(unsafe { &*timeout }) {
                Ok(d) => d,
                Err(errno) => {
                    crate::syscall::set_errno(errno);
                    return -1;
                }
            };
            // `FUTEX_WAIT` takes a relative duration on `CLOCK_MONOTONIC`;
            // `FUTEX_WAIT_BITSET` takes an absolute timestamp on `clock`.
            let target = if cmd == libc::FUTEX_WAIT_BITSET {
                dur
            } else {
                clock_now(clock).saturating_add(dur)
            };
            Some((clock, target))
        };
        // A zero timespec is relative 0 for `FUTEX_WAIT` and epoch 0 (always
        // in the past) for `FUTEX_WAIT_BITSET`, so the kernel validates `uaddr`,
        // `val3`, and `*uaddr == val` atomically without blocking this OS thread.
        let zero = timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        loop {
            let r = self.inner.futex(uaddr, op, val, &raw const zero, uaddr2, val3);
            if r == 0 {
                return 0;
            }
            if r != -1 {
                return r;
            }
            if std::io::Error::last_os_error().raw_os_error() != Some(libc::ETIMEDOUT) {
                // Propagates EAGAIN (value changed), EFAULT, EINVAL (e.g.
                // val3 == 0), EINTR (per futex(2), WAIT/WAIT_BITSET are not
                // restarted), ENOSYS, etc. with errno intact.
                return -1;
            }
            let wait = if let Some((clock, target)) = deadline {
                let left = target.saturating_sub(clock_now(clock));
                if left.is_zero() {
                    crate::syscall::set_errno(libc::ETIMEDOUT);
                    return -1;
                }
                left.min(SLICE)
            } else {
                SLICE
            };
            if EventLoops::wait_event(Some(wait)).is_err() {
                crate::syscall::set_errno(libc::ETIMEDOUT);
                return -1;
            }
        }
    }
}

impl_raw!(
    RawFutexSyscall,
    FutexSyscall,
    futex(
        uaddr: *mut u32,
        op: c_int,
        val: u32,
        timeout: *const timespec,
        uaddr2: *mut u32,
        val3: u32
    ) -> c_int
);

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::atomic::AtomicU32;

    struct MockFutex {
        calls: Cell<usize>,
        last_op: Cell<c_int>,
        last_val3: Cell<u32>,
        return_val: c_int,
        errno: c_int,
    }

    impl MockFutex {
        fn new(return_val: c_int, errno: c_int) -> Self {
            Self {
                calls: Cell::new(0),
                last_op: Cell::new(0),
                last_val3: Cell::new(0),
                return_val,
                errno,
            }
        }
    }

    impl FutexSyscall for MockFutex {
        fn futex(
            &self,
            _uaddr: *mut u32,
            op: c_int,
            _val: u32,
            _timeout: *const timespec,
            _uaddr2: *mut u32,
            val3: u32,
        ) -> c_int {
            self.calls.set(self.calls.get() + 1);
            self.last_op.set(op);
            self.last_val3.set(val3);
            if self.return_val == -1 {
                crate::syscall::set_errno(self.errno);
            }
            self.return_val
        }
    }

    #[test]
    fn passthrough_non_wait_ops_and_wait_with_clock_realtime() {
        let word = AtomicU32::new(0);
        let mock = MockFutex::new(3, 0);
        let nio = NioFutexSyscall { inner: mock };
        let r = nio.futex(
            word.as_ptr(),
            libc::FUTEX_WAKE | libc::FUTEX_PRIVATE_FLAG,
            3,
            std::ptr::null(),
            std::ptr::null_mut(),
            0,
        );
        assert_eq!(r, 3);
        assert_eq!(nio.inner.calls.get(), 1);

        let mock = MockFutex::new(-1, libc::ENOSYS);
        let nio = NioFutexSyscall { inner: mock };
        let r = nio.futex(
            word.as_ptr(),
            libc::FUTEX_WAIT | libc::FUTEX_PRIVATE_FLAG | libc::FUTEX_CLOCK_REALTIME,
            0,
            std::ptr::null(),
            std::ptr::null_mut(),
            0,
        );
        assert_eq!(r, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ENOSYS)
        );
        assert_eq!(nio.inner.calls.get(), 1);
    }

    #[test]
    fn propagates_eagain_and_eintr_without_retrying() {
        let word = AtomicU32::new(0);
        for err in [libc::EAGAIN, libc::EINTR, libc::EINVAL] {
            let nio = NioFutexSyscall {
                inner: MockFutex::new(-1, err),
            };
            let r = nio.futex(
                word.as_ptr(),
                libc::FUTEX_WAIT_BITSET | libc::FUTEX_PRIVATE_FLAG,
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
                0b1010,
            );
            assert_eq!(r, -1);
            assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(err));
            assert_eq!(nio.inner.calls.get(), 1);
            assert_eq!(nio.inner.last_val3.get(), 0b1010);
            assert_eq!(
                nio.inner.last_op.get(),
                libc::FUTEX_WAIT_BITSET | libc::FUTEX_PRIVATE_FLAG
            );
        }
    }

    #[test]
    fn rejects_invalid_timespec_before_kernel_call() {
        let word = AtomicU32::new(0);
        let bad = timespec {
            tv_sec: 0,
            tv_nsec: 1_000_000_000,
        };
        let nio = NioFutexSyscall {
            inner: MockFutex::new(0, 0),
        };
        let r = nio.futex(
            word.as_ptr(),
            libc::FUTEX_WAIT | libc::FUTEX_PRIVATE_FLAG,
            0,
            &raw const bad,
            std::ptr::null_mut(),
            0,
        );
        assert_eq!(r, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::EINVAL)
        );
        assert_eq!(nio.inner.calls.get(), 0);
    }

    #[test]
    fn wait_bitset_past_deadline_returns_etimedout_after_probe() {
        let word = AtomicU32::new(0);
        let past = timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        for clock_flag in [0, libc::FUTEX_CLOCK_REALTIME] {
            let nio = NioFutexSyscall {
                inner: MockFutex::new(-1, libc::ETIMEDOUT),
            };
            let r = nio.futex(
                word.as_ptr(),
                libc::FUTEX_WAIT_BITSET | libc::FUTEX_PRIVATE_FLAG | clock_flag,
                0,
                &raw const past,
                std::ptr::null_mut(),
                libc::FUTEX_BITSET_MATCH_ANY.cast_unsigned(),
            );
            assert_eq!(r, -1);
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::ETIMEDOUT)
            );
            assert_eq!(nio.inner.calls.get(), 1);
        }
    }

    #[test]
    fn real_futex_wake_and_wait_errors() {
        let word = AtomicU32::new(42);
        let r = futex(
            word.as_ptr(),
            libc::FUTEX_WAKE | libc::FUTEX_PRIVATE_FLAG,
            1,
            std::ptr::null(),
            std::ptr::null_mut(),
            0,
        );
        assert_eq!(r, 0);

        let r = futex(
            word.as_ptr(),
            libc::FUTEX_WAIT | libc::FUTEX_PRIVATE_FLAG,
            99,
            std::ptr::null(),
            std::ptr::null_mut(),
            0,
        );
        assert_eq!(r, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::EAGAIN)
        );

        let r = futex(
            word.as_ptr(),
            libc::FUTEX_WAIT_BITSET | libc::FUTEX_PRIVATE_FLAG,
            42,
            std::ptr::null(),
            std::ptr::null_mut(),
            0,
        );
        assert_eq!(r, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::EINVAL)
        );
    }
}
