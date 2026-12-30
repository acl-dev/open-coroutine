pub(super) extern "C" fn on_preempt(_signum: std::ffi::c_int) {
    let Some(guard) = crate::monitor::try_enter_preempt() else {
        return;
    };
    // Panic bookkeeping is thread-global, while coroutines share a thread.
    // Suspending a coroutine from inside its panic hook or unwind switches
    // back to the scheduler, which then runs other coroutines while this
    // thread is still marked panicking — a second panic there aborts the
    // process ("panicked while processing panic"). Defer the slice so the
    // monitor backs off instead of hijacking every 1 ms and forcing an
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
    crate::coroutine::erasure::suspend_current_for_preempt(guard);
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_preempt_thread() -> std::io::Result<()> {
        use crate::co;
        use crate::common::constants::CoroutineState;
        use crate::coroutine::Coroutine;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
        use std::time::Duration;

        let pair = Arc::new((std::sync::Mutex::new(true), std::sync::Condvar::new()));
        let pair2 = pair.clone();
        let tid = Arc::new(AtomicU32::new(0));
        let tid2 = tid.clone();
        let co_running = Arc::new(AtomicBool::new(false));
        let co_running2 = co_running.clone();

        _ = std::thread::Builder::new()
            .name("test_preempt".to_string())
            .spawn(move || {
                tid2.store(
                    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
                    Ordering::Release,
                );
                let mut coroutine: Coroutine<(), (), ()> = co!(move |_, ()| {
                    co_running2.store(true, Ordering::Release);
                    loop {}
                })?;
                match coroutine.resume_with_preempt_after(
                    (),
                    crate::common::constants::PREEMPT_THRESHOLD,
                    (),
                )? {
                    CoroutineState::Suspend((), 0) => {
                        assert_eq!(CoroutineState::Suspend((), 0), coroutine.state());
                    }
                    other => panic!("unexpected coroutine state: {other:?}"),
                }
                let (lock, cvar) = &*pair2;
                let mut pending = lock.lock().unwrap();
                *pending = false;
                cvar.notify_one();
                Ok::<(), std::io::Error>(())
            });

        // Wait for the coroutine to enter its loop
        while !co_running.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        let thread_id = tid.load(Ordering::Acquire);
        assert_ne!(thread_id, 0, "Thread should have reported its ID");

        crate::signal::register_handler(crate::signal::Signal::Preempt, super::on_preempt)?;
        let thread_id = usize::try_from(thread_id).expect("thread id overflow");
        // Directly send the preempt signal to the running coroutine.
        assert!(
            crate::signal::send_to_thread(thread_id, crate::signal::Signal::Preempt),
            "preempt signal should succeed"
        );

        // Wait for thread to complete
        let (lock, cvar) = &*pair;
        let result = cvar
            .wait_timeout_while(
                lock.lock().unwrap(),
                Duration::from_millis(3000),
                |&mut pending| pending,
            )
            .unwrap();
        if result.1.timed_out() {
            Err(std::io::Error::other(
                "preempt_thread did not preempt the coroutine",
            ))
        } else {
            Ok(())
        }
    }
}
