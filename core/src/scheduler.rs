use crate::common::beans::BeanFactory;
use crate::common::constants::{
    CURRENT_SCHEDULER_KEY, CoroutineState, OWNER_CTX_KEY, PREEMPT_THRESHOLD, SyscallState,
};
use crate::common::ordered_work_steal::{OrderedLocalQueue, OrderedWorkStealQueue};
use crate::common::{get_timeout_time, now};
use crate::coroutine::Coroutine;
use crate::coroutine::listener::Listener;
use crate::coroutine::local::{BindCoroutineContext, CoroutineLocal, CoroutineLocalGuard};
use crate::coroutine::suspender::Suspender;
use crate::{co, impl_current_for, impl_display_by_debug, impl_for_named, warn};
use dashmap::{DashMap, DashSet};
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::ffi::c_longlong;
use std::io::Error;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// A type for Scheduler.
pub type SchedulableCoroutineState = CoroutineState<(), Option<usize>>;

/// A type for Scheduler.
pub type SchedulableCoroutine<'s> = Coroutine<'s, (), (), Option<usize>>;

/// A type for Scheduler.
pub type SchedulableSuspender<'s> = Suspender<'s, (), ()>;

#[repr(C)]
#[derive(Debug)]
struct SuspendItem<'s> {
    timestamp: u64,
    coroutine: SchedulableCoroutine<'s>,
}

impl PartialEq<Self> for SuspendItem<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.timestamp.eq(&other.timestamp)
    }
}

impl Eq for SuspendItem<'_> {}

impl PartialOrd<Self> for SuspendItem<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SuspendItem<'_> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        // BinaryHeap defaults to a large top heap, but we need a small top heap
        other.timestamp.cmp(&self.timestamp)
    }
}

#[repr(C)]
#[derive(Debug)]
struct SyscallSuspendItem {
    timestamp: u64,
    co_id: u64,
}

impl PartialEq<Self> for SyscallSuspendItem {
    fn eq(&self, other: &Self) -> bool {
        self.timestamp.eq(&other.timestamp)
    }
}

impl Eq for SyscallSuspendItem {}

impl PartialOrd<Self> for SyscallSuspendItem {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SyscallSuspendItem {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        // BinaryHeap defaults to a large top heap, but we need a small top heap
        other.timestamp.cmp(&self.timestamp)
    }
}

static RUNNING_COROUTINES: LazyLock<DashMap<u64, usize>> = LazyLock::new(DashMap::new);

static CANCEL_COROUTINES: LazyLock<DashSet<u64>> = LazyLock::new(DashSet::new);

/// The scheduler impls.
#[repr(C)]
#[derive(Debug)]
pub struct Scheduler<'s> {
    name: String,
    stack_size: AtomicUsize,
    listeners: VecDeque<&'s dyn Listener<(), Option<usize>>>,
    #[doc = include_str!("../docs/en/ordered-work-steal.md")]
    ready: OrderedLocalQueue<'s, SchedulableCoroutine<'s>>,
    suspend: BinaryHeap<SuspendItem<'s>>,
    syscall: DashMap<u64, SchedulableCoroutine<'s>>,
    syscall_suspend: BinaryHeap<SyscallSuspendItem>,
}

impl Default for Scheduler<'_> {
    fn default() -> Self {
        Self::new(
            format!("open-coroutine-scheduler-{:?}", std::thread::current().id()),
            crate::common::constants::DEFAULT_STACK_SIZE,
        )
    }
}

impl Drop for Scheduler<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        let name = self.name.clone();
        _ = self
            .try_timed_schedule(Duration::from_secs(30))
            .unwrap_or_else(|e| panic!("Failed to stop scheduler {name} due to {e} !"));
        assert!(
            self.ready.is_empty(),
            "There are still coroutines to be carried out in the ready queue:{:#?} !",
            self.ready
        );
        assert!(
            self.suspend.is_empty(),
            "There are still coroutines to be carried out in the suspend queue:{:#?} !",
            self.suspend
        );
        assert!(
            self.syscall.is_empty(),
            "There are still coroutines to be carried out in the syscall queue:{:#?} !",
            self.syscall
        );
    }
}

impl_for_named!(Scheduler<'s>);

impl_current_for!(SCHEDULER, Scheduler<'s>, CURRENT_SCHEDULER_KEY);

impl BindCoroutineContext for Scheduler<'_> {
    fn bind_context(&self, local: &CoroutineLocal<'_>) {
        _ = local.put_ref(CURRENT_SCHEDULER_KEY, self);
    }

    fn unbind_context(&self, local: &CoroutineLocal<'_>) {
        _ = local.remove_ref::<Self>(CURRENT_SCHEDULER_KEY);
    }
}

impl_display_by_debug!(Scheduler<'s>);

#[allow(clippy::type_complexity)]
impl<'s> Scheduler<'s> {
    /// Creates a new scheduler.
    #[must_use]
    pub fn new(name: String, stack_size: usize) -> Self {
        Scheduler {
            name,
            stack_size: AtomicUsize::new(stack_size),
            listeners: VecDeque::new(),
            ready: BeanFactory::get_or_default::<OrderedWorkStealQueue<SchedulableCoroutine>>(
                crate::common::constants::COROUTINE_GLOBAL_QUEUE_BEAN,
            )
            .local_queue(),
            suspend: BinaryHeap::default(),
            syscall: DashMap::default(),
            syscall_suspend: BinaryHeap::default(),
        }
    }

    /// Get the name of this scheduler.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Get the default stack size for the coroutines in this scheduler.
    /// If it has not been set, it will be [`crate::common::constants::DEFAULT_STACK_SIZE`].
    pub fn stack_size(&self) -> usize {
        self.stack_size.load(Ordering::Acquire)
    }

    /// Submit a closure to create new coroutine, then the coroutine will be push into ready queue.
    ///
    /// Allow multiple threads to concurrently submit coroutine to the scheduler,
    /// but only allow one thread to execute scheduling.
    ///
    /// # Errors
    /// if create coroutine fails.
    pub fn submit_co(
        &self,
        f: impl FnOnce(&Suspender<(), ()>, ()) -> Option<usize> + 'static,
        stack_size: Option<usize>,
        priority: Option<c_longlong>,
    ) -> std::io::Result<u64> {
        self.submit_co_inner(f, stack_size, priority, None::<&()>)
    }

    /// Submit a coroutine owned by `owner_ctx`; the reference is kept in the
    /// coroutine's local so higher layers can account it even if the coroutine
    /// is later stolen by another scheduler.
    pub(crate) fn submit_co_with_owner<O>(
        &self,
        f: impl FnOnce(&Suspender<(), ()>, ()) -> Option<usize> + 'static,
        stack_size: Option<usize>,
        priority: Option<c_longlong>,
        owner_ctx: &O,
    ) -> std::io::Result<u64> {
        self.submit_co_inner(f, stack_size, priority, Some(owner_ctx))
    }

    fn submit_co_inner<O>(
        &self,
        f: impl FnOnce(&Suspender<(), ()>, ()) -> Option<usize> + 'static,
        stack_size: Option<usize>,
        priority: Option<c_longlong>,
        owner_ctx: Option<&O>,
    ) -> std::io::Result<u64> {
        let mut co = co!(
            Some(format!("{}@{}", self.name(), uuid::Uuid::new_v4())),
            f,
            Some(stack_size.unwrap_or(self.stack_size())),
            priority
        )?;
        // The coroutine yields `()` when it is cancelled, so an external
        // cancellation can suspend it right away.
        co.set_cancel_yield(());
        if let Some(owner) = owner_ctx {
            _ = co.local.put_ref(OWNER_CTX_KEY, owner);
        }
        self.submit_raw_co(co)
    }

    /// Add a listener to this scheduler.
    pub fn add_listener(&mut self, listener: impl Listener<(), Option<usize>> + 's) {
        self.listeners.push_back(Box::leak(Box::new(listener)));
    }

    /// Submit a raw coroutine, then the coroutine will be push into ready queue.
    ///
    /// Allow multiple threads to concurrently submit coroutine to the scheduler,
    /// but only allow one thread to execute scheduling.
    pub fn submit_raw_co(&self, mut co: SchedulableCoroutine<'s>) -> std::io::Result<u64> {
        for listener in self.listeners.clone() {
            co.add_raw_listener(listener);
        }
        let co_id = co.id;
        self.ready.push(co);
        Ok(co_id)
    }

    /// Resume a coroutine from the syscall table to the ready queue,
    /// it's generally only required for framework level crates.
    ///
    /// If we can't find the coroutine, nothing happens.
    ///
    /// # Errors
    /// if change to ready fails.
    pub fn try_resume(&self, co_id: u64) {
        if let Some((_, co)) = self.syscall.remove(&co_id) {
            match co.state() {
                CoroutineState::Syscall(val, syscall_name, SyscallState::Suspend(_)) => {
                    co.syscall(val, syscall_name, SyscallState::Callback)
                        .expect("change syscall state failed");
                }
                _ => unreachable!("try_resume unexpect CoroutineState"),
            }
            self.ready.push(co);
        }
    }

    /// Schedule the coroutines.
    ///
    /// Allow multiple threads to concurrently submit coroutine to the scheduler,
    /// but only allow one thread to execute scheduling.
    ///
    /// # Errors
    /// see `try_timeout_schedule`.
    pub fn try_schedule(&mut self) -> std::io::Result<HashMap<u64, Result<Option<usize>, &str>>> {
        self.try_timeout_schedule(u64::MAX)
            .map(|(_, results)| results)
    }

    /// Try scheduling the coroutines for up to `dur`.
    ///
    /// Allow multiple threads to concurrently submit coroutine to the scheduler,
    /// but only allow one thread to execute scheduling.
    ///
    /// # Errors
    /// see `try_timeout_schedule`.
    pub fn try_timed_schedule(
        &mut self,
        dur: Duration,
    ) -> std::io::Result<(u64, HashMap<u64, Result<Option<usize>, &str>>)> {
        self.try_timeout_schedule(get_timeout_time(dur))
    }

    /// Attempt to schedule the coroutines before the `timeout_time` timestamp.
    ///
    /// Allow multiple threads to concurrently submit coroutine to the scheduler,
    /// but only allow one thread to schedule.
    ///
    /// Returns the left time in ns.
    ///
    /// # Errors
    /// if change to ready fails.
    pub fn try_timeout_schedule(
        &mut self,
        timeout_time: u64,
    ) -> std::io::Result<(u64, HashMap<u64, Result<Option<usize>, &str>>)> {
        let _guard = CoroutineLocalGuard::enter(self);
        let _current = Self::enter_current(self);
        let mut results = HashMap::new();
        loop {
            let left_time = timeout_time.saturating_sub(now());
            if 0 == left_time {
                return Ok((0, results));
            }
            self.check_ready()?;
            // schedule coroutines
            if let Some(mut coroutine) = self.ready.pop() {
                let co_id = coroutine.id;
                if CANCEL_COROUTINES.contains(&co_id) {
                    _ = CANCEL_COROUTINES.remove(&co_id);
                    warn!("Cancel coroutine:{} successfully !", co_id);
                    continue;
                }
                CoroutineLocalGuard::bind_all(&coroutine.local);
                _ = RUNNING_COROUTINES.insert(co_id, crate::signal::current_thread_id());
                // Resume with a preemption value, so the monitor can preempt
                // the coroutine while it runs: the value is what the
                // coroutine yields when it is preempted.
                let state = coroutine
                    .resume_with_preempt_after((), PREEMPT_THRESHOLD, ())
                    .inspect(|_| {
                        _ = RUNNING_COROUTINES.remove(&co_id);
                    })?;
                CoroutineLocalGuard::unbind_all(&coroutine.local);
                match state {
                    CoroutineState::Syscall((), _, state) => {
                        //挂起协程到系统调用表
                        //如果已包含，说明当前系统调用还有上层父系统调用，因此直接忽略插入结果
                        _ = self.syscall.insert(co_id, coroutine);
                        if let SyscallState::Suspend(timestamp) = state {
                            self.syscall_suspend
                                .push(SyscallSuspendItem { timestamp, co_id });
                        }
                    }
                    CoroutineState::Suspend((), timestamp) => {
                        if timestamp > now() {
                            //挂起协程到时间轮
                            self.suspend.push(SuspendItem {
                                timestamp,
                                coroutine,
                            });
                        } else {
                            //放入就绪队列尾部
                            self.ready.push(coroutine);
                        }
                    }
                    CoroutineState::Canceled => {}
                    CoroutineState::Complete(result) => {
                        assert!(
                            results.insert(co_id, Ok(result)).is_none(),
                            "not consume result"
                        );
                    }
                    CoroutineState::Error(message) => {
                        assert!(
                            results.insert(co_id, Err(message)).is_none(),
                            "not consume result"
                        );
                    }
                    _ => {
                        return Err(Error::other(
                            "try_timeout_schedule should never execute to here",
                        ));
                    }
                }
                continue;
            }
            return Ok((left_time, results));
        }
    }

    fn check_ready(&mut self) -> std::io::Result<()> {
        // Check if the elements in the suspend queue are ready
        while let Some(item) = self.suspend.peek() {
            if now() < item.timestamp {
                break;
            }
            if let Some(item) = self.suspend.pop() {
                item.coroutine.ready()?;
                self.ready.push(item.coroutine);
            }
        }
        // Check if the elements in the syscall suspend queue are ready
        while let Some(item) = self.syscall_suspend.peek() {
            if now() < item.timestamp {
                break;
            }
            if let Some(item) = self.syscall_suspend.pop()
                && let Some((_, co)) = self.syscall.remove(&item.co_id)
            {
                match co.state() {
                    CoroutineState::Syscall(val, syscall_name, SyscallState::Suspend(_)) => {
                        co.syscall(val, syscall_name, SyscallState::Timeout)?;
                        self.ready.push(co);
                    }
                    _ => unreachable!("check_ready should never execute to here"),
                }
            }
        }
        Ok(())
    }

    /// Cancel the coroutine by name.
    pub fn try_cancel_coroutine(co_id: u64) {
        _ = CANCEL_COROUTINES.insert(co_id);
    }

    /// Get the scheduling thread of the coroutine.
    pub fn get_scheduling_thread(co_id: u64) -> Option<usize> {
        RUNNING_COROUTINES.get(&co_id).map(|r| *r)
    }

    #[cfg(test)]
    pub(crate) fn test_insert_running_coroutine(co_id: u64, thread: usize) {
        _ = RUNNING_COROUTINES.insert(co_id, thread);
    }

    #[cfg(test)]
    pub(crate) fn test_remove_running_coroutine(co_id: u64) {
        _ = RUNNING_COROUTINES.remove(&co_id);
    }
}
