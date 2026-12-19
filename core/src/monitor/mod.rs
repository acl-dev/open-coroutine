use crate::common::beans::BeanFactory;
use crate::common::constants::{CoroutineState, MONITOR_BEAN};
use crate::common::{CondvarBlocker, get_timeout_time, now};
use crate::coroutine::listener::Listener;
use crate::coroutine::local::CoroutineLocal;
use crate::scheduler::SchedulableCoroutine;
use crate::{catch, error, impl_current_for, impl_display_by_debug, info};
use std::cell::{Cell, UnsafeCell};
use std::fmt::Debug;
use std::io::{Error, ErrorKind};
use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::atomic::{AtomicPtr, AtomicU64, AtomicUsize, Ordering};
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
    /// Preemption deadline in `now()` units; 0 = no pending node.
    timestamp: AtomicU64,
}

impl NotifySlot {
    const fn new() -> Self {
        Self {
            thread: AtomicUsize::new(0),
            timestamp: AtomicU64::new(0),
        }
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

#[repr(C)]
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
struct NotifyNode {
    slot: usize,
    timestamp: u64,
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
                // install panic hook
                std::panic::set_hook(Box::new(|panic_hook_info| {
                    let syscall_name = crate::common::constants::SyscallName::panicking;
                    if let Some(co) = SchedulableCoroutine::current() {
                        let new_state = crate::common::constants::SyscallState::Executing;
                        if co.syscall((), syscall_name, new_state).is_err() {
                            error!(
                                "{} change to syscall {} {} failed !",
                                co.name(),
                                syscall_name,
                                new_state
                            );
                        }
                    }
                    eprintln!(
                        "panic hooked in open-coroutine, thread '{}' {}",
                        std::thread::current().name().unwrap_or("unknown"),
                        panic_hook_info
                    );
                    eprintln!(
                        "stack backtrace:\n{}",
                        std::backtrace::Backtrace::force_capture()
                    );
                    if let Some(co) = SchedulableCoroutine::current()
                        && co.running().is_err()
                    {
                        error!("{} change to running state failed !", co.name());
                    }
                }));
                platform::install()?;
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
                    let timestamp = slot.timestamp.load(Ordering::Acquire);
                    if timestamp == 0 || now < timestamp {
                        continue;
                    }
                    let thread = slot.thread.load(Ordering::Acquire);
                    if thread == 0 {
                        continue;
                    }
                    //实际上只对陷入重度计算的协程发送信号抢占
                    //对于陷入执行系统调用的协程不发送信号(如果发送信号，会打断系统调用，进而降低总体性能)
                    // MonitorListener::on_state_changed removes the node
                    // when the coroutine transitions to Suspend.
                    if !platform::preempt(thread) {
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
            chunk
                .slots
                .iter()
                .any(|slot| slot.timestamp.load(Ordering::Acquire) != 0)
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

    fn submit(timestamp: u64) -> std::io::Result<NotifyNode> {
        let instance = Self::get_instance();
        instance.start()?;
        let index = Self::claim_slot(instance)?;
        instance
            .slot_at(index)
            .ok_or_else(|| Error::new(ErrorKind::WouldBlock, "monitor notify slot lost"))?
            .timestamp
            .store(timestamp, Ordering::Release);
        instance.blocker.notify();
        Ok(NotifyNode {
            slot: index,
            timestamp,
        })
    }

    /// Returns this thread's notify slot index, claiming a free slot on first
    /// use. A thread runs at most one coroutine at a time, so one slot per
    /// thread is sufficient; the TLS index is cached for subsequent submits.
    fn claim_slot(instance: &Self) -> std::io::Result<usize> {
        thread_local! {
            static NOTIFY_SLOT: Cell<usize> = const { Cell::new(usize::MAX) };
        }
        let cached = NOTIFY_SLOT.with(Cell::get);
        if cached != usize::MAX {
            return Ok(cached);
        }
        let thread = platform::current_thread_id();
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

    /// CAS timestamp -> 0: a stale node (same slot, superseded timestamp)
    /// fails the compare and cannot clear a newer node.
    fn remove(node: &NotifyNode) -> bool {
        Self::get_instance().slot_at(node.slot).is_some_and(|slot| {
            slot.timestamp
                .compare_exchange(node.timestamp, 0, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        })
    }
}

impl_current_for!(MONITOR, Monitor);

#[repr(C)]
#[derive(Debug)]
pub(crate) struct MonitorListener;

const NOTIFY_NODE: &str = "MONITOR_NODE";
const LISTENER_BUSY: &str = "MONITOR_LISTENER_BUSY";

struct ResetOnDrop<'a>(&'a Cell<bool>);

impl Drop for ResetOnDrop<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

impl<Yield, Return> Listener<Yield, Return> for MonitorListener {
    fn on_state_changed(
        &self,
        local: &CoroutineLocal,
        _: CoroutineState<Yield, Return>,
        new_state: CoroutineState<Yield, Return>,
    ) {
        if Monitor::current().is_some() {
            return;
        }
        // `Monitor::submit` locks `blocker`; that lock is a hooked syscall
        // when the caller is a coroutine, so the facade transitions this
        // coroutine to `Syscall` and back to `Running`, re-entering this
        // listener. Ignore those nested transitions: the outer callback is
        // still running and will publish or remove the node itself.
        if local.get::<Cell<bool>>(LISTENER_BUSY).is_none() {
            _ = local.put(LISTENER_BUSY, Cell::new(false));
        }
        let Some(busy) = local.get::<Cell<bool>>(LISTENER_BUSY) else {
            return;
        };
        if busy.replace(true) {
            return;
        }
        let _guard = ResetOnDrop(busy);
        match new_state {
            CoroutineState::Ready => {}
            CoroutineState::Running => {
                let timestamp = get_timeout_time(Duration::from_millis(10));
                if let Ok(node) = Monitor::submit(timestamp) {
                    _ = local.put(NOTIFY_NODE, node);
                }
            }
            CoroutineState::Suspend(_, _)
            | CoroutineState::Syscall(_, _, _)
            | CoroutineState::Cancelled
            | CoroutineState::Complete(_)
            | CoroutineState::Error(_) => {
                if let Some(node) = local.get(NOTIFY_NODE) {
                    _ = Monitor::remove(node);
                }
            }
        }
    }
}
