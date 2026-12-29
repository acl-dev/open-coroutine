use crate::common::get_timeout_time;
use std::time::Duration;

// `Cell<ManuallyDrop<..>>` has no drop glue, so first access on a thread
// never registers a TLS destructor — these are probed from hooked-syscall
// paths (`Suspender::current`, `timestamp`) that must stay safe inside std's
// TLS-destructor registration window. VecDeque buffers leak at thread exit;
// only coroutine-running threads ever allocate them.
thread_local! {
    #[allow(clippy::missing_const_for_thread_local)]
    static TIMESTAMP: std::cell::Cell<std::mem::ManuallyDrop<std::collections::VecDeque<u64>>> =
        const { std::cell::Cell::new(std::mem::ManuallyDrop::new(std::collections::VecDeque::new())) };

    #[allow(clippy::missing_const_for_thread_local)]
    static CANCEL: std::cell::Cell<std::mem::ManuallyDrop<std::collections::VecDeque<bool>>> =
        const { std::cell::Cell::new(std::mem::ManuallyDrop::new(std::collections::VecDeque::new())) };
}

impl<Param, Yield> Suspender<'_, Param, Yield> {
    /// Delay the execution of the coroutine with an arg after `Duration`.
    pub fn delay_with(&self, arg: Yield, delay: Duration) -> Param {
        self.until_with(arg, get_timeout_time(delay))
    }

    /// Delay the execution of the coroutine with an arg until `timestamp`.
    pub fn until_with(&self, arg: Yield, timestamp: u64) -> Param {
        TIMESTAMP.with(|s| unsafe {
            s.as_ptr()
                .as_mut()
                .unwrap_or_else(|| {
                    panic!(
                        "thread:{} init TIMESTAMP current failed",
                        std::thread::current().name().unwrap_or("unknown")
                    )
                })
                .push_front(timestamp);
        });
        self.suspend_with(arg)
    }

    pub(crate) fn timestamp() -> u64 {
        TIMESTAMP
            .with(|s| unsafe {
                s.as_ptr()
                    .as_mut()
                    .unwrap_or_else(|| {
                        panic!(
                            "thread:{} get TIMESTAMP current failed",
                            std::thread::current().name().unwrap_or("unknown")
                        )
                    })
                    .pop_front()
            })
            .unwrap_or(0)
    }

    /// Cancel the execution of the coroutine.
    ///
    /// `value` is yielded while the coroutine is cancelled. The resumer never
    /// sees it — `raw_resume` reports `CoroutineState::Canceled` instead — so
    /// it only has to be a valid value of the coroutine's `Yield` type.
    pub fn cancel_with(&self, value: Yield) -> ! {
        self.cancel_with_origin(value, false)
    }

    /// `cancel_with` for cancels delivered from outside the coroutine body
    /// (the signal handler / thread-hijack trampoline). The marker tells
    /// `raw_resume` not to `force_unwind`: the coroutine suspended through a
    /// synthetic frame link, so unwinding it can hit a call-site gap and
    /// abort — it stays frozen until dropped (BUGS.md B30).
    pub(crate) fn cancel_with_from_handler(&self, value: Yield) -> ! {
        self.cancel_with_origin(value, true)
    }

    fn cancel_with_origin(&self, value: Yield, from_handler: bool) -> ! {
        CANCEL.with(|s| unsafe {
            s.as_ptr()
                .as_mut()
                .unwrap_or_else(|| {
                    panic!(
                        "thread:{} init CANCEL current failed",
                        std::thread::current().name().unwrap_or("unknown")
                    )
                })
                .push_front(from_handler);
        });
        _ = self.suspend_with(value);
        std::panic::resume_unwind(Box::new(CANCELLED_MESSAGE))
    }

    /// Pops the pending cancel marker, if any. The bool is `true` when the
    /// cancel came from outside the coroutine body (see
    /// [`Self::cancel_with_from_handler`]).
    pub(crate) fn take_cancel() -> Option<bool> {
        CANCEL.with(|s| unsafe {
            s.as_ptr()
                .as_mut()
                .unwrap_or_else(|| {
                    panic!(
                        "thread:{} get CANCEL current failed",
                        std::thread::current().name().unwrap_or("unknown")
                    )
                })
                .pop_front()
        })
    }
}

#[allow(clippy::must_use_candidate)]
impl<Param> Suspender<'_, Param, ()> {
    /// see the `suspend_with` documents.
    pub fn suspend(&self) -> Param {
        self.suspend_with(())
    }

    /// see the `delay_with` documents.
    pub fn delay(&self, delay: Duration) -> Param {
        self.delay_with((), delay)
    }

    /// see the `until_with` documents.
    pub fn until(&self, timestamp: u64) -> Param {
        self.until_with((), timestamp)
    }

    /// Cancel the execution of the coroutine.
    ///
    /// see the `cancel_with` documents.
    pub fn cancel(&self) -> ! {
        self.cancel_with(())
    }
}

// On aarch64 the cancel signal does not call `cancel_current` directly:
// the coroutine would suspend inside this `extern "C"` signal frame. Instead
// `on_cancel` rewrites the interrupted context to re-enter the coroutine at
// `cancel_trampoline` — an ordinary Rust frame — so the suspend point stays
// unwindable for a future fix (BUGS.md B30). `__lr`/`x30` carries the
// interrupted PC, which also makes the trampoline's unwind continue into
// the interrupted frames.
#[cfg(all(unix, target_arch = "aarch64"))]
thread_local! {
    /// The interrupted context `on_cancel` saved before redirecting the
    /// coroutine into `cancel_trampoline`; restored with `setcontext` when
    /// the cancel turns out not to apply, so execution resumes exactly
    /// where the signal arrived with every register intact.
    static CANCEL_CONTEXT: std::cell::Cell<Option<Box<libc::ucontext_t>>> =
        const { std::cell::Cell::new(None) };
}

/// Entry the cancel signal redirects the interrupted coroutine to. Runs as
/// an ordinary Rust frame — no signal frame above it — so the coroutine can
/// later be unwound once the synthetic frame link is made LSDA-safe
/// (BUGS.md B30). Only returns when the cancel could not be delivered
/// (e.g. no cancel yield was registered).
#[cfg(all(unix, target_arch = "aarch64"))]
fn cancel_trampoline() {
    crate::coroutine::cancel_current();
    CANCEL_CONTEXT.with(|c| unsafe {
        let saved = c.take().expect("cancel context missing");
        // `setcontext` only returns on failure; there is no safe way back to
        // the interrupted context then.
        _ = setcontext(&raw const *saved);
        std::process::abort();
    });
}

#[cfg(all(unix, target_arch = "aarch64"))]
unsafe extern "C" {
    /// Exposed by libSystem but not by the `libc` crate for apple targets;
    /// on linux-gnu `libc::setcontext` exists but this local declaration
    /// links to the same symbol.
    fn setcontext(ucp: *const libc::ucontext_t) -> libc::c_int;
}

#[cfg(all(unix, target_arch = "aarch64"))]
pub(crate) extern "C" fn on_cancel(
    _signum: libc::c_int,
    _siginfo: *mut libc::siginfo_t,
    context: *mut std::ffi::c_void,
) {
    use crate::signal::{Signal, unblock_signal};
    // Panic bookkeeping is thread-global, while coroutines share a thread.
    // Suspending a coroutine from inside its panic hook or unwind switches
    // back to the scheduler, which then runs other coroutines while this
    // thread is still marked panicking — a second panic there aborts the
    // process ("panicked while processing panic").
    if std::thread::panicking() {
        return;
    }
    // 删除对SIGVTALRM信号的屏蔽，使信号处理函数即使在处理中，也可以再次进入信号处理函数
    // 同一个线程在调度时，co1被cancel了，但排在后面的co2还要继续执行
    unblock_signal(Signal::Cancel).expect("Failed to remove SIGVTALRM signal mask!");
    // Nothing to cancel: return and let sigreturn resume the interrupted
    // code untouched.
    if crate::coroutine::current_co().id == 0 {
        return;
    }
    unsafe {
        let context = &mut *context.cast::<libc::ucontext_t>();
        CANCEL_CONTEXT.with(|c| {
            c.set(Some(Box::new(std::ptr::read(context))));
        });
        cfg_if::cfg_if! {
            if #[cfg(target_vendor = "apple")] {
                let ss = &mut (*context.uc_mcontext).__ss;
                let interrupted_pc = ss.__pc;
                ss.__pc = cancel_trampoline as *const () as usize as u64;
                // `blr` does not push a return address; x30 carries it.
                ss.__lr = interrupted_pc;
            } else {
                let interrupted_pc = context.uc_mcontext.pc;
                context.uc_mcontext.pc = cancel_trampoline as *const () as usize as _;
                context.uc_mcontext.regs[30] = interrupted_pc;
            }
        }
    }
}

#[cfg(all(unix, not(target_arch = "aarch64")))]
pub(crate) extern "C" fn on_cancel(
    _signum: libc::c_int,
    _siginfo: *mut libc::siginfo_t,
    _context: *mut std::ffi::c_void,
) {
    use crate::signal::{Signal, unblock_signal};
    // Panic bookkeeping is thread-global, while coroutines share a thread.
    // Suspending a coroutine from inside its panic hook or unwind switches
    // back to the scheduler, which then runs other coroutines while this
    // thread is still marked panicking — a second panic there aborts the
    // process ("panicked while processing panic").
    if std::thread::panicking() {
        return;
    }
    // 删除对SIGVTALRM信号的屏蔽，使信号处理函数即使在处理中，也可以再次进入信号处理函数
    // 同一个线程在调度时，co1被cancel了，但排在后面的co2还要继续执行
    unblock_signal(Signal::Cancel).expect("Failed to remove SIGVTALRM signal mask!");
    // The running coroutine cancels itself through its type-erased cancel
    // function, which knows its own `Yield` type and yields the cancellation
    // value it was given.
    crate::coroutine::cancel_current();
}

#[cfg(windows)]
pub(crate) extern "C" fn on_cancel(_signum: std::ffi::c_int) {
    // Panic bookkeeping is thread-global, while coroutines share a thread.
    // Suspending a coroutine from inside its panic hook or unwind switches
    // back to the scheduler, which then runs other coroutines while this
    // thread is still marked panicking — a second panic there aborts the
    // process ("panicked while processing panic").
    if std::thread::panicking() {
        return;
    }
    // The running coroutine cancels itself through its type-erased cancel
    // function, which knows its own `Yield` type and yields the cancellation
    // value it was given.
    crate::coroutine::cancel_current();
}

use crate::common::constants::CANCELLED_MESSAGE;
#[cfg(feature = "korosensei")]
pub use korosensei::Suspender;

#[cfg(feature = "korosensei")]
mod korosensei {
    use corosensei::Yielder;
    use std::collections::VecDeque;

    thread_local! {
        #[allow(clippy::missing_const_for_thread_local)]
        static SUSPENDER: std::cell::Cell<std::mem::ManuallyDrop<VecDeque<*const std::ffi::c_void>>> =
            const { std::cell::Cell::new(std::mem::ManuallyDrop::new(VecDeque::new())) };
    }

    /// Ths suspender implemented for coroutine.
    #[repr(C)]
    #[derive(educe::Educe)]
    #[educe(Debug(named_field = false))]
    pub struct Suspender<'s, Param, Yield> {
        inner: &'s Yielder<Param, Yield>,
    }

    impl<'s, Param, Yield> Suspender<'s, Param, Yield> {
        pub(crate) fn new(inner: &'s Yielder<Param, Yield>) -> Self {
            Self { inner }
        }

        /// Init the current.
        ///
        /// Stores the `Yielder` pointer instead of `&self`: the suspender is a
        /// stack local inside the coroutine whose fields are only read from the
        /// preempt/cancel handler, invisible to the compiler, so `&self` could be
        /// stored pointing at an uninitialized slot.
        pub(crate) fn init_current(current: &Self) {
            SUSPENDER.with(|s| unsafe {
                s.as_ptr()
                    .as_mut()
                    .unwrap_or_else(|| {
                        panic!(
                            "thread:{} init SUSPENDER current failed",
                            std::thread::current().name().unwrap_or("unknown")
                        )
                    })
                    .push_front(
                        std::ptr::from_ref::<Yielder<Param, Yield>>(current.inner)
                            .cast::<std::ffi::c_void>(),
                    );
            });
        }

        /// Get the current if has.
        #[must_use]
        #[allow(unreachable_pub)]
        pub fn current<'current>() -> Option<Suspender<'current, Param, Yield>> {
            SUSPENDER
                .try_with(|s| unsafe {
                    s.as_ptr()
                        .as_ref()
                        .unwrap_or_else(|| {
                            panic!(
                                "thread:{} get SUSPENDER current failed",
                                std::thread::current().name().unwrap_or("unknown")
                            )
                        })
                        .front()
                        .map(|ptr| Suspender {
                            inner: &*(*ptr).cast::<Yielder<Param, Yield>>(),
                        })
                })
                .ok()
                .flatten()
        }

        /// Clean the current.
        pub(crate) fn clean_current() {
            _ = SUSPENDER.try_with(|s| unsafe {
                _ = s
                    .as_ptr()
                    .as_mut()
                    .unwrap_or_else(|| {
                        panic!(
                            "thread:{} clean SUSPENDER current failed",
                            std::thread::current().name().unwrap_or("unknown")
                        )
                    })
                    .pop_front();
            });
        }

        /// Suspend the execution of current coroutine with an arg.
        pub fn suspend_with(&self, arg: Yield) -> Param {
            Self::clean_current();
            let param = self.inner.suspend(arg);
            Self::init_current(self);
            param
        }
    }
}
