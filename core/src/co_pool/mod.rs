use crate::co_pool::creator::CoroutineCreator;
use crate::co_pool::task::Task;
use crate::common::beans::BeanFactory;
use crate::common::constants::{
    AtomicPoolState, CURRENT_COROUTINE_POOL_KEY, OWNER_CTX_KEY, PoolState,
};
use crate::common::ordered_work_steal::{OrderedLocalQueue, OrderedWorkStealQueue};
use crate::common::{CondvarBlocker, get_timeout_time, now};
use crate::coroutine::local::{BindCoroutineContext, CoroutineLocal, CoroutineLocalGuard};
use crate::coroutine::suspender::Suspender;
use crate::scheduler::{SchedulableCoroutine, Scheduler};
use crate::{error, impl_current_for, impl_display_by_debug, impl_for_named, trace, warn};
use dashmap::{DashMap, DashSet};
use std::ffi::c_longlong;
use std::io::{Error, ErrorKind};
use std::ops::{Deref, DerefMut};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// Task abstraction and impl.
pub mod task;

/// Coroutine pool state abstraction and impl.
mod state;

/// Creator for coroutine pool.
mod creator;

/// `task_id` -> `co_id`
static RUNNING_TASKS: LazyLock<DashMap<u64, u64>> = LazyLock::new(DashMap::new);

static CANCEL_TASKS: LazyLock<DashSet<u64>> = LazyLock::new(DashSet::new);

/// The coroutine pool impls.
#[repr(C)]
#[derive(Debug)]
pub struct CoroutinePool<'p> {
    //协程池状态
    state: AtomicPoolState,
    //任务队列
    #[doc = include_str!("../../docs/en/ordered-work-steal.md")]
    task_queue: OrderedLocalQueue<'p, Task<'p>>,
    //工作协程组
    workers: Scheduler<'p>,
    //当前协程数
    running: AtomicUsize,
    //尝试取出任务失败的次数
    pop_fail_times: AtomicUsize,
    //最小协程数，即核心协程数
    min_size: AtomicUsize,
    //最大协程数
    max_size: AtomicUsize,
    //非核心协程的最大存活时间，单位ns
    keep_alive_time: AtomicU64,
    //阻滞器
    blocker: Arc<CondvarBlocker>,
    //正在等待结果的
    waits: DashMap<u64, Arc<(Mutex<bool>, Condvar)>>,
    //任务执行结果
    results: DashMap<u64, Result<Option<usize>, &'p str>>,
    no_waits: DashSet<u64>,
}

impl Drop for CoroutinePool<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        self.stop(Duration::from_secs(30)).unwrap_or_else(|e| {
            panic!("Failed to stop coroutine pool {} due to {e} !", self.name())
        });
        assert_eq!(
            PoolState::Stopped,
            self.state(),
            "The coroutine pool is not stopped !"
        );
        assert_eq!(
            0,
            self.get_running_size(),
            "There are still tasks in progress !"
        );
        if !self.task_queue.is_empty() {
            error!("Forget some tasks when closing the pool");
        }
    }
}

impl Default for CoroutinePool<'_> {
    fn default() -> Self {
        Self::new(
            format!("open-coroutine-pool-{:?}", std::thread::current().id()),
            crate::common::constants::DEFAULT_STACK_SIZE,
            0,
            65536,
            0,
        )
    }
}

impl<'p> Deref for CoroutinePool<'p> {
    type Target = Scheduler<'p>;

    fn deref(&self) -> &Self::Target {
        &self.workers
    }
}

impl DerefMut for CoroutinePool<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.workers
    }
}

impl_for_named!(CoroutinePool<'p>);

impl_current_for!(
    COROUTINE_POOL,
    CoroutinePool<'p>,
    CURRENT_COROUTINE_POOL_KEY
);

impl BindCoroutineContext for CoroutinePool<'_> {
    fn bind_context(&self, local: &CoroutineLocal<'_>) {
        _ = local.put_ref(CURRENT_COROUTINE_POOL_KEY, self);
    }

    fn unbind_context(&self, local: &CoroutineLocal<'_>) {
        _ = local.remove_ref::<Self>(CURRENT_COROUTINE_POOL_KEY);
    }
}

impl_display_by_debug!(CoroutinePool<'p>);

impl<'p> CoroutinePool<'p> {
    /// Create a new `CoroutinePool` instance.
    #[must_use]
    pub fn new(
        name: String,
        stack_size: usize,
        min_size: usize,
        max_size: usize,
        keep_alive_time: u64,
    ) -> Self {
        let mut workers = Scheduler::new(name, stack_size);
        workers.add_listener(CoroutineCreator::default());
        CoroutinePool {
            state: AtomicPoolState::new(PoolState::Running),
            workers,
            running: AtomicUsize::new(0),
            pop_fail_times: AtomicUsize::new(0),
            min_size: AtomicUsize::new(min_size),
            max_size: AtomicUsize::new(max_size),
            task_queue: BeanFactory::get_or_default::<OrderedWorkStealQueue<Task<'p>>>(
                crate::common::constants::TASK_GLOBAL_QUEUE_BEAN,
            )
            .local_queue(),
            keep_alive_time: AtomicU64::new(keep_alive_time),
            blocker: Arc::default(),
            results: DashMap::new(),
            waits: DashMap::default(),
            no_waits: DashSet::default(),
        }
    }

    /// Set the minimum coroutine number in this pool.
    pub fn set_min_size(&self, min_size: usize) {
        self.min_size.store(min_size, Ordering::Release);
    }

    /// Get the minimum coroutine number in this pool
    pub fn get_min_size(&self) -> usize {
        self.min_size.load(Ordering::Acquire)
    }

    /// Gets the number of coroutines currently running in this pool.
    pub fn get_running_size(&self) -> usize {
        self.running.load(Ordering::Acquire)
    }

    fn increment_running(&self) {
        _ = self.running.fetch_add(1, Ordering::Release);
    }

    fn decrement_running(&self) {
        _ = self
            .running
            .try_update(Ordering::AcqRel, Ordering::Acquire, |c| {
                Some(c.saturating_sub(1))
            });
    }

    /// Set the maximum coroutine number in this pool.
    pub fn set_max_size(&self, max_size: usize) {
        self.max_size.store(max_size, Ordering::Release);
    }

    /// Get the maximum coroutine number in this pool.
    pub fn get_max_size(&self) -> usize {
        self.max_size.load(Ordering::Acquire)
    }

    /// Set the maximum idle time running in this pool.
    /// `keep_alive_time` has `ns` units.
    pub fn set_keep_alive_time(&self, keep_alive_time: u64) {
        self.keep_alive_time
            .store(keep_alive_time, Ordering::Release);
    }

    /// Get the maximum idle time running in this pool.
    /// Returns in `ns` units.
    pub fn get_keep_alive_time(&self) -> u64 {
        self.keep_alive_time.load(Ordering::Acquire)
    }

    /// Returns `true` if the task queue is empty.
    pub fn is_empty(&self) -> bool {
        self.task_queue.is_empty()
    }

    /// Returns `true` if the local&global task queue is empty.
    ///
    /// Don't care about other local queue, but do care about global queue.
    pub fn is_local_empty(&self) -> bool {
        self.task_queue.is_local_empty() && self.task_queue.is_global_empty()
    }

    /// Returns the number of tasks owned by this pool.
    pub fn size(&self) -> usize {
        self.task_queue.len()
    }

    /// Stop this coroutine pool.
    pub fn stop(&mut self, dur: Duration) -> std::io::Result<()> {
        match self.state() {
            PoolState::Running => {
                assert_eq!(PoolState::Running, self.stopping()?);
                self.do_stop(dur)?;
            }
            PoolState::Stopping => self.do_stop(dur)?,
            PoolState::Stopped => self.do_clean(),
        }
        Ok(())
    }

    fn do_stop(&mut self, dur: Duration) -> std::io::Result<()> {
        let timeout_time = get_timeout_time(dur);
        loop {
            _ = self.try_timeout_schedule_task(timeout_time)?;
            if self.get_running_size() == 0 || timeout_time.saturating_sub(now()) == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(PoolState::Stopping, self.stopped()?);
        self.do_clean();
        Ok(())
    }

    fn do_clean(&mut self) {
        // clean up remaining wait tasks; collect keys first — notify()
        // removes from `waits`, which deadlocks against the live iterator
        let task_ids: Vec<u64> = self.waits.iter().map(|r| *r.key()).collect();
        for task_id in task_ids {
            _ = self
                .results
                .insert(task_id, Err("The coroutine pool has stopped"));
            self.notify(task_id);
        }
    }

    /// Submit a new task to this pool.
    ///
    /// Allow multiple threads to concurrently submit task to the pool,
    /// but only allow one thread to execute scheduling.
    pub fn submit_task(
        &self,
        name: Option<String>,
        func: impl FnOnce(Option<usize>) -> Option<usize> + 'p,
        param: Option<usize>,
        priority: Option<c_longlong>,
    ) -> std::io::Result<u64> {
        match self.state() {
            PoolState::Running => {}
            PoolState::Stopping | PoolState::Stopped => {
                return Err(Error::other("The coroutine pool is stopping or stopped !"));
            }
        }
        let task = Task::new(
            name.unwrap_or(format!("{}@{}", self.name(), uuid::Uuid::new_v4())),
            func,
            param,
            priority,
        );
        let task_id = task.id();
        self.submit_raw_task(task);
        Ok(task_id)
    }

    /// Submit new task to this pool.
    ///
    /// Allow multiple threads to concurrently submit task to the pool,
    /// but only allow one thread to execute scheduling.
    pub(crate) fn submit_raw_task(&self, task: Task<'p>) {
        self.task_queue.push(task);
        self.blocker.notify();
    }

    /// Attempt to obtain task results with the given `task_id`.
    pub fn try_take_task_result(&self, task_id: u64) -> Option<Result<Option<usize>, &'p str>> {
        self.results.remove(&task_id).map(|(_, r)| r)
    }

    /// clean the task result data.
    pub fn clean_task_result(&self, task_id: u64) {
        if self.try_take_task_result(task_id).is_some() {
            return;
        }
        _ = self.no_waits.insert(task_id);
        _ = CANCEL_TASKS.remove(&task_id);
    }

    /// Use the given `task_id` to obtain task results, and if no results are found,
    /// block the current thread for `wait_time`.
    ///
    /// # Errors
    /// if timeout
    pub fn wait_task_result(
        &self,
        task_id: u64,
        wait_time: Duration,
    ) -> std::io::Result<Result<Option<usize>, &str>> {
        if let Some(r) = self.try_take_task_result(task_id) {
            self.notify(task_id);
            return Ok(r);
        }
        if SchedulableCoroutine::current().is_some() {
            let timeout_time = get_timeout_time(wait_time);
            loop {
                _ = self.try_run();
                if let Some(r) = self.try_take_task_result(task_id) {
                    return Ok(r);
                }
                if timeout_time.saturating_sub(now()) == 0 {
                    return Err(Error::new(ErrorKind::TimedOut, "wait timeout"));
                }
            }
        }
        // entry() makes check-or-insert atomic: concurrent first waiters
        // share one arc instead of racing insert and panicking on the assert
        let arc = self
            .waits
            .entry(task_id)
            .or_insert_with(|| Arc::new((Mutex::new(true), Condvar::new())))
            .clone();
        let (lock, cvar) = &*arc;
        drop(
            cvar.wait_timeout_while(
                lock.lock().map_err(|e| Error::other(format!("{e}")))?,
                wait_time,
                |&mut pending| pending,
            )
            .map_err(|e| Error::other(format!("{e}")))?,
        );
        if let Some(r) = self.try_take_task_result(task_id) {
            self.notify(task_id);
            return Ok(r);
        }
        Err(Error::new(ErrorKind::TimedOut, "wait timeout"))
    }

    fn can_recycle(&self) -> bool {
        match self.state() {
            PoolState::Running => false,
            PoolState::Stopping | PoolState::Stopped => true,
        }
    }

    /// Try to create a coroutine in this pool.
    ///
    /// # Errors
    /// if create failed.
    fn try_grow(&self) -> std::io::Result<()> {
        if self.task_queue.is_empty() {
            // No task to run
            trace!("The coroutine pool:{} has no task !", self.name());
            return Ok(());
        }
        let create_time = now();
        self.submit_co(
            move |suspender, ()| {
                let mut accounted_pool: *const () = std::ptr::null();
                loop {
                    let pool = Self::current()?;
                    if accounted_pool != std::ptr::from_ref(pool).cast::<()>() {
                        pool.rebind_worker_pool();
                        accounted_pool = std::ptr::from_ref(pool).cast::<()>();
                    }
                    if pool.try_run().is_some() {
                        pool.reset_pop_fail_times();
                        continue;
                    }
                    let running = pool.get_running_size();
                    if now().saturating_sub(create_time) >= pool.get_keep_alive_time()
                        && running > pool.get_min_size()
                        || pool.can_recycle()
                    {
                        return None;
                    }
                    _ = pool.pop_fail_times.fetch_add(1, Ordering::Release);
                    match pool.pop_fail_times.load(Ordering::Acquire).cmp(&running) {
                        //让出CPU给下一个协程
                        std::cmp::Ordering::Less => suspender.suspend(),
                        //减少CPU在N个无任务的协程中空轮询
                        std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {
                            pool.blocker.clone().block(Duration::from_millis(1));
                            pool.reset_pop_fail_times();
                        }
                    }
                }
            },
            None,
            None,
        )
    }

    /// Rebind a worker coroutine's ownership to the pool currently executing
    /// it (`self`). Moves the `running` accounting from the previous pool
    /// (which may have been stopped after the worker was stolen) to `self`.
    fn rebind_worker_pool(&self) {
        let Some(co) = SchedulableCoroutine::current() else {
            return;
        };
        let local = &co.local;
        match local.get_ref::<Self>(OWNER_CTX_KEY) {
            Some(owner) if std::ptr::eq(owner, self) => {}
            owner => {
                if let Some(owner) = owner {
                    owner.decrement_running();
                }
                self.increment_running();
                _ = local.put_ref(OWNER_CTX_KEY, self);
            }
        }
    }

    /// Try to create a coroutine in this pool.
    ///
    /// # Errors
    /// if create failed.
    pub fn submit_co(
        &self,
        f: impl FnOnce(&Suspender<(), ()>, ()) -> Option<usize> + 'static,
        stack_size: Option<usize>,
        priority: Option<c_longlong>,
    ) -> std::io::Result<()> {
        if self.get_running_size() >= self.get_max_size() {
            trace!(
                "The coroutine pool:{} has reached its maximum size !",
                self.name()
            );
            return Err(Error::other(
                "The coroutine pool has reached its maximum size !",
            ));
        }
        // Count the worker before it becomes visible to other schedulers, so
        // a stolen worker can never rebind ownership ahead of this increment.
        self.increment_running();
        match self
            .workers
            .submit_co_with_owner(f, stack_size, priority, self)
        {
            Ok(_) => Ok(()),
            Err(e) => {
                self.decrement_running();
                Err(e)
            }
        }
    }

    fn reset_pop_fail_times(&self) {
        self.pop_fail_times.store(0, Ordering::Release);
    }

    fn try_run(&self) -> Option<()> {
        self.task_queue.pop().map(|task| {
            let task_id = task.id();
            if CANCEL_TASKS.contains(&task_id) {
                _ = CANCEL_TASKS.remove(&task_id);
                warn!("Cancel task:{} successfully !", task_id);
                return;
            }
            if let Some(co) = SchedulableCoroutine::current() {
                _ = RUNNING_TASKS.insert(task_id, co.id);
            }
            let (_, result) = task.run();
            _ = RUNNING_TASKS.remove(&task_id);
            if self.no_waits.contains(&task_id) {
                _ = self.no_waits.remove(&task_id);
                return;
            }
            assert!(
                self.results.insert(task_id, result).is_none(),
                "The previous result was not retrieved in a timely manner"
            );
            self.notify(task_id);
        })
    }

    fn notify(&self, task_id: u64) {
        if let Some((_, arc)) = self.waits.remove(&task_id) {
            let (lock, cvar) = &*arc;
            let mut pending = lock.lock().expect("notify task failed");
            *pending = false;
            cvar.notify_one();
        }
    }

    /// Try to cancel a task.
    pub fn try_cancel_task(task_id: u64) {
        // 检查正在运行的任务是否是要取消的任务
        if let Some(info) = RUNNING_TASKS.get(&task_id) {
            let co_name = *info;
            // todo windows support
            #[allow(unused_variables)]
            if let Some(thread) = Scheduler::get_scheduling_thread(co_name) {
                // 发送取消信号，在运行时取消任务
                #[cfg(unix)]
                if crate::signal::send_to_thread(thread, crate::signal::Signal::Cancel) {
                    warn!(
                        "Attempt to cancel task:{} running on coroutine:{} by thread:{}, cancelling...",
                        task_id, co_name, thread
                    );
                } else {
                    error!(
                        "Attempt to cancel task:{} running on coroutine:{} by thread:{} failed !",
                        task_id, co_name, thread
                    );
                }
            } else {
                // 添加到待取消队列
                Scheduler::try_cancel_coroutine(co_name);
                warn!(
                    "Attempt to cancel task:{} running on coroutine:{}, cancelling...",
                    task_id, co_name
                );
            }
        } else {
            // 添加到待取消队列
            _ = CANCEL_TASKS.insert(task_id);
            warn!("Attempt to cancel task:{}, cancelling...", task_id);
        }
    }

    /// Schedule the tasks.
    ///
    /// Allow multiple threads to concurrently submit task to the pool,
    /// but only allow one thread to execute scheduling.
    ///
    /// # Errors
    /// see `try_timeout_schedule`.
    pub fn try_schedule_task(&mut self) -> std::io::Result<()> {
        self.try_timeout_schedule_task(u64::MAX).map(|_| ())
    }

    /// Try scheduling the tasks for up to `dur`.
    ///
    /// Allow multiple threads to concurrently submit task to the scheduler,
    /// but only allow one thread to execute scheduling.
    ///
    /// # Errors
    /// see `try_timeout_schedule`.
    pub fn try_timed_schedule_task(&mut self, dur: Duration) -> std::io::Result<u64> {
        self.try_timeout_schedule_task(get_timeout_time(dur))
    }

    /// Attempt to schedule the tasks before the `timeout_time` timestamp.
    ///
    /// Allow multiple threads to concurrently submit task to the scheduler,
    /// but only allow one thread to execute scheduling.
    ///
    /// Returns the left time in ns.
    ///
    /// # Errors
    /// if change to ready fails.
    pub fn try_timeout_schedule_task(&mut self, timeout_time: u64) -> std::io::Result<u64> {
        let _guard = CoroutineLocalGuard::enter(self);
        match self.state() {
            PoolState::Running | PoolState::Stopping => {
                drop(self.try_grow());
            }
            PoolState::Stopped => return Err(Error::other("The coroutine pool is stopped !")),
        }
        let _current = Self::enter_current(self);
        self.workers
            .try_timeout_schedule(timeout_time)
            .map(|(left_time, _)| left_time)
    }
}
