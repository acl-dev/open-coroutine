//! Preemption control for the preemptive scheduler.
//!
//! The preemptive scheduler suspends a coroutine at arbitrary instruction
//! boundaries. Code that touches thread-local state or internal locks must not
//! be interrupted there: a second coroutine on the same thread would re-enter
//! the very state the first one is mutating (double `RefCell` borrow, a
//! non-reentrant lock whose owner can no longer run, ...).
//!
//! [`PreemptGuard`] marks such a critical section as non-preemptible. The
//! monitor checks [`is_disabled`] before suspending on both platforms (SIGURG
//! handler on unix, `do_preempt` on windows), so the coroutine is suspended at
//! the next preemption point after the guard is released instead.

#[cfg(any(feature = "log", feature = "preemptive"))]
use std::cell::Cell;

#[cfg(feature = "log")]
use std::marker::PhantomData;

thread_local! {
    /// Nesting depth of non-preemptible critical sections on this thread.
    #[cfg(any(feature = "log", feature = "preemptive"))]
    static PREEMPT_DISABLED: Cell<u32> = const { Cell::new(0) };
}

/// Keeps the monitor from suspending the current coroutine while alive.
///
/// Guards nest; preemption is re-enabled when the outermost one is dropped.
#[cfg(feature = "log")]
#[derive(Debug)]
pub(crate) struct PreemptGuard {
    /// A critical section belongs to the thread that entered it.
    _not_send: PhantomData<*const ()>,
}

#[cfg(feature = "log")]
impl PreemptGuard {
    /// Enters a non-preemptible critical section on the current thread.
    pub(crate) fn new() -> Self {
        PREEMPT_DISABLED.with(|count| count.set(count.get().saturating_add(1)));
        Self {
            _not_send: PhantomData,
        }
    }
}

#[cfg(feature = "log")]
impl Drop for PreemptGuard {
    fn drop(&mut self) {
        PREEMPT_DISABLED.with(|count| count.set(count.get().saturating_sub(1)));
    }
}

/// Whether the current thread is inside a non-preemptible critical section.
#[cfg(feature = "preemptive")]
#[must_use]
pub(crate) fn is_disabled() -> bool {
    // `try_with` keeps the monitor safe during thread teardown, when TLS may
    // already be destroyed.
    PREEMPT_DISABLED
        .try_with(|count| count.get() > 0)
        .unwrap_or(false)
}

// The guard only exists with the logger; `is_disabled` alone cannot be
// exercised meaningfully, so the test needs both features.
#[cfg(all(test, feature = "log", feature = "preemptive"))]
mod tests {
    use super::{PreemptGuard, is_disabled};

    #[test]
    fn guard_nests_and_restores_after_drop() {
        assert!(!is_disabled());

        let outer = PreemptGuard::new();
        assert!(is_disabled());

        {
            let _inner = PreemptGuard::new();
            assert!(is_disabled());
        }
        assert!(is_disabled());

        drop(outer);
        assert!(!is_disabled());
    }
}
