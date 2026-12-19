//! Cooperative `SYS_futex` waits for Linux/Android.
//!
//! Reached through the `syscall` interpose (`unix::syscall` router), never
//! through a `libc::futex` symbol — none exists. Only `FUTEX_WAIT` /
//! `FUTEX_WAIT_BITSET` inside a coroutine is emulated: the futex word is
//! polled and the coroutine yields via `EventLoops::wait_event`, mirroring
//! `NioPthreadMutexLockSyscall`. Every other op — `FUTEX_WAKE`, requeue/PI
//! ops — and every call made outside a coroutine passes through to the real
//! entry point (`constants::unix::futex`, which forwards through
//! `syscall(SYS_futex, ...)`), so blocking semantics for plain threads and
//! non-wait ops are preserved.
//!
//! Emulation notes:
//! - A zero-timeout probe syscall runs first: it never blocks, and the
//!   kernel's `access_ok` turns a bad `uaddr` into `EFAULT` instead of the
//!   segfault a bare `read_volatile` would cause. `EAGAIN`/`ETIMEDOUT` from
//!   the probe shortcut the poll loop.
//! - `timeout` is dereferenced once for the deadline; a bad pointer still
//!   faults — `std` always passes a valid `timespec`.
//! - Wake latency is bounded by the `wait_event` slice (~10 ms), unlike a
//!   real `FUTEX_WAKE`. Shared (non-`PRIVATE`) futexes work identically —
//!   the poller watches the word, not the kernel wait queue.

use super::{monotonic_now_ns, timespec_ns};
use crate::common::constants::SLICE;
use crate::net::EventLoops;
use crate::scheduler::SchedulableCoroutine;
use crate::syscall::set_errno;
use libc::{c_long, timespec};
use std::time::Duration;

trait FutexSyscall {
    extern "C" fn futex(
        &self,
        uaddr: c_long,
        futex_op: c_long,
        val: c_long,
        timeout: c_long,
        uaddr2: c_long,
        val3: c_long,
    ) -> c_long;
}

impl_syscall!(FutexSyscallFacade, NioFutexSyscall, RawFutexSyscall,
    futex(uaddr: c_long, futex_op: c_long, val: c_long, timeout: c_long, uaddr2: c_long, val3: c_long) -> c_long
);

impl_facade!(FutexSyscallFacade, FutexSyscall,
    futex(uaddr: c_long, futex_op: c_long, val: c_long, timeout: c_long, uaddr2: c_long, val3: c_long) -> c_long
);

#[repr(C)]
#[derive(Debug, Copy, Clone, Default)]
struct NioFutexSyscall<I: FutexSyscall> {
    inner: I,
}

impl<I: FutexSyscall> FutexSyscall for NioFutexSyscall<I> {
    extern "C" fn futex(
        &self,
        uaddr: c_long,
        futex_op: c_long,
        val: c_long,
        timeout: c_long,
        uaddr2: c_long,
        val3: c_long,
    ) -> c_long {
        if is_futex_wait(futex_op) && SchedulableCoroutine::current().is_some() {
            eprintln!("[futexdbg] emulate wait uaddr={uaddr:#x} op={futex_op:#x} val={val:#x} timeout={timeout:#x}");
            return futex_wait_cooperative(uaddr, futex_op, val, timeout);
        }
        eprintln!("[futexdbg] passthrough uaddr={uaddr:#x} op={futex_op:#x} val={val:#x}");
        let r = self.inner.futex(uaddr, futex_op, val, timeout, uaddr2, val3);
        eprintln!("[futexdbg] inner returned r={r} current={:?}", SchedulableCoroutine::current().map(|c| c.name()));
        r
    }
}

/// Whether this futex op is a blocking wait a coroutine can emulate.
fn is_futex_wait(op: c_long) -> bool {
    let cmd = futex_cmd(op);
    cmd == c_long::from(libc::FUTEX_WAIT) || cmd == c_long::from(libc::FUTEX_WAIT_BITSET)
}

fn futex_cmd(op: c_long) -> c_long {
    op & c_long::from(libc::FUTEX_CMD_MASK)
}

/// Emulates `SYS_futex` `FUTEX_WAIT`/`FUTEX_WAIT_BITSET` for a coroutine:
/// poll the futex word and yield the coroutine between checks instead of
/// blocking the event-loop thread in the kernel. Return values and errno
/// match the real syscall: `-1`/`EAGAIN` on value mismatch, `-1`/`ETIMEDOUT`
/// on deadline expiry, `-1`/`EINTR` if the wait is interrupted.
fn futex_wait_cooperative(uaddr: c_long, op: c_long, val: c_long, timeout: c_long) -> c_long {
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
            c_long::from(libc::FUTEX_WAIT | libc::FUTEX_PRIVATE_FLAG),
            val,
            &raw const zero as c_long,
            0,
            0,
        )
    };
    if probe != -1 {
        // Unreachable for FUTEX_WAIT (0 needs a wake, impossible with a zero
        // timeout) — return whatever the kernel said rather than guess.
        return probe;
    }
    eprintln!("[futexdbg] probe={probe} errno={:?}", std::io::Error::last_os_error().raw_os_error());
    match std::io::Error::last_os_error().raw_os_error() {
        Some(libc::ETIMEDOUT) => {}
        // EAGAIN (word already changed), EFAULT, EINTR and anything else
        // propagate with errno intact.
        _ => return -1,
    }
    eprintln!("[futexdbg] enter poll loop");

    let cmd = futex_cmd(op);
    // FUTEX_WAIT_BITSET takes an absolute abstime on the clock selected by
    // FUTEX_CLOCK_REALTIME (default CLOCK_MONOTONIC); FUTEX_WAIT takes a
    // relative timespec, always on CLOCK_MONOTONIC.
    let clock = if cmd == c_long::from(libc::FUTEX_WAIT_BITSET)
        && op & c_long::from(libc::FUTEX_CLOCK_REALTIME) != 0
    {
        WaitClock::Realtime
    } else {
        WaitClock::Monotonic
    };
    let deadline = futex_deadline(cmd, timeout);
    // The kernel compares the low 32 bits of `val` against `*uaddr`.
    let expected = val & 0xFFFF_FFFF;
    loop {
        // Same ordering as the kernel: value check first (EAGAIN), then
        // the timeout check.
        let current = unsafe { std::ptr::read_volatile(uaddr as *const u32) };
        if i64::from(current) != expected {
            set_errno(libc::EAGAIN);
            return -1;
        }
        let wait = match deadline {
            Some(deadline) => {
                let now = futex_now(clock);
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

#[derive(Copy, Clone)]
enum WaitClock {
    Monotonic,
    Realtime,
}

fn futex_now(clock: WaitClock) -> u64 {
    match clock {
        WaitClock::Monotonic => monotonic_now_ns(),
        WaitClock::Realtime => crate::common::now(),
    }
}

/// Absolute deadline in nanoseconds on `clock`; `None` for an infinite wait
/// (NULL timeout pointer).
fn futex_deadline(cmd: c_long, timeout: c_long) -> Option<u64> {
    if timeout == 0 {
        return None;
    }
    let ts = unsafe { &*(timeout as *const timespec) };
    let ts_ns = timespec_ns(ts);
    if cmd == c_long::from(libc::FUTEX_WAIT_BITSET) {
        Some(ts_ns)
    } else {
        // FUTEX_WAIT: relative timespec, always CLOCK_MONOTONIC.
        Some(monotonic_now_ns().saturating_add(ts_ns))
    }
}

impl_raw!(RawFutexSyscall, FutexSyscall,
    futex(uaddr: c_long, futex_op: c_long, val: c_long, timeout: c_long, uaddr2: c_long, val3: c_long) -> c_long
);
