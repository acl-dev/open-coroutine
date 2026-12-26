use crate::common::constants::CoroutineState;
use crate::common::ordered_work_steal::Ordered;
use crate::coroutine::local::CoroutineLocal;
use crate::{impl_current_for, impl_display_by_debug, impl_for_named};
use std::cell::Cell;
use std::collections::VecDeque;
use std::ffi::c_longlong;
use std::fmt::{Debug, Formatter};
use std::ops::Deref;
use std::time::Duration;

/// Coroutine suspender abstraction and impl.
pub mod suspender;

/// Coroutine local abstraction.
pub mod local;

// Id of the coroutine running on this thread; 0 = none.
//
// The `COROUTINE` thread-local stores a type-erased coroutine pointer, but
// `CoroutineState<Yield, Return>`'s size depends on `Return`, so casting that
// pointer back to a concrete `Coroutine<...>` reads a mismatched layout
// whenever the running coroutine has another type. The id is a plain `u64`,
// so it stays meaningful for every coroutine type.
thread_local! {
    // `Cell<u64>` has no drop glue, so first access on a thread never
    // registers a TLS destructor — the id is probed from the preempt signal
    // handler.
    static CURRENT_CO_ID: Cell<u64> = const { Cell::new(0) };
}

/// The id of the coroutine running on this thread; 0 = none.
#[cfg(feature = "preemptive")]
pub(crate) fn current_co_id() -> u64 {
    CURRENT_CO_ID.get()
}

/// Publish the id of the coroutine about to run; returns the previous one.
fn enter_co_id(id: u64) -> u64 {
    CURRENT_CO_ID.replace(id)
}

/// Restore the id published before the current resume span.
fn exit_co_id(previous: u64) {
    CURRENT_CO_ID.set(previous);
}

/// Suspend the running preemptible coroutine.
///
/// Soundness: the caller must have checked that the running coroutine takes
/// part in preemption (its `(Param, Yield)` are both `()`), which means its
/// suspender was published as `Yielder<(), ()>` — the only instantiation
/// `Suspender::<(), ()>::current()` can read back.
#[cfg(feature = "preemptive")]
pub(crate) fn suspend_current_for_preempt() {
    if let Some(suspender) = suspender::Suspender::<(), ()>::current() {
        suspender.suspend();
    }
}

#[cfg(feature = "korosensei")]
pub use korosensei::Coroutine;
#[cfg(feature = "korosensei")]
mod korosensei;

/// Create a new coroutine.
#[macro_export]
macro_rules! co {
    ($name:expr, $f:expr, $size:expr, $priority:expr $(,)?) => {
        $crate::coroutine::Coroutine::new($name, $f, $size, $priority)
    };
    ($f:expr, $size:literal, $priority:literal $(,)?) => {
        $crate::coroutine::Coroutine::new(None, $f, $size, Some($priority))
    };
    ($name:expr, $f:expr, $size:expr $(,)?) => {
        $crate::coroutine::Coroutine::new($name, $f, $size, None)
    };
    ($f:expr, $size:literal $(,)?) => {
        $crate::coroutine::Coroutine::new(None, $f, $size, None)
    };
    ($name:expr, $f:expr $(,)?) => {
        $crate::coroutine::Coroutine::new($name, $f, None, None)
    };
    ($f:expr $(,)?) => {
        $crate::coroutine::Coroutine::new(None, $f, None, None)
    };
}

/// The coroutine stack information.
#[repr(C)]
#[derive(Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct StackInfo {
    /// The base address of the stack. This is the highest address
    /// since stacks grow downwards on most modern architectures.
    pub stack_top: usize,
    /// The maximum limit address of the stack. This is the lowest address
    /// since stacks grow downwards on most modern architectures.
    pub stack_bottom: usize,
}

/// Coroutine state abstraction and impl.
mod state;

impl<Param, Yield, Return> Coroutine<'_, Param, Yield, Return> {
    /// Get the name of this coroutine.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Get the id of this coroutine.
    #[allow(clippy::cast_possible_truncation)]
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Returns the current state of this `StateCoroutine`.
    pub fn state(&self) -> CoroutineState<Yield, Return>
    where
        Yield: Copy,
        Return: Copy,
    {
        self.state.get()
    }

    /// Queries the amount of remaining stack as interpreted by this coroutine.
    ///
    /// This function will return the amount of stack space left which will be used
    /// to determine whether a stack switch should be made or not.
    ///
    /// # Safety
    ///
    /// This can only be done safely in coroutine.
    pub unsafe fn remaining_stack(&self) -> usize {
        let current_sp = psm::stack_pointer() as usize;
        self.stack_infos_ref()
            .iter()
            .find(|info| info.stack_bottom <= current_sp && current_sp < info.stack_top)
            .map_or(0, |info| current_sp.saturating_sub(info.stack_bottom))
    }

    /// Queries the current stack info of this coroutine.
    ///
    /// The first used stack index is 0 and increases with usage.
    pub fn stack_infos(&self) -> VecDeque<StackInfo> {
        self.stack_infos_ref().clone()
    }

    /// Checks whether the stack pointer at the point where a trap occurred is
    /// within the coroutine that this `CoroutineTrapHandler` was produced from.
    /// This check includes any guard pages on the stack and will therefore
    /// still return true in the case of a stack overflow.
    ///
    /// The result of this function is only meaningful if the coroutine has not
    /// been dropped yet.
    pub fn stack_ptr_in_bounds(&self, stack_ptr: u64) -> bool {
        for info in self.stack_infos_ref() {
            if info.stack_bottom as u64 <= stack_ptr && stack_ptr < info.stack_top as u64 {
                return true;
            }
        }
        false
    }

    /// Grows the call stack if necessary.
    ///
    /// This function is intended to be called at manually instrumented points in a program where
    /// recursion is known to happen quite a bit. This function will check to see if we're within
    /// `20 * 1024` bytes of the end of the stack, and if so it will allocate a new stack of at least
    /// `128 * 1024` bytes.
    ///
    /// The closure `f` is guaranteed to run on a stack with at least `32 * 1024` bytes, and it will be
    /// run on the current stack if there's space available.
    #[inline(always)]
    #[allow(clippy::inline_always)]
    #[doc = include_str!("../../docs/en/scalable-stack.md")]
    pub fn maybe_grow<R, F: FnOnce() -> R>(callback: F) -> std::io::Result<R> {
        Self::maybe_grow_with(
            crate::common::default_red_zone(),
            crate::common::constants::DEFAULT_STACK_SIZE,
            callback,
        )
    }
}

impl<Yield, Return> Coroutine<'_, (), Yield, Return>
where
    Yield: Debug + Copy + Eq + 'static,
    Return: Debug + Copy + Eq + 'static,
{
    /// A simpler version of [`Coroutine::resume_with`].
    pub fn resume(&mut self) -> std::io::Result<CoroutineState<Yield, Return>> {
        self.resume_with(())
    }
}

impl<Param, Yield, Return> Coroutine<'_, Param, Yield, Return>
where
    Param: 'static,
    Yield: Debug + Copy + Eq + 'static,
    Return: Debug + Copy + Eq + 'static,
{
    /// Resumes the execution of this coroutine.
    ///
    /// The argument will be passed into the coroutine as a resume argument.
    ///
    /// # Errors
    /// if current coroutine state is unexpected.
    pub fn resume_with(&mut self, arg: Param) -> std::io::Result<CoroutineState<Yield, Return>> {
        self.resume_with_preempt_after(arg, crate::common::constants::PREEMPT_THRESHOLD)
    }

    /// Resumes the execution of this coroutine and preempts it when it keeps
    /// running longer than `threshold`.
    ///
    /// With the `preemptive` feature the monitor sends a preempt signal to
    /// the running thread once the coroutine has been `Running` for longer
    /// than `threshold`; the coroutine is then suspended and this call
    /// returns `CoroutineState::Suspend`. Without the feature `threshold` is
    /// ignored.
    ///
    /// # Errors
    /// if current coroutine state is unexpected.
    pub fn resume_with_preempt_after(
        &mut self,
        arg: Param,
        threshold: Duration,
    ) -> std::io::Result<CoroutineState<Yield, Return>> {
        #[cfg(not(feature = "preemptive"))]
        let _ = threshold;
        let current = self.state();
        if let CoroutineState::Complete(r) = current {
            return Ok(CoroutineState::Complete(r));
        }
        if let CoroutineState::Error(e) = current {
            return Ok(CoroutineState::Error(e));
        }
        let _current = Self::enter_current(self);
        // Publish the id of the coroutine about to run: the preempt handler
        // identifies the running coroutine by id, so it never has to cast the
        // type-erased coroutine pointer to a concrete `Coroutine<...>`.
        let previous = enter_co_id(self.id());
        #[cfg(feature = "preemptive")]
        {
            // The slot holds the facts about the coroutine that runs on this
            // thread, so it must exist before the state change publishes them.
            let _ = crate::monitor::claim_slot();
            // Preemption only works for coroutines whose resume argument and
            // yield value are both `()`: their suspender is published as
            // `Yielder<(), ()>`, the only instantiation the preempt handler
            // can read back.
            let type_id = std::any::TypeId::of::<()>();
            let preemptible = std::any::TypeId::of::<Param>() == type_id
                && std::any::TypeId::of::<Yield>() == type_id;
            crate::monitor::publish_span(
                u64::try_from(threshold.as_nanos()).unwrap_or(u64::MAX),
                preemptible,
            );
        }
        // The state change to `Running` publishes the running timestamp the
        // monitor reads, so it must happen before the coroutine starts.
        let running = self.running();
        let result = match running {
            Ok(()) => {
                #[cfg(unix)]
                crate::signal::register_handler(
                    crate::signal::Signal::Cancel,
                    suspender::on_cancel,
                )
                .expect("install SIGVTALRM handler failed !");
                // The monitor thread and the preempt handler are installed once
                // the coroutine is running: installing them calls
                // `sigaction`, a hooked syscall that needs the coroutine to be
                // in `Running` state.
                #[cfg(feature = "preemptive")]
                if let Err(e) = crate::monitor::ensure_started() {
                    exit_co_id(previous);
                    return Err(e);
                }
                self.raw_resume(arg)
            }
            Err(e) => Err(e),
        };
        exit_co_id(previous);
        result
    }
}

impl<Param, Yield, Return> Debug for Coroutine<'_, Param, Yield, Return>
where
    Yield: Debug + Copy,
    Return: Debug + Copy,
{
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Coroutine")
            .field("name", &self.name())
            .field("state", &self.state())
            .field("stack_infos", &self.stack_infos())
            .field("local", &self.local)
            .field("priority", &self.priority)
            .finish()
    }
}

impl<'c, Param, Yield, Return> Deref for Coroutine<'c, Param, Yield, Return> {
    type Target = CoroutineLocal<'c>;

    fn deref(&self) -> &Self::Target {
        &self.local
    }
}

impl<Param, Yield, Return> Ordered for Coroutine<'_, Param, Yield, Return> {
    fn priority(&self) -> Option<c_longlong> {
        self.priority
    }
}

impl_display_by_debug!(
    Coroutine<'c, Param, Yield, Return>
    where
        Yield: Debug + Copy,
        Return: Debug + Copy
);

impl_for_named!(Coroutine<'c, Param, Yield, Return>);

impl_current_for!(COROUTINE, Coroutine<'c, Param, Yield, Return>);
