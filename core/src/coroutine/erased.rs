//! Type-erased access to the coroutine running on this thread.
//!
//! The `COROUTINE` thread-local stores a type-erased coroutine pointer, but
//! `CoroutineState<Yield, Return>`'s size depends on `Return`, so casting that
//! pointer back to a concrete `Coroutine<...>` reads a mismatched layout
//! whenever the running coroutine has another type. The handle therefore only
//! carries the id and the type-erased suspend/cancel functions, which are
//! generated in the coroutine's own monomorphization — so the cast back to
//! `Coroutine<Param, Yield, Return>` happens where the types are known.
use crate::coroutine::Coroutine;
use crate::coroutine::suspender::Suspender;
use std::cell::Cell;

/// Type-erased handle of the coroutine running on this thread.
#[derive(Debug, Copy, Clone)]
pub(crate) struct RunningCo {
    /// Id of the coroutine (`Coroutine::id`), used to check that the coroutine
    /// running on this thread is the one the handle was published for.
    pub(crate) id: u64,
    // `co` is read by the suspend/cancel calls, which only exist under
    // `preemptive` or off-aarch64.
    #[cfg_attr(
        all(not(feature = "preemptive"), unix, target_arch = "aarch64"),
        allow(dead_code)
    )]
    pub(crate) co: *const std::ffi::c_void,
    /// Suspends the coroutine, yielding its preemption value.
    #[cfg_attr(not(feature = "preemptive"), allow(dead_code))]
    pub(crate) suspend: unsafe fn(*const std::ffi::c_void),
    /// Cancels the coroutine, yielding its cancellation value.
    pub(crate) cancel: unsafe fn(*const std::ffi::c_void),
}

fn no_suspend(_co: *const std::ffi::c_void) {}

thread_local! {
    // `Cell<RunningCo>` has no drop glue, so first access on a thread never
    // registers a TLS destructor — the handle is probed from the preempt
    // signal handler.
    static CURRENT_CO: Cell<RunningCo> = const {
        Cell::new(RunningCo {
            id: 0,
            co: std::ptr::null(),
            suspend: no_suspend,
            cancel: no_suspend,
        })
    };
}

/// The handle of the coroutine running on this thread; `id == 0` = none.
pub(crate) fn current_co() -> RunningCo {
    CURRENT_CO.get()
}

/// Publish the handle of the coroutine about to run; returns the previous one.
pub(super) fn enter_co(running: RunningCo) -> RunningCo {
    CURRENT_CO.replace(running)
}

/// Restore the handle published before the current resume span.
pub(super) fn exit_co(previous: RunningCo) {
    CURRENT_CO.set(previous);
}

/// Suspend the running coroutine, yielding its preemption value.
///
/// The value is provided by whoever resumed the coroutine
/// ([`Coroutine::resume_with_preempt_after`]); the resumer receives it as
/// `CoroutineState::Suspend(value, _)`. A coroutine without a value is not
/// preemptible.
#[cfg(feature = "preemptive")]
pub(crate) fn suspend_current_for_preempt() {
    let running = current_co();
    if running.id == 0 {
        return;
    }
    // SAFETY: `running.co` points to the coroutine published by
    // `resume_with_preempt_after`, and `running.suspend` was generated in
    // that coroutine's own monomorphization.
    unsafe { (running.suspend)(running.co) };
}

/// Cancel the running coroutine, yielding its cancellation value.
///
/// The value is dropped by `raw_resume`, which reports
/// `CoroutineState::Canceled` instead — the resumer never sees it.
pub(crate) fn cancel_current() {
    let running = current_co();
    if running.id == 0 {
        return;
    }
    // SAFETY: see `suspend_current_for_preempt`.
    unsafe { (running.cancel)(running.co) };
}

/// Suspends the coroutine, yielding its preemption value.
///
/// Generated in the coroutine's own monomorphization, so the cast back to
/// `Coroutine<Param, Yield, Return>` — and the read of its suspender — happen
/// where the types are known.
pub(super) unsafe fn suspend_erased<Param, Yield, Return>(co: *const std::ffi::c_void) {
    // SAFETY: `co` is the `Coroutine<Param, Yield, Return>` published by
    // `resume_with_preempt_after` for this very coroutine.
    let co = unsafe { &*co.cast::<Coroutine<'_, Param, Yield, Return>>() };
    let Some(value) = co.preempt_yield.take() else {
        return;
    };
    // The value is consumed, so the monitor must not keep signalling this
    // thread — otherwise the coroutine would be interrupted for nothing.
    #[cfg(feature = "preemptive")]
    crate::monitor::publish_no_value();
    let Some(suspender) = Suspender::<Param, Yield>::current() else {
        return;
    };
    let _ = suspender.suspend_with(value);
}

#[cfg(all(unix, any(target_arch = "aarch64", target_arch = "x86_64")))]
thread_local! {
    /// Whether the cancel trampoline rewrote its saved link register
    /// to an LSDA-covered call site, making `force_unwind` safe.
    static CANCEL_UNWINDABLE: Cell<bool> = const { Cell::new(false) };
}

#[cfg(all(unix, any(target_arch = "aarch64", target_arch = "x86_64")))]
pub(crate) fn mark_handler_cancel_unwindable() {
    CANCEL_UNWINDABLE.set(true);
}

#[cfg(all(unix, any(target_arch = "aarch64", target_arch = "x86_64")))]
fn take_handler_cancel_unwindable() -> bool {
    CANCEL_UNWINDABLE.replace(false)
}

#[cfg(not(all(unix, any(target_arch = "aarch64", target_arch = "x86_64"))))]
fn take_handler_cancel_unwindable() -> bool {
    false
}

/// Cancels the coroutine, yielding its cancellation value.
///
/// The value is dropped by `raw_resume`, which reports
/// `CoroutineState::Canceled` instead.
pub(super) unsafe fn cancel_erased<Param, Yield, Return>(co: *const std::ffi::c_void) {
    // SAFETY: see `suspend_erased`.
    let co = unsafe { &*co.cast::<Coroutine<'_, Param, Yield, Return>>() };
    let Some(value) = co.cancel_yield.take() else {
        // Without a value the coroutine cannot be suspended right away.
        return;
    };
    let Some(suspender) = Suspender::<Param, Yield>::current() else {
        return;
    };
    let unwindable = take_handler_cancel_unwindable();
    suspender.cancel_with_origin(value, unwindable);
}
