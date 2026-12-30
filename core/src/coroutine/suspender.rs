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
        self.cancel_with_origin(value, true)
    }

    /// `should_unwind` is `true` when the suspension happened at a call site
    /// whose unwind info is valid; `raw_resume` then calls `force_unwind` to
    /// run destructors before reporting `Canceled`. Handler-origin cancels
    /// pass `false` unless the trampoline rewrote its synthetic link to an
    /// LSDA-covered call site (BUGS.md B30).
    pub(crate) fn cancel_with_origin(&self, value: Yield, should_unwind: bool) -> ! {
        CANCEL.with(|s| unsafe {
            s.as_ptr()
                .as_mut()
                .unwrap_or_else(|| {
                    panic!(
                        "thread:{} init CANCEL current failed",
                        std::thread::current().name().unwrap_or("unknown")
                    )
                })
                .push_front(should_unwind);
        });
        _ = self.suspend_with(value);
        std::panic::resume_unwind(Box::new(CANCELLED_MESSAGE))
    }

    /// Pops the pending cancel marker, if any. The bool tells whether the
    /// suspended coroutine can be unwound safely (see
    /// [`Self::cancel_with_origin`]).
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

// On aarch64/x86_64 Unix the cancel signal does not call `cancel_current`
// directly: the coroutine would suspend inside this `extern "C"` signal frame.
// Instead `on_cancel` redirects the interrupted context to `cancel_trampoline`,
// an ordinary Rust frame whose saved return address is rewritten to an
// LSDA-covered call-site end of the interrupted function. That makes
// `force_unwind` reach the interrupted function's cleanup landing pad and run
// destructors instead of aborting on a call-site gap (BUGS.md B30).
#[cfg(all(unix, any(target_arch = "aarch64", target_arch = "x86_64")))]
thread_local! {
    /// The interrupted context `on_cancel` saved before redirecting the
    /// coroutine into `cancel_trampoline`; restored with `setcontext` when
    /// the cancel turns out not to apply, so execution resumes exactly
    /// where the signal arrived with every register intact.
    static CANCEL_CONTEXT: std::cell::Cell<Option<Box<libc::ucontext_t>>> =
        const { std::cell::Cell::new(None) };
    /// PC of the instruction the cancel signal interrupted.
    static CANCEL_PC: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(all(unix, any(target_arch = "aarch64", target_arch = "x86_64")))]
unsafe extern "C" {
    #[link_name = "_Unwind_GetRegionStart"]
    fn unwind_get_region_start(ctx: *mut std::ffi::c_void) -> usize;
    #[link_name = "_Unwind_GetLanguageSpecificData"]
    fn unwind_get_lsda(ctx: *mut std::ffi::c_void) -> usize;
    /// Exposed by libSystem but not by the `libc` crate for apple targets;
    /// on linux-gnu `libc::setcontext` exists but this local declaration
    /// links to the same symbol.
    fn setcontext(ucp: *const libc::ucontext_t) -> libc::c_int;
}

/// Reader for the Itanium ABI LSDA emitted by Rust, including the ULEB128
/// ttype offset used on Darwin.
#[cfg(all(unix, any(target_arch = "aarch64", target_arch = "x86_64")))]
struct LsdaReader {
    lsda: *const u8,
    pos: usize,
}

#[cfg(all(unix, any(target_arch = "aarch64", target_arch = "x86_64")))]
impl LsdaReader {
    fn byte(&mut self) -> Option<u8> {
        if self.pos >= 64 * 1024 {
            return None;
        }
        let b = unsafe { *self.lsda.add(self.pos) };
        self.pos += 1;
        Some(b)
    }

    fn uleb128(&mut self) -> Option<u64> {
        let mut value = 0;
        let mut shift = 0;
        loop {
            let b = self.byte()?;
            value |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Some(value);
            }
            shift += 7;
            if shift >= 64 {
                return None;
            }
        }
    }

    fn sleb128(&mut self) -> Option<i64> {
        let mut value = 0i64;
        let mut shift = 0;
        loop {
            let b = self.byte()?;
            value |= i64::from(b & 0x7f) << shift;
            shift += 7;
            if b & 0x80 == 0 {
                if b & 0x40 != 0 && shift < 64 {
                    value |= -(1i64 << shift);
                }
                return Some(value);
            }
            if shift >= 64 {
                return None;
            }
        }
    }

    fn int<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut buf = [0u8; N];
        for b in &mut buf {
            *b = self.byte()?;
        }
        Some(buf)
    }

    fn encoded(&mut self, encoding: u8) -> Option<i64> {
        // Call-site tables use encodings relative to the function start
        // (uleb128/udata4/etc.); pcrel tables are not emitted for call sites.
        if encoding & 0x70 != 0 {
            return None;
        }
        match encoding & 0x0f {
            0x00 => i64::try_from(isize::from_le_bytes(self.int::<8>()?)).ok(),
            0x01 => i64::try_from(self.uleb128()?).ok(),
            0x02 => Some(i64::from(u16::from_le_bytes(self.int::<2>()?))),
            0x03 => Some(i64::from(u32::from_le_bytes(self.int::<4>()?))),
            0x04 => Some(i64::from_le_bytes(self.int::<8>()?)),
            0x09 => self.sleb128(),
            0x0a => Some(i64::from(i16::from_le_bytes(self.int::<2>()?))),
            0x0b => Some(i64::from(i32::from_le_bytes(self.int::<4>()?))),
            _ => None,
        }
    }
}

/// Find a return address for `cancel_trampoline` whose call-site PC (addr - 1)
/// selects a cleanup landing pad for the interrupted PC.
#[cfg(all(unix, any(target_arch = "aarch64", target_arch = "x86_64")))]
fn safe_cancel_return_address(interrupted_pc: usize) -> Option<usize> {
    struct Frame {
        interrupted_pc: usize,
        region_start: usize,
        lsda: usize,
    }
    extern "C" fn find_frame(ctx: *mut std::ffi::c_void, arg: *mut std::ffi::c_void) -> i32 {
        unsafe {
            let out = &mut *arg.cast::<Frame>();
            let ip = (*crate::common::constants::unix::_Unwind_GetIP)(ctx);
            if ip == out.interrupted_pc || ip.wrapping_sub(1) == out.interrupted_pc {
                out.region_start = unwind_get_region_start(ctx);
                out.lsda = unwind_get_lsda(ctx);
                return 1;
            }
        }
        0
    }

    let mut frame = Frame {
        interrupted_pc,
        region_start: 0,
        lsda: 0,
    };
    unsafe {
        _ = (*crate::common::constants::unix::_Unwind_Backtrace)(
            find_frame,
            std::ptr::from_mut(&mut frame).cast(),
        );
    }
    if frame.lsda == 0 {
        return None;
    }

    let mut reader = LsdaReader {
        lsda: frame.lsda as *const u8,
        pos: 0,
    };
    let lpstart_enc = reader.byte()?;
    if lpstart_enc != 0xff {
        // Rust emits DW_EH_PE_omit for lpstart (landing pads use region_start).
        return None;
    }
    let ttype_enc = reader.byte()?;
    if ttype_enc != 0xff {
        _ = reader.uleb128()?;
    }
    let callsite_enc = reader.byte()?;
    let callsite_len = usize::try_from(reader.uleb128()?).ok()?;
    let table_end = reader.pos.checked_add(callsite_len)?;
    let pc = interrupted_pc.wrapping_sub(frame.region_start);
    // Prefer the entry covering `pc`; otherwise the closest preceding or
    // following cleanup entry. Return its end so that `end - 1` (the call-site
    // PC used by the unwinder) selects this entry's landing pad.
    let mut best: Option<(u8, usize, usize)> = None; // (priority, distance, end)

    while reader.pos < table_end {
        let start = usize::try_from(reader.encoded(callsite_enc)?).ok()?;
        let len = usize::try_from(reader.encoded(callsite_enc)?).ok()?;
        let landing_pad = usize::try_from(reader.encoded(callsite_enc)?).ok()?;
        _ = reader.uleb128()?; // action
        let end = start.checked_add(len)?;
        // Rust's LSDA action records are cleanups; any entry with a landing
        // pad runs the destructors live at that call site.
        if landing_pad == 0 || end <= start {
            continue;
        }
        let candidate = if pc >= start && pc < end {
            (0, 0, end)
        } else if end <= pc {
            (1, pc - end, end)
        } else {
            (2, start - pc, end)
        };
        if best.is_none_or(|b| (candidate.0, candidate.1) < (b.0, b.1)) {
            best = Some(candidate);
        }
    }
    best.map(|(_, _, end)| frame.region_start.wrapping_add(end))
}

/// Prologue of `cancel_trampoline` on aarch64: saves the interrupted `x30` at
/// `[x29 + 8]` and passes its address to `cancel_trampoline_impl` with a call,
/// so that frame stays on the coroutine stack for unwinding.
#[cfg(all(unix, target_arch = "aarch64"))]
#[unsafe(naked)]
extern "C" fn cancel_trampoline() -> ! {
    core::arch::naked_asm!(
        ".cfi_startproc",
        "stp x29, x30, [sp, #-16]!",
        "mov x29, sp",
        ".cfi_def_cfa x29, 16",
        ".cfi_offset x30, -8",
        ".cfi_offset x29, -16",
        "add x0, sp, #8",
        "bl {impl}",
        // `cancel_trampoline_impl` never returns; if it ever does, trap.
        "1: b 1b",
        ".cfi_endproc",
        impl = sym cancel_trampoline_impl,
    )
}

/// Prologue of `cancel_trampoline` on `x86_64`: `on_cancel` pushed the
/// interrupted `RIP` at `[rsp]`, so `[rbp + 8]` is the saved return address.
#[cfg(all(unix, target_arch = "x86_64"))]
#[unsafe(naked)]
extern "C" fn cancel_trampoline() -> ! {
    core::arch::naked_asm!(
        ".cfi_startproc",
        "push rbp",
        "mov rbp, rsp",
        ".cfi_def_cfa rbp, 16",
        ".cfi_offset rbp, -16",
        "lea rdi, [rsp + 8]",
        "call {impl}",
        // `cancel_trampoline_impl` never returns; if it ever does, trap.
        "1: jmp 1b",
        ".cfi_endproc",
        impl = sym cancel_trampoline_impl,
    );
}

#[cfg(all(unix, any(target_arch = "aarch64", target_arch = "x86_64")))]
#[inline(never)]
fn cancel_trampoline_impl(saved_lr: *mut u64) -> ! {
    let interrupted_pc = usize::try_from(CANCEL_PC.with(std::cell::Cell::get)).unwrap_or(0);
    if let Some(safe_lr) = safe_cancel_return_address(interrupted_pc) {
        unsafe { saved_lr.write(safe_lr as u64) };
        crate::coroutine::erased::mark_handler_cancel_unwindable();
    }
    crate::coroutine::cancel_current();
    CANCEL_CONTEXT.with(|c| unsafe {
        let saved = c.take().expect("cancel context missing");
        // `setcontext` only returns on failure; there is no safe way back to
        // the interrupted context then.
        _ = setcontext(&raw const *saved);
        std::process::abort();
    })
}

#[cfg(all(unix, target_os = "linux", target_arch = "aarch64"))]
fn pc_as_u64(pc: impl Into<u64>) -> u64 {
    pc.into()
}

#[cfg(all(unix, any(target_arch = "aarch64", target_arch = "x86_64")))]
#[allow(clippy::unnecessary_cast, clippy::trivial_numeric_casts)]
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
            if #[cfg(all(target_vendor = "apple", target_arch = "aarch64"))] {
                let ss = &mut (*context.uc_mcontext).__ss;
                let interrupted_pc = ss.__pc;
                CANCEL_PC.set(interrupted_pc);
                ss.__pc = cancel_trampoline as *const () as usize as u64;
                // `blr` does not push a return address; x30 carries it.
                ss.__lr = interrupted_pc;
            } else if #[cfg(all(unix, target_arch = "aarch64"))] {
                let interrupted_pc = pc_as_u64(context.uc_mcontext.pc);
                CANCEL_PC.set(interrupted_pc);
                context.uc_mcontext.pc = cancel_trampoline as *const () as _;
                context.uc_mcontext.regs[30] = interrupted_pc;
            } else if #[cfg(all(target_vendor = "apple", target_arch = "x86_64"))] {
                let ss = &mut (*context.uc_mcontext).__ss;
                let interrupted_pc = ss.__rip;
                CANCEL_PC.set(interrupted_pc);
                // Keep 16-byte stack alignment at `cancel_trampoline` entry
                // (signal frame RSP % 16 == 8; subtracting 16 preserves it).
                ss.__rsp -= 16;
                *(ss.__rsp as *mut u64) = interrupted_pc;
                ss.__rip = cancel_trampoline as *const () as usize as u64;
            } else {
                let rip = usize::try_from(libc::REG_RIP).expect("overflow");
                let rsp = usize::try_from(libc::REG_RSP).expect("overflow");
                let interrupted_pc = u64::try_from(context.uc_mcontext.gregs[rip])
                    .unwrap_or_default();
                CANCEL_PC.set(interrupted_pc);
                #[allow(clippy::cast_possible_wrap)]
                let new_rsp = context.uc_mcontext.gregs[rsp] - 16;
                context.uc_mcontext.gregs[rsp] = new_rsp;
                *(new_rsp as *mut u64) = interrupted_pc;
                context.uc_mcontext.gregs[rip] = cancel_trampoline as *const () as _;
            }
        }
    }
}

#[cfg(all(unix, not(any(target_arch = "aarch64", target_arch = "x86_64"))))]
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
