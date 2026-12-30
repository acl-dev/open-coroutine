use crate::coroutine::Coroutine;
use crate::coroutine::suspender::Suspender;
use std::cell::Cell;
use std::ffi::c_void;

// Type-erased handle of the coroutine running on this thread.
//
// The `COROUTINE` thread-local stores a type-erased coroutine pointer, but
// `CoroutineState<Yield, Return>`'s size depends on `Return`, so casting that
// pointer back to a concrete `Coroutine<...>` reads a mismatched layout
// whenever the running coroutine has another type. The handle therefore only
// carries the id and the type-erased suspend/cancel functions, which are
// generated in the coroutine's own monomorphization — so the cast back to
// `Coroutine<Param, Yield, Return>` happens where the types are known.
#[derive(Debug, Copy, Clone)]
pub(crate) struct RunningCo {
    /// Id of the coroutine (`Coroutine::id`), used to check that the coroutine
    /// running on this thread is the one the handle was published for.
    pub(crate) id: u64,
    /// The coroutine object (`Coroutine<Param, Yield, Return>`).
    co: *const c_void,
    /// Suspends the coroutine, yielding its preemption value.
    #[cfg(feature = "preemptive")]
    suspend: unsafe fn(*const c_void, crate::monitor::PreemptGuard),
    /// Cancels the coroutine, yielding its cancellation value.
    cancel: unsafe fn(*const c_void),
}

fn no_cancel(_co: *const c_void) {}
#[cfg(feature = "preemptive")]
fn no_suspend(_co: *const c_void, _guard: crate::monitor::PreemptGuard) {}

thread_local! {
    // `Cell<RunningCo>` has no drop glue, so first access on a thread never
    // registers a TLS destructor — the handle is probed from the preempt
    // signal handler.
    static CURRENT_CO: Cell<RunningCo> = const {
        Cell::new(RunningCo {
            id: 0,
            co: std::ptr::null(),
            #[cfg(feature = "preemptive")]
            suspend: no_suspend,
            cancel: no_cancel,
        })
    };
}

/// The handle of the coroutine running on this thread; `id == 0` = none.
pub(crate) fn current_co() -> RunningCo {
    CURRENT_CO.get()
}

/// Publish the handle of the coroutine about to run; returns the previous one.
///
/// The suspend/cancel shims are generated in the coroutine's own
/// monomorphization, so the cast back to `Coroutine<Param, Yield, Return>`
/// happens where the types are known.
pub(crate) fn enter_co<Param, Yield, Return>(
    co: &Coroutine<'_, Param, Yield, Return>,
) -> RunningCo {
    CURRENT_CO.replace(RunningCo {
        id: co.id(),
        co: std::ptr::from_ref(co).cast(),
        #[cfg(feature = "preemptive")]
        suspend: suspend_erased::<Param, Yield, Return>,
        cancel: cancel_erased::<Param, Yield, Return>,
    })
}

/// Restore the handle published before the current resume span.
pub(crate) fn exit_co(previous: RunningCo) {
    CURRENT_CO.set(previous);
}

/// Suspends the coroutine, yielding its preemption value.
///
/// Generated in the coroutine's own monomorphization, so the cast back to
/// `Coroutine<Param, Yield, Return>` — and the read of its suspender — happen
/// where the types are known.
#[cfg(feature = "preemptive")]
unsafe fn suspend_erased<Param, Yield, Return>(
    co: *const c_void,
    guard: crate::monitor::PreemptGuard,
) {
    // SAFETY: `co` is the `Coroutine<Param, Yield, Return>` published by
    // `enter_co` for this very coroutine.
    let co = unsafe { &*co.cast::<Coroutine<'_, Param, Yield, Return>>() };
    let Some(value) = co.preempt_yield.take() else {
        return;
    };
    let Some(suspender) = Suspender::<Param, Yield>::current() else {
        co.preempt_yield.set(Some(value));
        return;
    };
    // The value is consumed, so the monitor must not keep signalling this
    // thread — otherwise the coroutine would be interrupted for nothing.
    // Release `in_preempt` only after `has_value = false` is published so no
    // new preempt signal can pass `due_running_id` while this coroutine
    // switches out.
    crate::monitor::publish_no_value();
    guard.release();
    let _ = suspender.suspend_with(value);
}

/// Cancels the coroutine, yielding its cancellation value.
///
/// The value is dropped by `raw_resume`, which reports
/// `CoroutineState::Canceled` instead.
unsafe fn cancel_erased<Param, Yield, Return>(co: *const c_void) {
    // SAFETY: see `suspend_erased`.
    let co = unsafe { &*co.cast::<Coroutine<'_, Param, Yield, Return>>() };
    let Some(value) = co.cancel_yield.take() else {
        // Without a value the coroutine cannot be suspended right away.
        return;
    };
    let Some(suspender) = Suspender::<Param, Yield>::current() else {
        return;
    };
    suspender.cancel_with(value);
}

/// Suspend the running coroutine, yielding its preemption value.
///
/// The value is provided by whoever resumed the coroutine
/// ([`Coroutine::resume_with_preempt_after`]); the resumer receives it as
/// `CoroutineState::Suspend(value, _)`. A coroutine without a value is not
/// preemptible.
#[cfg(feature = "preemptive")]
pub(crate) fn suspend_current_for_preempt(guard: crate::monitor::PreemptGuard) {
    let running = current_co();
    if running.id == 0 {
        return;
    }
    // SAFETY: `running.co` points to the coroutine published by
    // `enter_co`, and `running.suspend` was generated in that coroutine's
    // own monomorphization.
    unsafe { (running.suspend)(running.co, guard) };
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
