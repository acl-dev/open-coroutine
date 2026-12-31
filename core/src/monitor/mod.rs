use crate::common::beans::BeanFactory;
use crate::common::constants::MONITOR_BEAN;
use crate::common::{CondvarBlocker, now};
use crate::{catch, error, impl_current_for, impl_display_by_debug, info};
use std::cell::{Cell, UnsafeCell};
use std::fmt::Debug;
use std::io::{Error, ErrorKind};
use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;
#[cfg(unix)]
use unix as platform;
#[cfg(windows)]
use windows as platform;

/// Notify slots live in lazily-allocated fixed-size chunks so the table
/// grows with the number of threads that actually run coroutines instead of
/// a fixed worst case. A thread claims exactly one slot via TLS; claimed
/// slots are never released (exited threads leak theirs), so the cap only
/// bounds pathological thread churn, not live coroutines.
const NOTIFY_CHUNK_SIZE: usize = 64;
const NOTIFY_MAX_CHUNKS: usize = 64;

#[derive(Debug)]
struct NotifySlot {
    /// Owning thread: `pthread_t` on unix, thread id on windows. 0 = unclaimed.
    thread: AtomicUsize,
    /// Id of the coroutine that currently runs on this thread; 0 = none.
    running_id: AtomicU64,
    /// When the running coroutine entered `Running`; 0 = not running.
    running_since: AtomicU64,
    /// Preemption threshold of the running coroutine, in `now()` units.
    threshold_ns: AtomicU64,
    /// Whether the running coroutine has a preemption value left. Without one
    /// it cannot be preempted, and the monitor must not signal the thread —
    /// otherwise the coroutine would be interrupted for nothing.
    has_value: AtomicBool,
    /// Nesting depth of runtime critical sections (TLS `VecDeque` mutations)
    /// that must not be interrupted into `suspend_with`.
    critical_depth: AtomicU32,
    /// Set while `on_preempt` is executing on this thread to block re-entrant
    /// signals or nested Windows thread hijacks.
    in_preempt: AtomicBool,
}

impl NotifySlot {
    const fn new() -> Self {
        Self {
            thread: AtomicUsize::new(0),
            running_id: AtomicU64::new(0),
            running_since: AtomicU64::new(0),
            threshold_ns: AtomicU64::new(0),
            has_value: AtomicBool::new(false),
            critical_depth: AtomicU32::new(0),
            in_preempt: AtomicBool::new(false),
        }
    }

    /// The id of the coroutine whose running span is due at `now` and not
    /// inside a critical section, or 0.
    ///
    /// Does not check `in_preempt`, so `on_preempt` can call this while
    /// holding its own [`PreemptGuard`].
    fn is_due(&self, now: u64) -> u64 {
        if self.critical_depth.load(Ordering::Acquire) != 0 {
            return 0;
        }
        let running_id = self.running_id.load(Ordering::Acquire);
        if running_id == 0 || !self.has_value.load(Ordering::Acquire) {
            return 0;
        }
        let running_since = self.running_since.load(Ordering::Acquire);
        if running_since == 0
            || now.saturating_sub(running_since) < self.threshold_ns.load(Ordering::Acquire)
        {
            return 0;
        }
        running_id
    }

    /// The id of the coroutine that the monitor may signal at `now`, or 0.
    ///
    /// Skips slots already executing `on_preempt` to avoid nested hijacks or
    /// re-entrant signals.
    fn due_running_id(&self, now: u64) -> u64 {
        if self.in_preempt.load(Ordering::Acquire) {
            return 0;
        }
        self.is_due(now)
    }
}

#[derive(Debug)]
struct NotifyChunk {
    slots: [NotifySlot; NOTIFY_CHUNK_SIZE],
}

impl NotifyChunk {
    fn new() -> Self {
        Self {
            slots: std::array::from_fn(|_| NotifySlot::new()),
        }
    }
}

thread_local! {
    /// Cached pointer to this thread's claimed notify slot (immortal because
    /// chunks are never freed). Caching the pointer directly keeps
    /// `current_slot()` lock-free and async-signal-safe — it never touches
    /// `BeanFactory` from `on_preempt`.
    static NOTIFY_SLOT: Cell<*const NotifySlot> = const { Cell::new(std::ptr::null()) };
}

/// Enums used to describe monitor state
#[repr(C)]
#[derive(Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash)]
enum MonitorState {
    /// The monitor is created.
    Created,
    /// The monitor is running.
    Running,
    /// The monitor is stopping.
    Stopping,
    /// The monitor is stopped.
    Stopped,
}

impl_display_by_debug!(MonitorState);

/// The monitor impls.
#[repr(C)]
#[derive(Debug)]
pub(crate) struct Monitor {
    /// Lazily published slot chunks; chunk `i` covers node slots
    /// `[i * NOTIFY_CHUNK_SIZE, (i + 1) * NOTIFY_CHUNK_SIZE)`. Chunks are
    /// published via CAS and never freed — Monitor is a process-lifetime
    /// singleton, so leaked chunks are reclaimed only at exit.
    notify_chunks: [AtomicPtr<NotifyChunk>; NOTIFY_MAX_CHUNKS],
    state: Cell<MonitorState>,
    thread: UnsafeCell<MaybeUninit<JoinHandle<()>>>,
    blocker: Arc<CondvarBlocker>,
}

impl Default for Monitor {
    fn default() -> Self {
        Monitor {
            notify_chunks: std::array::from_fn(|_| AtomicPtr::new(std::ptr::null_mut())),
            state: Cell::new(MonitorState::Created),
            thread: UnsafeCell::new(MaybeUninit::uninit()),
            blocker: Arc::default(),
        }
    }
}

impl Monitor {
    fn get_instance<'m>() -> &'m Self {
        BeanFactory::get_or_default(MONITOR_BEAN)
    }

    fn start(&self) -> std::io::Result<()> {
        match self.state.get() {
            MonitorState::Created => {
                self.state.set(MonitorState::Running);
                crate::signal::register_handler(
                    crate::signal::Signal::Preempt,
                    platform::on_preempt,
                )?;
                // start the monitor thread
                let monitor = unsafe { &mut *self.thread.get() };
                *monitor = MaybeUninit::new(
                    std::thread::Builder::new()
                        .name("open-coroutine-monitor".to_string())
                        .spawn(|| {
                            info!("monitor started !");
                            if catch!(
                                Self::monitor_thread_main,
                                String::from("Monitor thread run failed without message"),
                                String::from("Monitor thread")
                            )
                            .is_ok()
                            {
                                info!("monitor stopped !");
                            }
                        })?,
                );
                Ok(())
            }
            MonitorState::Running => Ok(()),
            MonitorState::Stopping | MonitorState::Stopped => Err(Error::new(
                ErrorKind::Unsupported,
                "Restart operation is unsupported !",
            )),
        }
    }

    fn monitor_thread_main() {
        let monitor = Self::get_instance();
        let _current = Self::enter_current(monitor);
        while MonitorState::Running == monitor.state.get() || monitor.any_notify_pending() {
            //只遍历，不删除，如果抢占调度失败，会在1ms后不断重试，相当于主动检测
            let now = now();
            for chunk in monitor.notify_chunks() {
                for slot in &chunk.slots {
                    // 只对处于Running且超过阈值的协程发信号：协程一旦进入
                    //Syscall/Suspend/Complete就不再被抢占，避免信号打断系统调用。
                    if slot.due_running_id(now) == 0 {
                        continue;
                    }
                    let thread = slot.thread.load(Ordering::Acquire);
                    if thread == 0 {
                        continue;
                    }
                    //实际上只对陷入重度计算的协程发送信号抢占
                    //对于陷入执行系统调用的协程不发送信号(如果发送信号，会打断系统调用，进而降低总体性能)
                    if !crate::signal::send_to_thread(thread, crate::signal::Signal::Preempt) {
                        error!(
                            "Attempt to preempt scheduling for thread:{} failed !",
                            thread
                        );
                    }
                }
            }
            //monitor线程不执行协程计算任务，每次循环至少wait 1ms
            monitor.blocker.clone().block(Duration::from_millis(1));
        }
        assert_eq!(
            MonitorState::Stopping,
            monitor.state.replace(MonitorState::Stopped)
        );
    }

    #[allow(dead_code)]
    pub(crate) fn stop() {
        Self::get_instance().state.set(MonitorState::Stopping);
    }

    /// Iterates all published notify chunks. Chunks are published via CAS
    /// and never freed, so the pointers stay valid for the monitor's
    /// lifetime; a chunk published concurrently may be missed by one scan
    /// and picked up by the next.
    fn notify_chunks(&self) -> impl Iterator<Item = &NotifyChunk> {
        self.notify_chunks.iter().filter_map(|chunk_ptr| {
            let ptr = chunk_ptr.load(Ordering::Acquire);
            if ptr.is_null() {
                None
            } else {
                // SAFETY: `ptr` was published with AcqRel CAS and chunks are
                // never freed, so the pointee is initialized and immortal.
                Some(unsafe { &*ptr })
            }
        })
    }

    fn any_notify_pending(&self) -> bool {
        self.notify_chunks().any(|chunk| {
            chunk.slots.iter().any(|slot| {
                slot.running_id.load(Ordering::Acquire) != 0
                    && slot.running_since.load(Ordering::Acquire) != 0
            })
        })
    }

    /// The calling thread's notify slot, if it claimed one.
    ///
    /// Lock-free and async-signal-safe: only reads the cached TLS pointer.
    fn current_slot() -> Option<&'static NotifySlot> {
        let ptr = NOTIFY_SLOT.try_with(Cell::get).ok()?;
        if ptr.is_null() {
            None
        } else {
            // SAFETY: chunks are published via CAS and never freed, so a
            // claimed slot pointer remains valid for the process lifetime.
            Some(unsafe { &*ptr })
        }
    }

    /// Claims a free slot for this thread on first use and caches its pointer
    /// in TLS. A thread runs at most one coroutine at a time, so one slot per
    /// thread is sufficient.
    fn claim_slot(instance: &Self) -> std::io::Result<&'static NotifySlot> {
        if let Some(slot) = Self::current_slot() {
            return Ok(slot);
        }
        let thread = crate::signal::current_thread_id();
        for chunk_ptr in &instance.notify_chunks {
            let mut ptr = chunk_ptr.load(Ordering::Acquire);
            if ptr.is_null() {
                let raw = Box::into_raw(Box::new(NotifyChunk::new()));
                match chunk_ptr.compare_exchange(
                    std::ptr::null_mut(),
                    raw,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => ptr = raw,
                    Err(actual) => {
                        // Another thread published this chunk first.
                        drop(unsafe { Box::from_raw(raw) });
                        ptr = actual;
                    }
                }
            }
            // SAFETY: `ptr` is either freshly published by this CAS or was
            // already published; chunks are never freed.
            let chunk = unsafe { &*ptr };
            for slot in &chunk.slots {
                if slot
                    .thread
                    .compare_exchange(0, thread, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    NOTIFY_SLOT.with(|cached| cached.set(std::ptr::from_ref(slot)));
                    return Ok(slot);
                }
            }
        }
        Err(Error::new(
            ErrorKind::WouldBlock,
            "monitor notify slots exhausted",
        ))
    }
}

impl_current_for!(MONITOR, Monitor);

/// Claim the calling thread's notify slot, if it has none yet.
///
/// The slot holds the facts about the coroutine that runs on this thread, so
/// it must exist before the first state change publishes them.
pub(crate) fn claim_slot() -> std::io::Result<()> {
    let instance = Monitor::get_instance();
    let _ = Monitor::claim_slot(instance)?;
    Ok(())
}

/// Start the monitor thread and install the preempt signal handler.
pub(crate) fn ensure_started() -> std::io::Result<()> {
    Monitor::get_instance().start()
}

/// Publish the preemption facts of the coroutine that runs on this thread.
///
/// `threshold_ns` is the time the coroutine may run before the monitor
/// preempts it, `has_value` tells whether the coroutine has a preemption
/// value left — without one it cannot be preempted.
pub(crate) fn publish_span(threshold_ns: u64, has_value: bool) {
    let Some(slot) = Monitor::current_slot() else {
        return;
    };
    slot.threshold_ns.store(threshold_ns, Ordering::Release);
    slot.has_value.store(has_value, Ordering::Release);
}

/// Publish that the running coroutine has no preemption value left.
pub(crate) fn publish_no_value() {
    let Some(slot) = Monitor::current_slot() else {
        return;
    };
    slot.has_value.store(false, Ordering::Release);
}

/// Publish that the coroutine `id` entered `Running` at `since`.
pub(crate) fn publish_running(id: u64, since: u64) {
    let Some(slot) = Monitor::current_slot() else {
        return;
    };
    if crate::coroutine::erasure::current_co().id != id {
        return;
    }
    slot.running_id.store(id, Ordering::Release);
    slot.running_since.store(since, Ordering::Release);
}

/// Publish that the coroutine `id` left `Running`.
pub(crate) fn publish_not_running(id: u64) {
    let Some(slot) = Monitor::current_slot() else {
        return;
    };
    if crate::coroutine::erasure::current_co().id != id {
        return;
    }
    slot.running_id.store(0, Ordering::Release);
    slot.running_since.store(0, Ordering::Release);
}

/// RAII guard marking a runtime critical section on the calling thread.
///
/// While at least one guard is live, the monitor skips signalling this thread
/// and `should_preempt_now()` returns `false`, preventing `on_preempt` from
/// observing or mutating a half-updated TLS `VecDeque`.
pub(crate) struct CriticalGuard(Option<&'static NotifySlot>);

impl Drop for CriticalGuard {
    fn drop(&mut self) {
        if let Some(slot) = self.0 {
            let _ = slot.critical_depth.fetch_sub(1, Ordering::Release);
        }
    }
}

/// Enter a preemption-unsafe runtime critical section on the calling thread.
#[must_use]
pub(crate) fn enter_critical() -> CriticalGuard {
    let slot = Monitor::current_slot();
    if let Some(slot) = slot {
        let _ = slot.critical_depth.fetch_add(1, Ordering::AcqRel);
    }
    CriticalGuard(slot)
}

/// RAII guard held for the active portion of `on_preempt`.
///
/// Blocks re-entrant `SIGURG` delivery (after `unblock_signal`) and nested
/// Windows thread hijacks until `on_preempt` either returns or publishes
/// `has_value = false` and calls [`Self::release`] right before switching out.
pub(crate) struct PreemptGuard(&'static NotifySlot);

impl PreemptGuard {
    /// Release the in-preempt marker before transferring control away via
    /// `suspend_with`. Call only after [`publish_no_value`] has cleared
    /// `has_value` so a subsequent signal cannot preempt the outgoing switch.
    pub(crate) fn release(self) {
        drop(self);
    }
}

impl Drop for PreemptGuard {
    fn drop(&mut self) {
        self.0.in_preempt.store(false, Ordering::Release);
    }
}

/// Attempt to claim the calling thread's `in_preempt` guard.
///
/// Returns `None` if this thread has no notify slot or is already executing
/// `on_preempt`.
pub(crate) fn try_enter_preempt() -> Option<PreemptGuard> {
    let slot = Monitor::current_slot()?;
    slot.in_preempt
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .ok()
        .map(|_| PreemptGuard(slot))
}

/// Defer preemption of the currently running coroutine by one fresh threshold.
///
/// Used when `on_preempt` must skip (e.g. `std::thread::panicking()`): without
/// advancing `running_since`, the monitor would re-interrupt every 1 ms and
/// immediately force-switch on the first instruction after `catch_unwind`.
pub(crate) fn defer_preempt() {
    let Some(slot) = Monitor::current_slot() else {
        return;
    };
    if slot.running_id.load(Ordering::Acquire) != 0 {
        slot.running_since.store(now(), Ordering::Release);
    }
}

/// Whether the coroutine running on this thread may be preempted now.
///
/// True when the running coroutine takes part in preemption, it is `Running`,
/// the thread is not in a critical section, and the monitor already waited for
/// its threshold. Called from `on_preempt` while holding [`PreemptGuard`].
pub(crate) fn should_preempt_now() -> bool {
    let Some(slot) = Monitor::current_slot() else {
        return false;
    };
    let running_id = crate::coroutine::erasure::current_co().id;
    running_id != 0 && slot.is_due(now()) == running_id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn critical_guard_blocks_preempt() -> std::io::Result<()> {
        let slot = Monitor::claim_slot(Monitor::get_instance())?;
        let co_id = 42;
        slot.threshold_ns.store(0, Ordering::Release);
        slot.has_value.store(true, Ordering::Release);
        slot.running_id.store(co_id, Ordering::Release);
        slot.running_since.store(1, Ordering::Release);
        assert_eq!(slot.due_running_id(now()), co_id);
        {
            let _guard = enter_critical();
            assert_eq!(slot.due_running_id(now()), 0);
            assert_eq!(slot.is_due(now()), 0);
            {
                let _nested = enter_critical();
                assert_eq!(slot.is_due(now()), 0);
            }
            assert_eq!(slot.is_due(now()), 0);
        }
        assert_eq!(slot.due_running_id(now()), co_id);
        slot.running_id.store(0, Ordering::Release);
        slot.running_since.store(0, Ordering::Release);
        slot.has_value.store(false, Ordering::Release);
        Ok(())
    }

    #[test]
    fn try_enter_preempt_prevents_reentry() -> std::io::Result<()> {
        let slot = Monitor::claim_slot(Monitor::get_instance())?;
        let co_id = 43;
        slot.threshold_ns.store(0, Ordering::Release);
        slot.has_value.store(true, Ordering::Release);
        slot.running_id.store(co_id, Ordering::Release);
        slot.running_since.store(1, Ordering::Release);
        {
            let guard = try_enter_preempt().expect("first preempt entry should succeed");
            assert_eq!(slot.due_running_id(now()), 0);
            assert_eq!(slot.is_due(now()), co_id);
            assert!(try_enter_preempt().is_none());
            guard.release();
        }
        assert_eq!(slot.due_running_id(now()), co_id);
        assert!(try_enter_preempt().is_some());
        slot.running_id.store(0, Ordering::Release);
        slot.running_since.store(0, Ordering::Release);
        slot.has_value.store(false, Ordering::Release);
        Ok(())
    }

    #[test]
    fn defer_preempt_resets_running_since() -> std::io::Result<()> {
        let slot = Monitor::claim_slot(Monitor::get_instance())?;
        let co_id = 44;
        let threshold_ns = u64::try_from(Duration::from_secs(60).as_nanos()).unwrap();
        slot.threshold_ns.store(threshold_ns, Ordering::Release);
        slot.has_value.store(true, Ordering::Release);
        slot.running_id.store(co_id, Ordering::Release);
        slot.running_since.store(1, Ordering::Release);
        // The monotonic clock starts near zero, so synthesize a time past
        // the threshold instead of assuming the process has been up for 60s.
        assert_eq!(slot.due_running_id(threshold_ns.saturating_add(1)), co_id);
        defer_preempt();
        assert_eq!(slot.due_running_id(now()), 0);
        slot.running_id.store(0, Ordering::Release);
        slot.running_since.store(0, Ordering::Release);
        slot.has_value.store(false, Ordering::Release);
        Ok(())
    }
}
