use crate::common::constants::CoroutineState;
use crate::scheduler::{SchedulableCoroutine, SchedulableSuspender};
use nix::sys::pthread::{Pthread, pthread_kill, pthread_self};
use nix::sys::signal::{SaFlags, SigAction, SigHandler, SigSet, Signal, sigaction};
use std::io;

pub(super) fn current_thread_id() -> usize {
    // pthread_t is integer- or pointer-typed per target (it can literally
    // be usize on some linux archs, making `as usize` a trivial cast);
    // round-trip through *mut () keeps this valid everywhere.
    pthread_self() as *mut () as usize
}

pub(super) fn install() -> io::Result<()> {
    extern "C" fn sigurg_handler(_: libc::c_int) {
        if let Ok(mut set) = SigSet::thread_get_mask() {
            //只抢占处于Running状态的协程。
            //PreemptOnce的设计理念是不对Syscall状态的协程发送信号。
            //但PreemptOnce在resume_with返回时才移除节点，而协程可能在raw_resume内先进入Syscall状态，
            //SIGURG可能在这个窗口到达。
            //如果此时抢占，协程会被放入syscall_map但无人唤醒（因为没有io_uring/epoll注册），
            //导致死锁。
            // Skip preemption for coroutines in Syscall state.
            // PreemptOnce's design is to NOT send signals to Syscall-state
            // coroutines. However, the node is removed only when `resume_with`
            // returns, while the coroutine may enter Syscall state inside
            // `raw_resume`, so SIGURG can arrive in that window. If preempted
            // here, the coroutine lands in the syscall map with no
            // io_uring/epoll/timer registration to wake it, causing a deadlock.
            if let Some(co) = SchedulableCoroutine::current()
                && !matches!(co.state(), CoroutineState::Running)
            {
                return;
            }
            //删除对SIGURG信号的屏蔽，使信号处理函数即使在处理中，也可以再次进入信号处理函数
            set.remove(Signal::SIGURG);
            set.thread_set_mask()
                .expect("Failed to remove SIGURG signal mask!");
            if let Some(suspender) = SchedulableSuspender::current() {
                suspender.suspend();
            }
        }
    }
    // install SIGURG signal handler
    let mut set = SigSet::empty();
    set.add(Signal::SIGURG);
    let sa = SigAction::new(
        SigHandler::Handler(sigurg_handler),
        SaFlags::SA_RESTART,
        set,
    );
    unsafe { _ = sigaction(Signal::SIGURG, &sa)? };
    Ok(())
}

pub(super) fn preempt(thread: usize) -> bool {
    pthread_kill(thread as *mut () as Pthread, Signal::SIGURG).is_ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn test() -> std::io::Result<()> {
        use nix::sys::pthread::pthread_kill;
        use nix::sys::signal::{SaFlags, SigAction, SigHandler, SigSet, Signal, sigaction};
        use std::os::unix::prelude::JoinHandleExt;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::Duration;

        static SIGNALED: AtomicBool = AtomicBool::new(false);
        extern "C" fn handler(_: libc::c_int) {
            SIGNALED.store(true, Ordering::Relaxed);
        }
        let mut set = SigSet::empty();
        set.add(Signal::SIGUSR1);
        let sa = SigAction::new(SigHandler::Handler(handler), SaFlags::SA_RESTART, set);
        unsafe { _ = sigaction(Signal::SIGUSR1, &sa)? };

        SIGNALED.store(false, Ordering::Relaxed);
        let handle = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(2));
        });
        std::thread::sleep(Duration::from_secs(1));
        pthread_kill(handle.as_pthread_t(), Signal::SIGUSR1)?;
        std::thread::sleep(Duration::from_secs(2));
        assert!(SIGNALED.load(Ordering::Relaxed));
        Ok(())
    }
}
