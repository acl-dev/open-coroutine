use crate::common::CondvarBlocker;
use crate::common::beans::BeanFactory;
use crate::common::constants::MONITOR_BEAN;
#[cfg(feature = "preemptive")]
use crate::common::now;
use crate::{catch, error, impl_current_for, impl_display_by_debug, info};
use dashmap::DashMap;
use std::cell::{Cell, UnsafeCell};
use std::fmt::Debug;
use std::io::{Error, ErrorKind};
use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::LazyLock;
#[cfg(feature = "preemptive")]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicPtr, AtomicU64, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

#[cfg(all(feature = "preemptive", unix))]
mod unix;
#[cfg(all(feature = "preemptive", windows))]
mod windows;
#[cfg(all(feature = "preemptive", unix))]
use unix as platform;
#[cfg(all(feature = "preemptive", windows))]
use windows as platform;

/// Maximum number of cancellation signals sent for one coroutine before giving
/// up (~100 ms at the monitor's 1 ms tick).
const MAX_CANCEL_ATTEMPTS: u32 = 100;

#[derive(Debug, Clone, Copy)]
struct CancelRequest {
    thread: usize,
    task_id: Option<u64>,
    attempts: u32,
}

/// Coroutines with an outstanding cancellation request, keyed by `co_id`.
///
/// A single `Signal::Cancel` can be lost (already panicking, signal masked,
/// Windows hijack failure, coroutine not yet Running), so the resident monitor
/// retries until the coroutine leaves `Running` or the attempt budget runs out.
static CANCEL_PENDING: LazyLock<DashMap<u64, CancelRequest>> = LazyLock::new(DashMap::new);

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
    #[cfg(feature = "preemptive")]
    threshold_ns: AtomicU64,
    /// Whether the running coroutine has a preemption value left. Without one
    /// it cannot be preempted, and the monitor must not signal the thread —
    /// otherwise the coroutine would be interrupted for nothing.
    #[cfg(feature = "preemptive")]
    has_value: AtomicBool,
}

impl NotifySlot {
    const fn new() -> Self {
        Self {
            thread: AtomicUsize::new(0),
            running_id: AtomicU64::new(0),
            running_since: AtomicU64::new(0),
            #[cfg(feature = "preemptive")]
            threshold_ns: AtomicU64::new(0),
            #[cfg(feature = "preemptive")]
            has_value: AtomicBool::new(false),
        }
    }

    /// The id of the coroutine that may be preempted at `now`, or 0.
    ///
    /// A coroutine is due when it is `Running`, has a preemption value left,
    /// and its continuous running span exceeded the published threshold —
    /// the same predicate the monitor scans with and the preempt handler
    /// re-verifies, so a stale signal can never preempt a fresh span.
    #[cfg(feature = "preemptive")]
    fn due_running_id(&self, now: u64) -> u64 {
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
    /// The notify slot claimed by this thread; `usize::MAX` = not claimed yet.
    static NOTIFY_SLOT: Cell<usize> = const { Cell::new(usize::MAX) };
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
                #[cfg(feature = "preemptive")]
                crate::signal::register_handler(
                    crate::signal::Signal::Preempt,
                    platform::on_preempt,
                )?;
                crate::signal::register_handler(
                    crate::signal::Signal::Cancel,
                    crate::coroutine::suspender::on_cancel,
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
            #[cfg(feature = "preemptive")]
            {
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
            }
            retry_pending_cancellations();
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
        !CANCEL_PENDING.is_empty()
            || self.notify_chunks().any(|chunk| {
                chunk.slots.iter().any(|slot| {
                    slot.running_id.load(Ordering::Acquire) != 0
                        && slot.running_since.load(Ordering::Acquire) != 0
                })
            })
    }

    fn slot_at(&self, index: usize) -> Option<&NotifySlot> {
        let ptr = self.notify_chunks[index / NOTIFY_CHUNK_SIZE].load(Ordering::Acquire);
        if ptr.is_null() {
            return None;
        }
        // SAFETY: same publication invariant as `notify_chunks`.
        unsafe { &*ptr }.slots.get(index % NOTIFY_CHUNK_SIZE)
    }

    /// The calling thread's notify slot, if it claimed one.
    fn current_slot() -> Option<&'static NotifySlot> {
        let index = NOTIFY_SLOT.with(Cell::get);
        if index == usize::MAX {
            return None;
        }
        Self::get_instance().slot_at(index)
    }

    /// Returns this thread's notify slot index, claiming a free slot on first
    /// use. A thread runs at most one coroutine at a time, so one slot per
    /// thread is sufficient; the TLS index is cached for subsequent submits.
    fn claim_slot(instance: &Self) -> std::io::Result<usize> {
        let cached = NOTIFY_SLOT.with(Cell::get);
        if cached != usize::MAX {
            return Ok(cached);
        }
        let thread = crate::signal::current_thread_id();
        for (c, chunk_ptr) in instance.notify_chunks.iter().enumerate() {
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
            for (i, slot) in chunk.slots.iter().enumerate() {
                if slot
                    .thread
                    .compare_exchange(0, thread, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    let index = c * NOTIFY_CHUNK_SIZE + i;
                    NOTIFY_SLOT.with(|cached| cached.set(index));
                    return Ok(index);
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
#[cfg(feature = "preemptive")]
pub(crate) fn publish_span(threshold_ns: u64, has_value: bool) {
    let Some(slot) = Monitor::current_slot() else {
        return;
    };
    slot.threshold_ns.store(threshold_ns, Ordering::Release);
    slot.has_value.store(has_value, Ordering::Release);
}

/// Publish that the running coroutine has no preemption value left.
#[cfg(feature = "preemptive")]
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
    if crate::coroutine::current_co().id != id {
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
    if crate::coroutine::current_co().id != id {
        return;
    }
    slot.running_id.store(0, Ordering::Release);
    slot.running_since.store(0, Ordering::Release);
}

/// Whether the coroutine running on this thread may be preempted now.
///
/// True when the running coroutine takes part in preemption, it is `Running`,
/// and the monitor already waited for its threshold. The check is
/// type-agnostic: the slot only holds plain counters, never a coroutine
/// pointer.
#[cfg(feature = "preemptive")]
pub(crate) fn should_preempt_now() -> bool {
    let Some(slot) = Monitor::current_slot() else {
        return false;
    };
    let running_id = crate::coroutine::current_co().id;
    running_id != 0 && slot.due_running_id(now()) == running_id
}

/// Register a pending cancellation for `co_id` and deliver the first signal.
///
/// The resident monitor retries on its 1 ms tick until
/// [`confirm_cancel`] clears the entry or the attempt budget runs out.
pub(crate) fn request_cancel(co_id: u64, task_id: Option<u64>, thread: usize) {
    _ = CANCEL_PENDING.insert(
        co_id,
        CancelRequest {
            thread,
            task_id,
            attempts: 1,
        },
    );
    if !crate::signal::send_to_thread(thread, crate::signal::Signal::Cancel) {
        error!(
            "Attempt to send cancel signal for coroutine:{} to thread:{} failed !",
            co_id, thread
        );
    }
}

/// Clear a pending cancellation once the coroutine reported `Canceled`.
pub(crate) fn confirm_cancel(co_id: u64) {
    if let Some((_, req)) = CANCEL_PENDING.remove(&co_id)
        && let Some(task_id) = req.task_id
    {
        crate::co_pool::CoroutinePool::clean_running_task(task_id, co_id);
    }
}

/// Returns `false` when the pending entry should be dropped.
fn retry_cancel_entry(co_id: u64, req: &mut CancelRequest) -> bool {
    if crate::scheduler::Scheduler::get_scheduling_thread(co_id) != Some(req.thread) {
        // The coroutine left `Running` (cancelled or finished).
        if let Some(task_id) = req.task_id {
            crate::co_pool::CoroutinePool::clean_running_task(task_id, co_id);
        }
        return false;
    }
    if req.attempts >= MAX_CANCEL_ATTEMPTS {
        error!(
            "Failed to cancel coroutine:{} on thread:{} after {} attempts !",
            co_id, req.thread, req.attempts
        );
        return false;
    }
    req.attempts += 1;
    if !crate::signal::send_to_thread(req.thread, crate::signal::Signal::Cancel) {
        error!(
            "Attempt to retry cancel signal for coroutine:{} failed !",
            co_id
        );
    }
    true
}

fn retry_pending_cancellations() {
    CANCEL_PENDING.retain(|&co_id, req| retry_cancel_entry(co_id, req));
}

#[cfg(test)]
mod tests {
    use super::{CancelRequest, MAX_CANCEL_ATTEMPTS, retry_cancel_entry};

    #[test]
    fn cancellation_retry_budget() {
        // No cancel handler is installed in this unit test, so every delivery
        // attempt fails; the retry must still respect its attempt budget.
        let co_id = u64::MAX;
        let thread = usize::MAX;
        crate::scheduler::Scheduler::test_insert_running_coroutine(co_id, thread);
        let mut req = CancelRequest {
            thread,
            task_id: None,
            attempts: 1,
        };
        for _ in 1..MAX_CANCEL_ATTEMPTS {
            assert!(retry_cancel_entry(co_id, &mut req));
        }
        assert!(!retry_cancel_entry(co_id, &mut req));
        crate::scheduler::Scheduler::test_remove_running_coroutine(co_id);
    }
}
