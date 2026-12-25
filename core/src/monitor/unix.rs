use crate::common::constants::CoroutineState;
use crate::scheduler::{SchedulableCoroutine, SchedulableSuspender};
use crate::signal::{Signal, unblock_signal};

pub(super) extern "C" fn on_preempt(
    _signum: libc::c_int,
    _siginfo: *mut libc::siginfo_t,
    _context: *mut std::ffi::c_void,
) {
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
    // Panic bookkeeping is thread-global, while coroutines share a thread.
    // Suspending a coroutine from inside its panic hook or unwind switches
    // back to the scheduler, which then runs other coroutines while this
    // thread is still marked panicking — a second panic there aborts the
    // process ("panicked while processing panic").
    if std::thread::panicking() {
        return;
    }
    //删除对SIGURG信号的屏蔽，使信号处理函数即使在处理中，也可以再次进入信号处理函数
    unblock_signal(Signal::Preempt).expect("Failed to remove SIGURG signal mask!");
    if let Some(suspender) = SchedulableSuspender::current() {
        suspender.suspend();
    }
}
