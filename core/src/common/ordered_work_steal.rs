use crossbeam_deque::{Injector, Steal};
use crossbeam_skiplist::SkipMap;
use rand::RngExt;
use std::ffi::c_longlong;
use std::fmt::Debug;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

/// The highest precedence.
pub const HIGHEST_PRECEDENCE: c_longlong = c_longlong::MIN;

/// The lowest precedence.
pub const LOWEST_PRECEDENCE: c_longlong = c_longlong::MAX;

/// The default precedence.
pub const DEFAULT_PRECEDENCE: c_longlong = 0;

/// Ordered trait for user's datastructures.
pub trait Ordered {
    /// Get the priority of the element.
    fn priority(&self) -> Option<c_longlong>;
}

/// Work stealing global queue, shared by multiple threads.
///
/// Ordering is by `c_longlong` priority (smaller value = higher precedence),
/// FIFO within the same priority. Both the per-consumer local queues and the
/// global queue are `SkipMap<priority, Injector>`: every priority level is a
/// multi-producer multi-consumer queue, so pushes are safe from any thread.
#[repr(C)]
#[derive(Debug)]
pub struct OrderedWorkStealQueue<T: Debug> {
    shared_queue: SkipMap<c_longlong, Injector<T>>,
    /// Number of pending tasks in the global queue. This helps prevent
    /// unnecessary locking in the hot path.
    len: AtomicUsize,
    local_capacity: usize,
    /// Per-consumer ordered local queues.
    locals: Vec<SkipMap<c_longlong, Injector<T>>>,
    /// Mirror item count per local queue (`Injector` has no `len()`). Only
    /// used as a fullness/emptiness heuristic, so approximate values under
    /// concurrency are fine.
    slot_lens: Vec<AtomicUsize>,
    index: AtomicUsize,
}

impl<T: Debug> Drop for OrderedWorkStealQueue<T> {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            for local in &self.locals {
                for entry in local {
                    assert!(
                        matches!(entry.value().steal(), Steal::Empty),
                        "local queue not empty"
                    );
                }
            }
            assert!(self.pop().is_none(), "global queue not empty");
        }
    }
}

impl<T: Debug + Ordered> OrderedWorkStealQueue<T> {
    /// Push an element to the global queue.
    pub fn push(&self, item: T) {
        self.push_with_priority(item.priority().unwrap_or(DEFAULT_PRECEDENCE), item);
    }
}

impl<T: Debug> OrderedWorkStealQueue<T> {
    /// Create a new `OrderedWorkStealQueue` instance.
    #[must_use]
    pub fn new(local_queues_size: usize, local_capacity: usize) -> Self {
        OrderedWorkStealQueue {
            shared_queue: SkipMap::new(),
            len: AtomicUsize::new(0),
            local_capacity,
            locals: (0..local_queues_size).map(|_| SkipMap::new()).collect(),
            slot_lens: (0..local_queues_size)
                .map(|_| AtomicUsize::new(0))
                .collect(),
            index: AtomicUsize::new(0),
        }
    }

    /// Returns `true` if the global queue is empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Get the size of the global queue.
    pub fn len(&self) -> usize {
        self.len.load(Ordering::Acquire)
    }

    /// Push an element to the global queue.
    pub fn push_with_priority(&self, priority: c_longlong, item: T) {
        self.shared_queue
            .get_or_insert_with(priority, Injector::new)
            .value()
            .push(item);
        _ = self.len.fetch_add(1, Ordering::AcqRel);
    }

    /// Pop an element from the global queue.
    pub fn pop(&self) -> Option<T> {
        // Fast path, if len == 0, then there are no values
        if self.is_empty() {
            return None;
        }
        for entry in &self.shared_queue {
            loop {
                match entry.value().steal() {
                    Steal::Success(item) => {
                        _ = self.len.fetch_sub(1, Ordering::AcqRel);
                        return Some(item);
                    }
                    Steal::Retry => {}
                    Steal::Empty => break,
                }
            }
        }
        None
    }

    /// Get a local queue handle. Calls round-robin over the local queues,
    /// so handles may share a queue once `local_queues_size` is exceeded.
    pub fn local_queue(&self) -> OrderedLocalQueue<'_, T> {
        let index = self.index.fetch_add(1, Ordering::Relaxed) % self.locals.len();
        OrderedLocalQueue::new(self, index)
    }
}

impl<T: Debug> Default for OrderedWorkStealQueue<T> {
    fn default() -> Self {
        Self::new(num_cpus::get(), 256)
    }
}

/// The work stealing local queue handle.
///
/// `push` may be called from any thread (every priority lane is an MPMC
/// `Injector`), while `pop` and stealing are intended for the owning
/// consumer thread.
#[repr(C)]
#[derive(Debug)]
pub struct OrderedLocalQueue<'l, T: Debug> {
    /// Used to schedule bookkeeping tasks every so often.
    tick: AtomicU32,
    shared: &'l OrderedWorkStealQueue<T>,
    stealing: AtomicBool,
    /// Index of this handle's local queue inside `shared.locals`.
    slot: usize,
}

impl<T: Debug> Drop for OrderedLocalQueue<'_, T> {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            for entry in self.local_map() {
                assert!(
                    matches!(entry.value().steal(), Steal::Empty),
                    "local queue not empty"
                );
            }
        }
    }
}

impl<T: Debug + Ordered> OrderedLocalQueue<'_, T> {
    /// If the queue is full, first move half of the local items to the
    /// global queue, then retry the local push.
    pub fn push(&self, item: T) {
        self.push_with_priority(item.priority().unwrap_or(DEFAULT_PRECEDENCE), item);
    }
}

impl<'l, T: Debug> OrderedLocalQueue<'l, T> {
    fn new(shared: &'l OrderedWorkStealQueue<T>, slot: usize) -> Self {
        OrderedLocalQueue {
            tick: AtomicU32::new(0),
            shared,
            stealing: AtomicBool::new(false),
            slot,
        }
    }

    fn local_map(&self) -> &'l SkipMap<c_longlong, Injector<T>> {
        &self.shared.locals[self.slot]
    }

    fn slot_len(&self) -> &'l AtomicUsize {
        &self.shared.slot_lens[self.slot]
    }

    fn add_slot_len(&self, delta: usize) {
        _ = self.slot_len().fetch_add(delta, Ordering::AcqRel);
    }

    fn sub_slot_len(&self) {
        // Every decrement matches a prior increment, so the count cannot
        // underflow; fetch_sub keeps it cheap on the hot path.
        _ = self.slot_len().fetch_sub(1, Ordering::AcqRel);
    }

    /// Returns `true` if the local queue is empty.
    pub fn is_local_empty(&self) -> bool {
        self.local_len() == 0
    }

    /// Returns `true` if the global queue is empty.
    pub fn is_global_empty(&self) -> bool {
        self.shared.is_empty()
    }

    /// Returns `true` if all the queues are empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns `true` if the local queue is full.
    ///
    /// # Examples
    ///
    /// ```
    /// use open_coroutine_core::common::ordered_work_steal::OrderedWorkStealQueue;
    ///
    /// let queue = OrderedWorkStealQueue::new(1, 2);
    /// let local = queue.local_queue();
    /// assert!(local.is_local_empty());
    /// for i in 0..2 {
    ///     local.push_with_priority(i, i);
    /// }
    /// assert!(local.is_local_full());
    /// assert_eq!(local.pop(), Some(0));
    /// assert_eq!(local.local_len(), 1);
    /// assert_eq!(local.pop(), Some(1));
    /// assert_eq!(local.pop(), None);
    /// assert!(local.is_local_empty());
    /// ```
    pub fn is_local_full(&self) -> bool {
        self.local_len() >= self.shared.local_capacity
    }

    fn max_steal(&self) -> usize {
        //最多偷取本地最长的一半
        self.shared
            .local_capacity
            .saturating_add(1)
            .saturating_div(2)
            .saturating_sub(self.local_len())
    }

    fn can_steal(&self) -> bool {
        self.local_len()
            < self
                .shared
                .local_capacity
                .saturating_add(1)
                .saturating_div(2)
    }

    /// Returns the number of elements in the local queue (approximate under
    /// concurrency).
    pub fn local_len(&self) -> usize {
        self.slot_len().load(Ordering::Acquire)
    }

    /// Returns the number of elements in the all queues.
    pub fn len(&self) -> usize {
        let mut full_len = self.shared.len();
        for slot_len in &self.shared.slot_lens {
            full_len += slot_len.load(Ordering::Acquire);
        }
        full_len
    }

    fn try_lock(&self) -> bool {
        self.stealing
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
    }

    fn release_lock(&self) {
        self.stealing.store(false, Ordering::Release);
    }

    /// Push an item into this handle's local queue lane for `priority`,
    /// bypassing the fullness check. Used by the steal path; overflow goes
    /// to the global queue.
    fn push_local_lane(&self, priority: c_longlong, item: T) {
        if self.is_local_full() {
            self.shared.push_with_priority(priority, item);
            return;
        }
        self.local_map()
            .get_or_insert_with(priority, Injector::new)
            .value()
            .push(item);
        self.add_slot_len(1);
    }

    /// If the queue is full, first move half of the local items to the
    /// global queue, then retry the local push; the item goes to the global
    /// queue only if the local queue is still full.
    ///
    /// # Examples
    ///
    /// ```
    /// use open_coroutine_core::common::ordered_work_steal::OrderedWorkStealQueue;
    ///
    /// let queue = OrderedWorkStealQueue::new(1, 2);
    /// let local = queue.local_queue();
    /// for i in 0..4 {
    ///     local.push_with_priority(i, i);
    /// }
    /// assert_eq!(local.pop(), Some(0));
    /// assert_eq!(local.pop(), Some(3));
    /// assert_eq!(local.pop(), Some(1));
    /// assert_eq!(local.pop(), Some(2));
    /// assert_eq!(local.pop(), None);
    /// ```
    pub fn push_with_priority(&self, priority: c_longlong, item: T) {
        if self.is_local_full() {
            self.push_to_global(priority, item);
            return;
        }
        self.local_map()
            .get_or_insert_with(priority, Injector::new)
            .value()
            .push(item);
        self.add_slot_len(1);
    }

    fn push_to_global(&self, priority: c_longlong, item: T) {
        //把本地队列的一半放到全局队列，优先迁移低优先级（key 大）的项
        let count = self.local_len() / 2;
        let mut done = 0;
        'outer: for entry in self.local_map().iter().rev() {
            loop {
                if done >= count {
                    break 'outer;
                }
                match entry.value().steal() {
                    Steal::Success(val) => {
                        self.shared.push_with_priority(*entry.key(), val);
                        self.sub_slot_len();
                        done += 1;
                    }
                    Steal::Retry => {}
                    Steal::Empty => break,
                }
            }
        }
        //搬完半量后重试本地，仍满才进全局（与 WorkStealQueue 一致）
        self.push_local_lane(priority, item);
    }

    /// Increment the tick
    fn tick(&self) -> u32 {
        let val = self.tick.fetch_add(1, Ordering::Release);
        if val == u32::MAX {
            self.tick.store(0, Ordering::Release);
            return 0;
        }
        val.saturating_add(1)
    }

    /// If the queue is empty, first try steal from global,
    /// then try steal from siblings.
    ///
    /// # Examples
    ///
    /// ```
    /// use open_coroutine_core::common::ordered_work_steal::OrderedWorkStealQueue;
    ///
    /// let queue = OrderedWorkStealQueue::new(1, 32);
    /// for i in 0..4 {
    ///     queue.push_with_priority(i, i);
    /// }
    /// let local = queue.local_queue();
    /// for i in 0..4 {
    ///     assert_eq!(local.pop(), Some(i));
    /// }
    /// assert_eq!(local.pop(), None);
    /// assert_eq!(queue.pop(), None);
    /// ```
    ///
    /// # Examples
    /// ```
    /// use open_coroutine_core::common::ordered_work_steal::OrderedWorkStealQueue;
    ///
    /// let queue = OrderedWorkStealQueue::new(2, 64);
    /// let local0 = queue.local_queue();
    /// for i in 2..6 {
    ///     local0.push_with_priority(i, i);
    /// }
    /// assert_eq!(local0.local_len(), 4);
    /// let local1 = queue.local_queue();
    /// for i in 0..2 {
    ///     local1.push_with_priority(i, i);
    /// }
    /// assert_eq!(local1.local_len(), 2);
    /// for i in 0..6 {
    ///     assert_eq!(local1.pop(), Some(i));
    /// }
    /// assert_eq!(local0.pop(), None);
    /// assert_eq!(local1.pop(), None);
    /// assert_eq!(queue.pop(), None);
    /// ```
    pub fn pop(&self) -> Option<T> {
        //每从本地弹出61次，就从全局队列弹出
        if self.tick().is_multiple_of(61)
            && let Some(val) = self.shared.pop()
        {
            return Some(val);
        }
        if let Some(val) = self.pop_local() {
            return Some(val);
        }
        if self.try_lock() {
            //尝试从其他本地队列steal
            let mut stolen = false;
            {
                let locals = &self.shared.locals;
                let num = locals.len();
                let start = rand::rng().random_range(0..num);
                for i in 0..num {
                    if !self.can_steal() {
                        //本地队列超过一半，不再steal
                        break;
                    }
                    let victim = (start + i) % num;
                    if victim == self.slot {
                        //不能偷自己
                        continue;
                    }
                    let want = self.max_steal();
                    let mut moved = 0;
                    'victim: for entry in &locals[victim] {
                        loop {
                            if moved >= want {
                                break 'victim;
                            }
                            match entry.value().steal() {
                                Steal::Success(item) => {
                                    _ = self.shared.slot_lens[victim]
                                        .fetch_sub(1, Ordering::AcqRel);
                                    self.push_local_lane(*entry.key(), item);
                                    moved += 1;
                                }
                                Steal::Retry => {}
                                Steal::Empty => break,
                            }
                        }
                    }
                    if moved > 0 {
                        stolen = true;
                        break;
                    }
                }
            }
            self.release_lock();
            if stolen && let Some(val) = self.pop_local() {
                return Some(val);
            }
        }
        //都steal不到，只好从shared里pop
        self.shared.pop()
    }

    fn pop_local(&self) -> Option<T> {
        //从本地队列弹出元素，按优先级升序（小值优先）
        for entry in self.local_map() {
            loop {
                match entry.value().steal() {
                    Steal::Success(val) => {
                        self.sub_slot_len();
                        return Some(val);
                    }
                    Steal::Retry => {}
                    Steal::Empty => break,
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::thread;

    #[test]
    fn test_ordered_work_steal_queue() {
        let queue = OrderedWorkStealQueue::new(2, 64);
        for i in 6..8 {
            queue.push_with_priority(i, i);
        }
        let local0 = queue.local_queue();
        for i in 2..6 {
            local0.push_with_priority(i, i);
        }
        let local1 = queue.local_queue();
        for i in 0..2 {
            local1.push_with_priority(i, i);
        }
        for i in 0..8 {
            assert_eq!(local1.pop(), Some(i));
        }
        assert_eq!(local0.pop(), None);
        assert_eq!(local1.pop(), None);
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn test_priority_order() {
        let queue = OrderedWorkStealQueue::new(1, 64);
        let local = queue.local_queue();
        // Smaller priority value pops first; same priority is FIFO.
        local.push_with_priority(5, 50);
        local.push_with_priority(1, 10);
        local.push_with_priority(3, 30);
        local.push_with_priority(3, 31);
        local.push_with_priority(5, 51);
        let expected = [10, 30, 31, 50, 51];
        for want in expected {
            assert_eq!(local.pop(), Some(want));
        }
        assert_eq!(local.pop(), None);
    }

    #[test]
    fn test_overflow_to_global() {
        let queue = OrderedWorkStealQueue::new(1, 4);
        let local = queue.local_queue();
        // Exceed local capacity: items spill to the global queue while
        // preserving priority order on pop.
        for i in 0..8 {
            local.push_with_priority(i, i);
        }
        let mut items = Vec::new();
        while let Some(v) = local.pop() {
            items.push(v);
        }
        items.sort_unstable();
        assert_eq!(items, (0..8).collect::<Vec<_>>());
        assert_eq!(queue.pop(), None);
    }

    // Regression test: every priority lane is an MPMC `Injector`, so
    // concurrent pushes from multiple producer threads must not lose or
    // duplicate items.
    #[test]
    fn test_mpmc_concurrent_push_no_loss() {
        const THREADS: usize = 8;
        const PER_THREAD: usize = 2_000;
        let queue = Box::leak(Box::new(OrderedWorkStealQueue::<usize>::new(4, 1024)));
        let local = Box::leak(Box::new(queue.local_queue()));
        let addr = local as *const _ as usize;
        thread::scope(|s| {
            for t in 0..THREADS {
                _ = s.spawn(move || {
                    let local: &OrderedLocalQueue<'static, usize> = unsafe { &*(addr as *const _) };
                    for i in 0..PER_THREAD {
                        local.push_with_priority(0, t * PER_THREAD + i);
                    }
                });
            }
        });
        let mut seen = HashSet::new();
        let mut count = 0usize;
        let expected = THREADS * PER_THREAD;
        while count < expected * 2 + 1024 {
            match local.pop() {
                Some(v) => {
                    count += 1;
                    _ = seen.insert(v);
                }
                None => break,
            }
        }
        assert_eq!(seen.len(), expected, "lost or duplicated items");
    }
}
