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

    /// Jump back to the scheduler with `value` to cancel the coroutine.
    ///
    /// `Suspender` implements the low-level jump; the `coroutine` layer turns
    /// the `CANCEL` flag into `CoroutineState::Canceled`. External cancellation
    /// driven by `monitor` unwinds the coroutine stack instead
    /// (`coroutine::cancel_current`).
    pub fn cancel_with(&self, value: Yield) -> ! {
        CANCEL.with(|s| unsafe {
            s.as_ptr()
                .as_mut()
                .unwrap_or_else(|| {
                    panic!(
                        "thread:{} init CANCEL current failed",
                        std::thread::current().name().unwrap_or("unknown")
                    )
                })
                .push_front(true);
        });
        _ = self.suspend_with(value);
        unreachable!("cancelled coroutine must not be resumed")
    }

    pub(crate) fn is_cancel() -> bool {
        CANCEL
            .with(|s| unsafe {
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
            .unwrap_or(false)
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

#[cfg(unix)]
pub(crate) extern "C" fn on_cancel(
    _signum: libc::c_int,
    _siginfo: *mut libc::siginfo_t,
    context: *mut std::ffi::c_void,
) {
    // Panic bookkeeping is thread-global, while coroutines share a thread.
    // Unwinding a coroutine from inside its panic hook or unwind switches
    // back to the scheduler, which then runs other coroutines while this
    // thread is still marked panicking — a second panic there aborts the
    // process ("panicked while processing panic").
    if std::thread::panicking() {
        return;
    }
    // Resume the coroutine at `cancel_unwind_impl` instead of unwinding out of
    // the signal frame: sigreturn restores the interrupted register state, so
    // the panic unwinds through ordinary Rust frames with valid unwind info.
    // SIGVTALRM stays masked for this handler; the monitor retries on its next
    // tick if cancellation did not take effect.
    crate::coroutine::redirect_to_cancel_trampoline(context);
}

#[cfg(windows)]
pub(crate) extern "C" fn on_cancel(_signum: std::ffi::c_int) {
    // Same thread-global panic bookkeeping constraint as on unix.
    if std::thread::panicking() {
        return;
    }
    // `hijack` arranged for `preempt_asm` to return into
    // `cancel_unwind_trampoline`; the unwind happens there, outside the
    // assembly frame (which has no unwind info).
}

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
