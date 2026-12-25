use crate::common::beans::BeanFactory;
use crate::common::constants::{CoroutineState, SyscallState};
use crate::common::event::{self, EventBus, Filter, Subscriber, SubscriptionGuard};
use crate::common::ordered_work_steal::{OrderedLocalQueue, OrderedWorkStealQueue};
use crate::common::{get_timeout_time, now};
use crate::coroutine::Coroutine;
use crate::coroutine::listener::Listener;
use crate::coroutine::suspender::Suspender;
use crate::{co, impl_current_for, impl_display_by_debug, impl_for_named, warn};
use dashmap::{DashMap, DashSet};
use std::cell::{Cell, RefCell};
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::ffi::c_longlong;
use std::io::Error;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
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

static NEXT_SCHEDULER_ID: AtomicU64 = AtomicU64::new(1);

const LOCAL_WORKER_KEY: &str = "open_coroutine_local_worker";

/// The scheduler impls.
#[repr(C)]
#[derive(Debug)]
pub struct Scheduler<'s> {
    name: String,
    id: u64,
    stack_size: AtomicUsize,
    listeners: VecDeque<&'s dyn Listener<(), Option<usize>>>,
    #[doc = include_str!("../docs/en/ordered-work-steal.md")]
    ready: OrderedLocalQueue<'s, SchedulableCoroutine<'s>>,
    local_ready: RefCell<VecDeque<SchedulableCoroutine<'s>>>,
    suspend: BinaryHeap<SuspendItem<'s>>,
    syscall: DashMap<u64, SchedulableCoroutine<'s>>,
    syscall_suspend: BinaryHeap<SyscallSuspendItem>,
    events: Box<EventBus>,
    owner_ctx: Cell<*const ()>,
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
            self.local_ready.borrow().is_empty(),
            "There are still local coroutines to be carried out in the local queue:{:#?} !",
            self.local_ready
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

impl_current_for!(SCHEDULER, Scheduler<'s>);

impl_display_by_debug!(Scheduler<'s>);

#[allow(clippy::type_complexity)]
impl<'s> Scheduler<'s> {
    /// Creates a new scheduler.
    #[must_use]
    pub fn new(name: String, stack_size: usize) -> Self {
        let id = NEXT_SCHEDULER_ID.fetch_add(1, Ordering::Relaxed);
        Scheduler {
            name,
            id,
            stack_size: AtomicUsize::new(stack_size),
            listeners: VecDeque::new(),
            ready: BeanFactory::get_or_default::<OrderedWorkStealQueue<SchedulableCoroutine>>(
                crate::common::constants::COROUTINE_GLOBAL_QUEUE_BEAN,
            )
            .local_queue(),
            local_ready: RefCell::new(VecDeque::new()),
            suspend: BinaryHeap::default(),
            syscall: DashMap::default(),
            syscall_suspend: BinaryHeap::default(),
            events: Box::new(EventBus::new(id)),
            owner_ctx: Cell::new(std::ptr::null()),
        }
    }

    /// Get the name of this scheduler.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    pub(crate) fn set_executor_ctx(&self, ctx: *const ()) {
        self.owner_ctx.set(ctx);
        self.events.set_executor_ctx(ctx);
    }

    pub(crate) fn current_executor_ctx() -> *const () {
        Self::current().map_or(std::ptr::null(), |scheduler| scheduler.owner_ctx.get())
    }

    pub(crate) fn subscribe_event(
        &mut self,
        subscriber: Box<dyn Subscriber>,
        filters: &[Filter],
    ) -> std::io::Result<SubscriptionGuard> {
        self.events.subscribe(subscriber, filters)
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
        self.submit_co_inner(f, stack_size, priority, false)
    }

    /// Submit an internal worker coroutine that stays on this scheduler's
    /// local ready queue and is never stolen by other schedulers.
    pub(crate) fn submit_local_co(
        &self,
        f: impl FnOnce(&Suspender<(), ()>, ()) -> Option<usize> + 'static,
        stack_size: Option<usize>,
        priority: Option<c_longlong>,
    ) -> std::io::Result<u64> {
        self.submit_co_inner(f, stack_size, priority, true)
    }

    fn submit_co_inner(
        &self,
        f: impl FnOnce(&Suspender<(), ()>, ()) -> Option<usize> + 'static,
        stack_size: Option<usize>,
        priority: Option<c_longlong>,
        local: bool,
    ) -> std::io::Result<u64> {
        let co = co!(
            Some(format!("{}@{}", self.name(), uuid::Uuid::new_v4())),
            f,
            Some(stack_size.unwrap_or(self.stack_size())),
            priority
        )?;
        Ok(self.register_co(co, local))
    }

    fn register_co(&self, mut co: SchedulableCoroutine<'s>, local: bool) -> u64 {
        if local {
            _ = co.local.put(LOCAL_WORKER_KEY, ());
        }
        event::bind_owner(&co.local, self.id);
        event::bind_executor(&co.local, self.id);
        for listener in self.listeners.clone() {
            co.add_raw_listener(listener);
        }
        let co_id = co.id;
        if local {
            self.local_ready.borrow_mut().push_back(co);
        } else {
            self.ready.push(co);
        }
        co_id
    }

    fn push_ready(&self, coroutine: SchedulableCoroutine<'s>) {
        if coroutine.local.get::<()>(LOCAL_WORKER_KEY).is_some() {
            self.local_ready.borrow_mut().push_back(coroutine);
        } else {
            self.ready.push(coroutine);
        }
    }

    /// Add a listener to this scheduler.
    pub fn add_listener(&mut self, listener: impl Listener<(), Option<usize>> + 's) {
        self.listeners.push_back(Box::leak(Box::new(listener)));
    }

    /// Submit a raw coroutine, then the coroutine will be push into ready queue.
    ///
    /// Allow multiple threads to concurrently submit coroutine to the scheduler,
    /// but only allow one thread to execute scheduling.
    pub fn submit_raw_co(&self, co: SchedulableCoroutine<'s>) -> std::io::Result<u64> {
        Ok(self.register_co(co, false))
    }

    /// Resume a coroutine from the syscall table to the ready queue,
    /// it's generally only required for framework level crates.
    ///
    /// If we can't find the coroutine, nothing happens.
    ///
    /// # Errors
    /// if change to ready fails.
    pub fn try_resume(&self, co_id: u64) {
        let _bus = event::enter_bus(&self.events);
        if let Some((_, co)) = self.syscall.remove(&co_id) {
            event::bind_executor(&co.local, self.id);
            match co.state() {
                CoroutineState::Syscall(val, syscall_name, SyscallState::Suspend(_)) => {
                    co.syscall(val, syscall_name, SyscallState::Callback)
                        .expect("change syscall state failed");
                }
                _ => unreachable!("try_resume unexpect CoroutineState"),
            }
            self.push_ready(co);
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
        let _bus = event::enter_bus(&self.events);
        let _current = Self::enter_current(self);
        let mut results = HashMap::new();
        loop {
            let left_time = timeout_time.saturating_sub(now());
            if 0 == left_time {
                return Ok((0, results));
            }
            self.check_ready()?;
            // schedule coroutines: local workers first, then stealable ready queue
            let local = self.local_ready.borrow_mut().pop_front();
            if let Some(mut coroutine) = local.or_else(|| self.ready.pop()) {
                let co_id = coroutine.id;
                if CANCEL_COROUTINES.contains(&co_id) {
                    _ = CANCEL_COROUTINES.remove(&co_id);
                    warn!("Cancel coroutine:{} successfully !", co_id);
                    continue;
                }
                event::bind_executor(&coroutine.local, self.id);
                _ = RUNNING_COROUTINES.insert(co_id, crate::signal::current_thread_id());
                match coroutine.resume().inspect(|_| {
                    _ = RUNNING_COROUTINES.remove(&co_id);
                })? {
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
                            self.push_ready(coroutine);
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
                event::bind_executor(&item.coroutine.local, self.id);
                item.coroutine.ready()?;
                self.push_ready(item.coroutine);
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
                        event::bind_executor(&co.local, self.id);
                        co.syscall(val, syscall_name, SyscallState::Timeout)?;
                        self.push_ready(co);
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
}
