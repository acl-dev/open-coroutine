use crate::signal::{Signal, unblock_signal};

pub(super) extern "C" fn on_preempt(
    _signum: libc::c_int,
    _siginfo: *mut libc::siginfo_t,
    _context: *mut std::ffi::c_void,
) {
    let Some(guard) = crate::monitor::try_enter_preempt() else {
        return;
    };
    // Panic bookkeeping is thread-global, while coroutines share a thread.
    // Suspending a coroutine from inside its panic hook or unwind switches
    // back to the scheduler, which then runs other coroutines while this
    // thread is still marked panicking — a second panic there aborts the
    // process ("panicked while processing panic"). Defer the slice so the
    // monitor backs off instead of signalling every 1 ms and forcing an
    // immediate switch right after `catch_unwind` returns.
    if std::thread::panicking() {
        crate::monitor::defer_preempt();
        return;
    }
    //只抢占处于Running状态的协程。
    // The monitor only signals a coroutine that is `Running` and has been so
    // for longer than the span's threshold; this check closes the remaining
    // race: the monitor may have sent the signal just before the coroutine
    // entered a syscall. The handle is type-agnostic, so it works for every
    // coroutine type.
    if !crate::monitor::should_preempt_now() {
        return;
    }
    //删除对SIGURG信号的屏蔽，使信号处理函数即使在处理中，也可以再次进入信号处理函数
    unblock_signal(Signal::Preempt).expect("Failed to remove SIGURG signal mask!");
    crate::coroutine::erasure::suspend_current_for_preempt(guard);
}
