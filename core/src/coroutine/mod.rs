use crate::common::constants::CoroutineState;
use crate::common::ordered_work_steal::Ordered;
use crate::coroutine::listener::Listener;
use crate::coroutine::local::CoroutineLocal;
use crate::{impl_current_for, impl_display_by_debug, impl_for_named};
use std::collections::VecDeque;
use std::ffi::c_longlong;
use std::fmt::{Debug, Formatter};
use std::ops::Deref;
use std::time::Duration;

/// Coroutine suspender abstraction and impl.
pub mod suspender;

/// Coroutine local abstraction.
pub mod local;

/// Coroutine listener abstraction and impl.
pub mod listener;

/// Type-erased handle and suspend/cancel entry points of the running
/// coroutine — the functions the preempt/cancel handlers invoke.
mod erased;
#[cfg(feature = "preemptive")]
pub(crate) use erased::suspend_current_for_preempt;
// `current_co` is read by the monitor (preemptive) and the aarch64/x86_64
// unix cancel trampoline; on other targets nothing references it.
pub(crate) use erased::cancel_current;
use erased::cancel_erased;
#[cfg(any(
    all(unix, any(target_arch = "aarch64", target_arch = "x86_64")),
    feature = "preemptive"
))]
pub(crate) use erased::current_co;
use erased::{RunningCo, enter_co, exit_co, suspend_erased};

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

impl<'c, Param, Yield, Return> Coroutine<'c, Param, Yield, Return> {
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

    /// Add a listener to this coroutine.
    pub fn add_listener(&mut self, listener: impl Listener<Yield, Return> + 'c) {
        self.add_raw_listener(Box::leak(Box::new(listener)));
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
    Yield: Debug + Copy + Eq,
    Return: Debug + Copy + Eq,
{
    /// A simpler version of [`Coroutine::resume_with`].
    pub fn resume(&mut self) -> std::io::Result<CoroutineState<Yield, Return>> {
        self.resume_with(())
    }
}

impl<Param, Yield, Return> Coroutine<'_, Param, Yield, Return> {
    /// Set the value the coroutine yields when it is cancelled.
    ///
    /// A cancellation needs a value of the coroutine's `Yield` type to
    /// suspend it; the resumer never sees the value — `raw_resume` reports
    /// `CoroutineState::Canceled` instead. Set it before the coroutine runs:
    /// an external cancellation (SIGVTALRM on Unix, thread hijack on Windows)
    /// suspends the coroutine from the handler, which can only read the value
    /// already stored here.
    pub fn set_cancel_yield(&mut self, value: Yield) {
        self.cancel_yield.set(Some(value));
    }
}

impl<Param, Yield, Return> Coroutine<'_, Param, Yield, Return>
where
    Yield: Debug + Copy + Eq,
    Return: Debug + Copy + Eq,
{
    /// Resumes the execution of this coroutine.
    ///
    /// The argument will be passed into the coroutine as a resume argument.
    ///
    /// # Errors
    /// if current coroutine state is unexpected.
    pub fn resume_with(&mut self, arg: Param) -> std::io::Result<CoroutineState<Yield, Return>> {
        // Keep the preemption value the coroutine already has: it stays
        // preemptible until that value is consumed.
        self.resume_inner(arg, crate::common::constants::PREEMPT_THRESHOLD, None)
    }

    /// Resumes the execution of this coroutine and preempts it when it keeps
    /// running longer than `threshold`.
    ///
    /// With the `preemptive` feature the monitor sends a preempt signal to
    /// the running thread once the coroutine has been `Running` for longer
    /// than `threshold`; the coroutine is then suspended, this call returns
    /// `CoroutineState::Suspend` and the resumer receives `preempt_yield` as
    /// the yielded value. Without the feature `threshold` is ignored.
    ///
    /// `preempt_yield` is the value the coroutine yields when it is
    /// preempted — a preemption needs a value of the coroutine's `Yield`
    /// type, and the resumer sees it. A coroutine resumed through
    /// [`Coroutine::resume_with`] keeps the value it had, so it is only
    /// preemptible while that value is not consumed.
    ///
    /// # Errors
    /// if current coroutine state is unexpected.
    pub fn resume_with_preempt_after(
        &mut self,
        arg: Param,
        threshold: Duration,
        preempt_yield: Yield,
    ) -> std::io::Result<CoroutineState<Yield, Return>> {
        self.resume_inner(arg, threshold, Some(preempt_yield))
    }

    /// The shared resume path.
    ///
    /// `preempt_yield` replaces the coroutine's preemption value when it is
    /// given; `None` keeps the value the coroutine already has.
    fn resume_inner(
        &mut self,
        arg: Param,
        threshold: Duration,
        preempt_yield: Option<Yield>,
    ) -> std::io::Result<CoroutineState<Yield, Return>> {
        #[cfg(not(feature = "preemptive"))]
        let _ = threshold;
        if let Some(value) = preempt_yield {
            self.preempt_yield.set(Some(value));
        }
        let current = self.state();
        if let CoroutineState::Complete(r) = current {
            return Ok(CoroutineState::Complete(r));
        }
        if let CoroutineState::Error(e) = current {
            return Ok(CoroutineState::Error(e));
        }
        let _current = Self::enter_current(self);
        // Publish the handle of the coroutine about to run: the preempt and
        // cancel handlers use its type-erased suspend/cancel functions, so
        // they never have to cast the coroutine pointer to a concrete
        // `Coroutine<...>` themselves.
        let previous = enter_co(RunningCo {
            id: self.id(),
            co: std::ptr::from_ref(self).cast(),
            suspend: suspend_erased::<Param, Yield, Return>,
            cancel: cancel_erased::<Param, Yield, Return>,
        });
        #[cfg(feature = "preemptive")]
        {
            // The slot holds the facts about the coroutine that runs on this
            // thread, so it must exist before the state change publishes them.
            let _ = crate::monitor::claim_slot();
            crate::monitor::publish_span(
                u64::try_from(threshold.as_nanos()).unwrap_or(u64::MAX),
                self.preempt_yield.get().is_some(),
            );
        }
        // The state change to `Running` publishes the running timestamp the
        // monitor reads, so it must happen before the coroutine starts.
        let running = self.running();
        let result = match running {
            Ok(()) => {
                crate::signal::register_handler(
                    crate::signal::Signal::Cancel,
                    suspender::on_cancel,
                )
                .expect("install cancel handler failed !");
                // The monitor thread and the preempt handler are installed once
                // the coroutine is running: installing them calls `sigaction`,
                // a hooked syscall that needs the coroutine to be in `Running`
                // state.
                #[cfg(feature = "preemptive")]
                if let Err(e) = crate::monitor::ensure_started() {
                    exit_co(previous);
                    return Err(e);
                }
                self.raw_resume(arg)
            }
            Err(e) => Err(e),
        };
        exit_co(previous);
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
