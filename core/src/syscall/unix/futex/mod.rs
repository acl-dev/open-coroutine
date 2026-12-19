//! Cooperative `futex` waits.
//!
//! The dispatch signature is platform-defined: Linux/Android reach futex
//! only through `syscall(SYS_futex, ...)` and keep the six raw `c_long`
//! argument slots; OpenBSD exports a real `libc::futex` symbol and uses its
//! native five-argument signature. Each submodule owns its trait, dispatch
//! chain and emulation details; only the `futex` entry point name is shared.

#[cfg(any(target_os = "linux", target_os = "android"))]
mod linux;
#[cfg(target_os = "openbsd")]
mod openbsd;

#[cfg(any(target_os = "linux", target_os = "android"))]
pub use linux::futex;
#[cfg(target_os = "openbsd")]
pub use openbsd::futex;

use libc::timespec;

/// `CLOCK_MONOTONIC` now in nanoseconds; on `clock_gettime` failure the
/// result is zero and deadline math degrades to immediate expiry checks.
pub(super) fn monotonic_now_ns() -> u64 {
    let mut ts = timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // `clock_gettime` is not hooked.
    let _ = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut ts) };
    timespec_ns(&ts)
}

pub(super) fn timespec_ns(ts: &timespec) -> u64 {
    u64::try_from(ts.tv_sec)
        .unwrap_or(0)
        .saturating_mul(1_000_000_000)
        .saturating_add(u64::try_from(ts.tv_nsec).unwrap_or(0))
}
