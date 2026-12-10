//! Per-thread re-entrancy guard.
//!
//! Framework code can call into functions that are themselves interposed. For
//! example, emitting a log record writes to stdout, whose lock is a
//! `pthread_mutex_t` on unix. With `pthread_mutex_lock`/`unlock` interposed,
//! taking that lock re-enters the syscall hook, which emits another log record,
//! and so on until the stack overflows. Work that must not be re-entered wraps
//! itself in `with_guard`; interception checks `is_guarded` and calls the
//! real symbol while the guard is active.
//!
//! The depth is per-thread, not per-coroutine. A guard only covers a
//! synchronous closure and therefore never spans a suspension, so no other
//! coroutine can run on the same thread while it is active.

use std::cell::Cell;

thread_local! {
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

#[derive(Debug)]
struct ReentrantGuard;

impl Drop for ReentrantGuard {
    fn drop(&mut self) {
        _ = DEPTH.try_with(|depth| depth.set(depth.get().saturating_sub(1)));
    }
}

/// Runs `f` inside the current thread's re-entrancy guard and returns its
/// result.
#[doc(hidden)]
pub fn with_guard<F: FnOnce() -> R, R>(f: F) -> R {
    _ = DEPTH.try_with(|depth| depth.set(depth.get().saturating_add(1)));
    let _guard = ReentrantGuard;
    f()
}

/// Returns `true` while the current thread is inside a re-entrancy guard.
#[doc(hidden)]
#[must_use]
pub fn is_guarded() -> bool {
    DEPTH.try_with(|depth| depth.get() > 0).unwrap_or(false)
}
