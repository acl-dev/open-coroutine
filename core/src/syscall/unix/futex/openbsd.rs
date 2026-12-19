//! Cooperative `futex(2)` waits for OpenBSD.
//!
//! Reached through the `futex` symbol interpose (`impl_hook!(FUTEX, ...)`),
//! not through `syscall()` — std calls `libc::futex` directly here. Only
//! `FUTEX_WAIT` inside a coroutine is emulated: the futex word is polled
//! and the coroutine yields via `EventLoops::wait_event`. Every other op —
//! `FUTEX_WAKE`, `FUTEX_REQUEUE` — and every call made outside a coroutine
//! passes through to the real `libc::futex` entry point
//! (`constants::unix::futex`), so blocking semantics for plain threads and
//! non-wait ops are preserved.
//!
//! Emulation notes:
//! - A zero-timeout probe runs first: it never blocks, and the kernel's
//!   `copyin` turns a bad `uaddr` into `EFAULT` instead of the segfault a
//!   bare `read_volatile` would cause. `EAGAIN`/`ETIMEDOUT` from the probe
//!   shortcut the poll loop.
//! - `timeout` is a relative `timespec` on `CLOCK_MONOTONIC` (NULL means
//!   infinite), dereferenced once for the deadline.
//! - Wake latency is bounded by the `wait_event` slice (~10 ms), unlike a
//!   real `FUTEX_WAKE`.

use super::{monotonic_now_ns, timespec_ns};
use crate::common::constants::SLICE;
use crate::net::EventLoops;
use crate::scheduler::SchedulableCoroutine;
use crate::syscall::set_errno;
use libc::{c_int, timespec};
use std::time::Duration;

trait FutexSyscall {
    extern "C" fn futex(
        &self,
        uaddr: *mut u32,
        op: c_int,
        val: c_int,
        timeout: *const timespec,
        uaddr2: *mut u32,
    ) -> c_int;
}

impl_syscall!(FutexSyscallFacade, NioFutexSyscall, RawFutexSyscall,
    futex(uaddr: *mut u32, op: c_int, val: c_int, timeout: *const timespec, uaddr2: *mut u32) -> c_int
);

impl_facade!(FutexSyscallFacade, FutexSyscall,
    futex(uaddr: *mut u32, op: c_int, val: c_int, timeout: *const timespec, uaddr2: *mut u32) -> c_int
);

#[repr(C)]
#[derive(Debug, Copy, Clone, Default)]
struct NioFutexSyscall<I: FutexSyscall> {
    inner: I,
}

impl<I: FutexSyscall> FutexSyscall for NioFutexSyscall<I> {
    extern "C" fn futex(
        &self,
        uaddr: *mut u32,
        op: c_int,
        val: c_int,
        timeout: *const timespec,
        uaddr2: *mut u32,
    ) -> c_int {
        if is_futex_wait(op) && SchedulableCoroutine::current().is_some() {
            return futex_wait_cooperative(uaddr, val, timeout);
        }
        self.inner.futex(uaddr, op, val, timeout, uaddr2)
    }
}

impl_raw!(RawFutexSyscall, FutexSyscall,
    futex(uaddr: *mut u32, op: c_int, val: c_int, timeout: *const timespec, uaddr2: *mut u32) -> c_int
);

/// Whether this futex op is a blocking wait a coroutine can emulate.
/// `FUTEX_PRIVATE_FLAG` is masked off before comparing.
fn is_futex_wait(op: c_int) -> bool {
    (op & !libc::FUTEX_PRIVATE_FLAG) == libc::FUTEX_WAIT
}

/// Emulates `futex(2)` `FUTEX_WAIT` for a coroutine: poll the futex word and
/// yield the coroutine between checks instead of blocking the event-loop
/// thread in the kernel. Return values and errno match the real call:
/// `-1`/`EAGAIN` on value mismatch, `-1`/`ETIMEDOUT` on deadline expiry,
/// `-1`/`EINTR` if the wait is interrupted.
fn futex_wait_cooperative(uaddr: *mut u32, val: c_int, timeout: *const timespec) -> c_int {
    // Zero-timeout probe: `FUTEX_WAIT` with `timespec { 0, 0 }` returns
    // immediately — `EAGAIN` when the word already changed, `ETIMEDOUT` when
    // it would block, `EFAULT` for an untranslatable `uaddr`. Either way the
    // kernel validated the pointer before we dereference it in the loop.
    let zero = timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let probe = unsafe {
        (*crate::common::constants::unix::futex)(
            uaddr,
            libc::FUTEX_WAIT,
            val,
            &raw const zero,
            std::ptr::null_mut(),
        )
    };
    if probe != -1 {
        // Unreachable for FUTEX_WAIT (0 needs a wake, impossible with a zero
        // timeout) — return whatever the kernel said rather than guess.
        return probe;
    }
    match std::io::Error::last_os_error().raw_os_error() {
        Some(libc::ETIMEDOUT) => {}
        // EAGAIN (word already changed), EFAULT, EINTR and anything else
        // propagate with errno intact.
        _ => return -1,
    }

    // OpenBSD `FUTEX_WAIT` takes a relative timespec on CLOCK_MONOTONIC.
    let deadline = futex_deadline(timeout);
    let expected = val as u32;
    loop {
        // Same ordering as the kernel: value check first (EAGAIN), then
        // the timeout check.
        let current = unsafe { std::ptr::read_volatile(uaddr) };
        if current != expected {
            set_errno(libc::EAGAIN);
            return -1;
        }
        let wait = match deadline {
            Some(deadline) => {
                let now = monotonic_now_ns();
                if now >= deadline {
                    set_errno(libc::ETIMEDOUT);
                    return -1;
                }
                Duration::from_nanos(deadline - now).min(SLICE)
            }
            None => SLICE,
        };
        if EventLoops::wait_event(Some(wait)).is_err() {
            set_errno(libc::EINTR);
            return -1;
        }
    }
}

/// Absolute deadline in nanoseconds on `CLOCK_MONOTONIC`; `None` for an
/// infinite wait (NULL timeout pointer).
fn futex_deadline(timeout: *const timespec) -> Option<u64> {
    if timeout.is_null() {
        return None;
    }
    // SAFETY: the caller passed a valid `timespec` pointer; a bad pointer
    // faults here exactly as it would inside the real `futex` call.
    let ts = unsafe { &*timeout };
    Some(monotonic_now_ns().saturating_add(timespec_ns(ts)))
}
