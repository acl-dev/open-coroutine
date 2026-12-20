use crate::common::constants::CoroutineState;
use crate::scheduler::{SchedulableCoroutine, SchedulableSuspender};
use std::cell::Cell;

// Thread-local flag for two-level preemption on Windows.
// Level 1: SuspendThread fires, on_preempt sets this flag and returns
//          without switching coroutines — the thread continues executing
//          and exits any critical section (heap allocation, IO, etc.).
//          If it reaches a hooked syscall, the Nio/Iocp layer will call
//          Suspender::suspend_with cooperatively.
// Level 2: If the flag is still set on the next SuspendThread (~1ms later),
//          the coroutine is truly CPU-bound with no syscalls — on_preempt
//          forces an immediate context switch.
thread_local! {
    static PREEMPT_PENDING: Cell<bool> = const { Cell::new(false) };
}

pub(super) extern "C" fn on_preempt(_signum: std::ffi::c_int) {
    PREEMPT_PENDING.with(|flag| {
        if flag.get() {
            // Flag was already set from a previous SuspendThread attempt but the
            // coroutine never yielded (no hooked syscalls) — it is truly CPU-bound.
            // Force immediate suspension.
            flag.set(false);
            //只抢占处于Running状态的协程。
            //PreemptOnce的设计理念是不对Syscall状态的协程发送信号。
            //但PreemptOnce在resume_with返回时才移除节点，而协程可能在raw_resume内先进入Syscall状态，
            //SuspendThread可能在这个窗口到达。
            //如果此时抢占，协程会被放入syscall_map但无人唤醒（因为没有io_uring/epoll注册），
            //导致死锁。
            // Skip preemption for coroutines in Syscall state.
            // PreemptOnce's design is to NOT send signals to Syscall-state
            // coroutines. However, the node is removed only when `resume_with`
            // returns, while the coroutine may enter Syscall state inside
            // `raw_resume`, so SuspendThread can arrive in that window. If
            // preempted here, the coroutine lands in the syscall map with no
            // io_uring/epoll/timer registration to wake it, causing a deadlock.
            if let Some(co) = SchedulableCoroutine::current()
                && !matches!(co.state(), CoroutineState::Running)
            {
                return;
            }
            if let Some(suspender) = SchedulableSuspender::current() {
                suspender.suspend();
            }
        } else {
            // First attempt: set the flag and return without suspending.
            // preempt_asm will restore all registers and return to the original
            // code. This gives the thread time to exit any critical section.
            // If the coroutine reaches a hooked syscall, the Nio/Iocp layer
            // will yield cooperatively via Suspender::suspend_with.
            flag.set(true);
        }
    });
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
                match coroutine.resume()? {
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
        // Two-level preemption: the first call sets a cooperative flag (the
        // coroutine continues running), the second call forces suspension.
        assert!(
            crate::signal::send_to_thread(thread_id, crate::signal::Signal::Preempt),
            "preempt signal should succeed (set cooperative flag)"
        );
        // Allow the first preempt_asm to complete before the second call
        std::thread::sleep(Duration::from_millis(1));
        assert!(
            crate::signal::send_to_thread(thread_id, crate::signal::Signal::Preempt),
            "preempt signal should succeed (force suspend)"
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
