use crate::common::constants::CoroutineState;
use crate::common::ordered_work_steal::Ordered;
use crate::coroutine::listener::Listener;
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

/// Coroutine listener abstraction and impl.
pub mod listener;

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
fn enter_co(running: RunningCo) -> RunningCo {
    CURRENT_CO.replace(running)
}

/// Restore the handle published before the current resume span.
fn exit_co(previous: RunningCo) {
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

/// Payload carried by the unwind that cancels a coroutine.
///
/// Owned by the `coroutine` layer: `Suspender::cancel_with` is only the
/// low-level jump, while the coroutine root recognizes this type and reports
/// `CoroutineState::Canceled`.
#[derive(Debug)]
pub(crate) struct CoroutineCancelled;

/// Cancel the running coroutine by unwinding its stack.
///
/// Works with the `monitor` transport alone (no `co_pool` needed); `raw_resume`
/// reports `CoroutineState::Canceled` once the unwind reaches the coroutine
/// root. Task-level cancellation (`task_id` bookkeeping and retry) belongs to
/// `CoroutinePool::try_cancel_task`.
pub fn cancel_current() {
    let running = current_co();
    if running.id == 0 {
        return;
    }
    // SAFETY: see `suspend_current_for_preempt`.
    unsafe { (running.cancel)(running.co) };
}

#[cfg(unix)]
thread_local! {
    // Original PC of the interrupted instruction, saved by `on_cancel` before
    // redirecting to `cancel_unwind_impl`. `Cell<usize>` has no drop glue, so
    // first access never registers a TLS destructor from signal context.
    static CANCEL_RETURN_PC: Cell<usize> = const { Cell::new(0) };
}

/// Redirect the signal-interrupted coroutine to `cancel_unwind_impl`.
///
/// Unwinding directly out of a POSIX signal handler is undefined behaviour.
/// Rewriting `ucontext_t`'s PC makes `sigreturn` resume the coroutine at a
/// Rust `extern "C-unwind"` frame with ordinary unwind info.
#[cfg(unix)]
pub(crate) fn redirect_to_cancel_trampoline(context: *mut std::ffi::c_void) {
    macro_rules! redirect {
        ($pc:expr, $ty:ty) => {{
            CANCEL_RETURN_PC.set(usize::try_from($pc).expect("overflow"));
            $pc = <$ty>::try_from(cancel_unwind_impl as *const () as usize).expect("overflow");
        }};
    }
    unsafe {
        //do not disable clippy::transmute_ptr_to_ref
        #[allow(clippy::transmute_ptr_to_ref)]
        let context: &mut libc::ucontext_t = std::mem::transmute(context);
        cfg_if::cfg_if! {
            if #[cfg(all(any(target_os = "linux", target_os = "android"), target_arch = "x86_64"))] {
                redirect!(context.uc_mcontext.gregs[usize::try_from(libc::REG_RIP).expect("overflow")], libc::c_longlong);
            } else if #[cfg(all(any(target_os = "linux", target_os = "android"), target_arch = "x86"))] {
                redirect!(context.uc_mcontext.gregs[usize::try_from(libc::REG_EIP).expect("overflow")], i32);
            } else if #[cfg(all(target_vendor = "apple", target_arch = "x86_64"))] {
                redirect!((*context.uc_mcontext).__ss.__rip, u64);
            } else if #[cfg(all(any(target_os = "linux", target_os = "android"), target_arch = "aarch64"))] {
                redirect!(context.uc_mcontext.pc, u64);
            } else if #[cfg(all(any(target_os = "linux", target_os = "android"), target_arch = "arm"))] {
                redirect!(context.uc_mcontext.arm_pc, u32);
            } else if #[cfg(all(any(target_os = "linux", target_os = "android"), any(target_arch = "riscv64", target_arch = "riscv32")))] {
                redirect!(context.uc_mcontext.__gregs[libc::REG_PC], std::ffi::c_ulong);
            } else if #[cfg(all(target_vendor = "apple", target_arch = "aarch64"))] {
                redirect!((*context.uc_mcontext).__ss.__pc, u64);
            } else if #[cfg(all(target_os = "linux", target_arch = "loongarch64"))] {
                redirect!(context.uc_mcontext.__pc, u64);
            } else {
                compile_error!("Unsupported platform");
            }
        }
    }
}

/// Unwind entry reached after the cancel signal/hijack frame has been left.
///
/// The compiler emits normal unwind info for this frame, so `resume_unwind`
/// walks from here into the interrupted coroutine's own frames and lands in
/// the `catch_unwind` at the coroutine root. If cancellation was declined,
/// control returns to the original instruction instead.
#[cfg(unix)]
extern "C-unwind" fn cancel_unwind_impl() -> ! {
    cancel_current();
    let pc = CANCEL_RETURN_PC.take();
    if pc != 0 {
        cfg_if::cfg_if! {
            if #[cfg(any(target_arch = "x86_64", target_arch = "x86"))] {
                unsafe { core::arch::asm!("jmp {0}", in(reg) pc, options(noreturn)) };
            } else if #[cfg(target_arch = "aarch64")] {
                unsafe { core::arch::asm!("br {0}", in(reg) pc, options(noreturn)) };
            } else if #[cfg(target_arch = "arm")] {
                unsafe { core::arch::asm!("bx {0}", in(reg) pc, options(noreturn)) };
            } else if #[cfg(any(
                target_arch = "riscv64",
                target_arch = "riscv32",
                target_arch = "loongarch64",
            ))] {
                unsafe { core::arch::asm!("jr {0}", in(reg) pc, options(noreturn)) };
            } else {
                compile_error!("Unsupported platform");
            }
        }
    }
    unreachable!("cancel_current must unwind the coroutine")
}

/// Windows counterpart: `signal::windows::cancel_unwind_trampoline` tail-jumps
/// here with the interrupted stack pointer and instruction pointer.
#[cfg(windows)]
pub(crate) extern "C-unwind" fn cancel_unwind_impl(interrupted_sp: usize, original_pc: usize) -> ! {
    cancel_current();
    #[cfg(target_arch = "x86_64")]
    unsafe {
        core::arch::asm!(
            "mov rsp, {sp}",
            "jmp {pc}",
            sp = in(reg) interrupted_sp,
            pc = in(reg) original_pc,
            options(noreturn),
        );
    }
    #[cfg(target_arch = "x86")]
    unsafe {
        core::arch::asm!(
            "mov esp, {sp}",
            "jmp {pc}",
            sp = in(reg) interrupted_sp,
            pc = in(reg) original_pc,
            options(noreturn),
        );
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
    /// Enable external cancellation of this coroutine.
    ///
    /// Cancellation now unwinds the coroutine stack (`Suspender::cancel_with`)
    /// and reports `CoroutineState::Canceled`; the `value` is kept for API
    /// compatibility and is no longer yielded. Set it before the coroutine
    /// runs: an external cancellation (SIGVTALRM on Unix, thread hijack on
    /// Windows) can only read this flag from the handler/trampoline.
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
        // The slot holds the facts about the coroutine that runs on this
        // thread, so it must exist before the state change publishes them.
        let _ = crate::monitor::claim_slot();
        #[cfg(feature = "preemptive")]
        crate::monitor::publish_span(
            u64::try_from(threshold.as_nanos()).unwrap_or(u64::MAX),
            self.preempt_yield.get().is_some(),
        );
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
                // The monitor thread is installed once the coroutine is
                // running: installing the handlers calls `sigaction`, a hooked
                // syscall that needs the coroutine to be in `Running` state.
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

/// Suspends the coroutine, yielding its preemption value.
///
/// Generated in the coroutine's own monomorphization, so the cast back to
/// `Coroutine<Param, Yield, Return>` — and the read of its suspender — happen
/// where the types are known.
unsafe fn suspend_erased<Param, Yield, Return>(co: *const std::ffi::c_void) {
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
    let Some(suspender) = suspender::Suspender::<Param, Yield>::current() else {
        return;
    };
    let _ = suspender.suspend_with(value);
}

/// Cancels the coroutine by unwinding its stack.
///
/// This is the `coroutine` layer's cancel half (paired with `co_pool`'s task
/// half); `raw_resume` reports `CoroutineState::Canceled`.
unsafe fn cancel_erased<Param, Yield, Return>(co: *const std::ffi::c_void) {
    // SAFETY: see `suspend_erased`.
    let co = unsafe { &*co.cast::<Coroutine<'_, Param, Yield, Return>>() };
    if co.cancel_yield.take().is_none() {
        // External cancellation was not enabled for this coroutine.
        return;
    }
    std::panic::resume_unwind(Box::new(CoroutineCancelled));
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
