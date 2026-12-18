use crossbeam_deque::{Injector, Steal};
use crossbeam_queue::ArrayQueue;
use rand::RngExt;
use std::fmt::Debug;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

/// Work stealing global queue, shared by multiple threads.
#[repr(C)]
#[derive(Debug)]
pub struct WorkStealQueue<T: Debug> {
    shared_queue: Injector<T>,
    /// Number of pending tasks in the global queue. This helps prevent
    /// unnecessary locking in the hot path.
    len: AtomicUsize,
    local_capacity: usize,
    /// Per-consumer local queues: bounded MPMC, safe to push from any
    /// thread, popped by the owning consumer and stealable by siblings.
    locals: Vec<ArrayQueue<T>>,
    index: AtomicUsize,
}

impl<T: Debug> Drop for WorkStealQueue<T> {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            for local in &self.locals {
                assert!(local.pop().is_none(), "local queue not empty");
            }
            assert!(self.pop().is_none(), "global queue not empty");
        }
    }
}

impl<T: Debug> WorkStealQueue<T> {
    /// Create a new `WorkStealQueue` instance.
    #[must_use]
    pub fn new(local_queues_size: usize, local_capacity: usize) -> Self {
        WorkStealQueue {
            shared_queue: Injector::new(),
            len: AtomicUsize::new(0),
            local_capacity,
            locals: (0..local_queues_size)
                .map(|_| ArrayQueue::new(local_capacity))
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
    pub fn push(&self, item: T) {
        self.shared_queue.push(item);
        _ = self.len.fetch_add(1, Ordering::AcqRel);
    }

    /// Pop an element from the global queue.
    pub fn pop(&self) -> Option<T> {
        // Fast path, if len == 0, then there are no values
        if self.is_empty() {
            return None;
        }
        loop {
            match self.shared_queue.steal() {
                Steal::Success(item) => {
                    // Decrement the count.
                    _ = self.len.fetch_sub(1, Ordering::AcqRel);
                    return Some(item);
                }
                Steal::Retry => {}
                Steal::Empty => return None,
            }
        }
    }

    /// Get a local queue handle. Calls round-robin over the local queues,
    /// so handles may share a queue once `local_queues_size` is exceeded.
    pub fn local_queue(&self) -> LocalQueue<'_, T> {
        let index = self.index.fetch_add(1, Ordering::Relaxed) % self.locals.len();
        LocalQueue::new(self, index)
    }
}

impl<T: Debug> Default for WorkStealQueue<T> {
    fn default() -> Self {
        Self::new(num_cpus::get(), 256)
    }
}

/// The work stealing local queue handle.
///
/// `push` may be called from any thread (the local queue is MPMC), while
/// `pop` and stealing are intended for the owning consumer thread.
#[repr(C)]
#[derive(Debug)]
pub struct LocalQueue<'l, T: Debug> {
    /// Used to schedule bookkeeping tasks every so often.
    tick: AtomicU32,
    shared: &'l WorkStealQueue<T>,
    stealing: AtomicBool,
    /// Index of this handle's local queue inside `shared.locals`.
    slot: usize,
}

impl<T: Debug> Drop for LocalQueue<'_, T> {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            assert!(self.local().is_empty(), "local queue not empty");
        }
    }
}

impl<'l, T: Debug> LocalQueue<'l, T> {
    fn new(shared: &'l WorkStealQueue<T>, slot: usize) -> Self {
        LocalQueue {
            tick: AtomicU32::new(0),
            shared,
            stealing: AtomicBool::new(false),
            slot,
        }
    }

    fn local(&self) -> &ArrayQueue<T> {
        &self.shared.locals[self.slot]
    }

    /// Returns `true` if the local queue is empty.
    pub fn is_empty(&self) -> bool {
        self.local().is_empty()
    }

    /// Returns `true` if the local queue is full.
    ///
    /// # Examples
    ///
    /// ```
    /// use open_coroutine_core::common::work_steal::WorkStealQueue;
    ///
    /// let queue = WorkStealQueue::new(1, 2);
    /// let local = queue.local_queue();
    /// assert!(local.is_empty());
    /// for i in 0..2 {
    ///     local.push(i);
    /// }
    /// assert!(local.is_full());
    /// assert_eq!(local.pop(), Some(0));
    /// assert_eq!(local.len(), 1);
    /// assert_eq!(local.pop(), Some(1));
    /// assert_eq!(local.pop(), None);
    /// assert!(local.is_empty());
    /// ```
    pub fn is_full(&self) -> bool {
        self.local().is_full()
    }

    fn max_steal(&self) -> usize {
        self.shared
            .local_capacity
            .saturating_add(1)
            .saturating_div(2)
            .saturating_sub(self.len())
    }

    fn can_steal(&self) -> bool {
        self.len()
            < self
                .shared
                .local_capacity
                .saturating_add(1)
                .saturating_div(2)
    }

    /// Returns the number of elements in the local queue (approximate under
    /// concurrency).
    pub fn len(&self) -> usize {
        self.local().len()
    }

    fn try_lock(&self) -> bool {
        self.stealing
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
    }

    fn release_lock(&self) {
        self.stealing.store(false, Ordering::Release);
    }

    /// Push an element to the local queue. This is safe to call from any
    /// thread.
    ///
    /// If the local queue is full, first move up to half of its items to the
    /// global queue, then retry; if it is still full the item goes directly
    /// to the global queue.
    ///
    /// # Examples
    ///
    /// ```
    /// use open_coroutine_core::common::work_steal::WorkStealQueue;
    ///
    /// let queue = WorkStealQueue::new(1, 4);
    /// let local = queue.local_queue();
    /// for i in 0..8 {
    ///     local.push(i);
    /// }
    /// let mut items: Vec<_> = (0..8).map(|_| local.pop()).collect();
    /// items.retain(Option::is_some);
    /// assert_eq!(items.len(), 8);
    /// ```
    pub fn push(&self, item: T) {
        match self.local().push(item) {
            Ok(()) => {}
            Err(item) => self.push_to_global(item),
        }
    }

    fn push_to_global(&self, item: T) {
        // Move up to half of the local items to the global queue.
        let count = self.len() / 2;
        let mut moved = 0;
        while moved < count {
            let Some(val) = self.local().pop() else {
                break;
            };
            self.shared.push(val);
            moved += 1;
        }
        // Retry the local push; if it still fails, go to the global queue.
        match self.local().push(item) {
            Ok(()) => {}
            Err(item) => self.shared.push(item),
        }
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

    /// Pop an element: every 61st call checks the global queue first, then
    /// the local queue, then steals from sibling slots, and finally falls
    /// back to the global queue.
    ///
    /// # Examples
    ///
    /// ```
    /// use open_coroutine_core::common::work_steal::WorkStealQueue;
    ///
    /// let queue = WorkStealQueue::new(1, 32);
    /// for i in 0..4 {
    ///     queue.push(i);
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
    /// use open_coroutine_core::common::work_steal::WorkStealQueue;
    ///
    /// let queue = WorkStealQueue::new(2, 64);
    /// let local0 = queue.local_queue();
    /// local0.push(2);
    /// local0.push(3);
    /// local0.push(4);
    /// local0.push(5);
    /// assert_eq!(local0.len(), 4);
    /// let local1 = queue.local_queue();
    /// local1.push(0);
    /// local1.push(1);
    /// assert_eq!(local1.len(), 2);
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
                    while moved < want {
                        let Some(item) = locals[victim].pop() else {
                            break;
                        };
                        //本地队列被并发push占满时直接进全局
                        match self.local().push(item) {
                            Ok(()) => {}
                            Err(item) => self.shared.push(item),
                        }
                        moved += 1;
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
        //从本地队列弹出元素
        self.local().pop()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::thread;

    #[test]
    fn test_work_steal_queue() {
        let queue = WorkStealQueue::new(2, 64);
        queue.push(6);
        queue.push(7);

        let local0 = queue.local_queue();
        local0.push(2);
        local0.push(3);
        local0.push(4);
        local0.push(5);

        let local1 = queue.local_queue();
        local1.push(0);
        local1.push(1);
        for i in 0..8 {
            assert_eq!(local1.pop(), Some(i));
        }
        assert_eq!(local0.pop(), None);
        assert_eq!(local1.pop(), None);
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn test_local_queue_round_robin() {
        let queue = WorkStealQueue::<i32>::new(2, 8);
        // Handles round-robin over the local queues and may share one once
        // the count exceeds the number of queues.
        let handles: Vec<_> = (0..4).map(|_| queue.local_queue()).collect();
        handles[0].push(0);
        handles[2].push(1);
        // handles[0] and handles[2] share local queue 0.
        assert_eq!(handles[0].pop(), Some(0));
        assert_eq!(handles[2].pop(), Some(1));
    }

    // Regression test: the local queue is MPMC, so concurrent pushes from
    // multiple producer threads must not lose or duplicate items.
    #[test]
    fn test_mpmc_concurrent_push_no_loss() {
        const THREADS: usize = 8;
        const PER_THREAD: usize = 2_000;
        let queue = Box::leak(Box::new(WorkStealQueue::<usize>::new(4, 1024)));
        let local = Box::leak(Box::new(queue.local_queue()));
        let addr = local as *const _ as usize;
        thread::scope(|s| {
            for t in 0..THREADS {
                _ = s.spawn(move || {
                    let local: &LocalQueue<'static, usize> = unsafe { &*(addr as *const _) };
                    for i in 0..PER_THREAD {
                        local.push(t * PER_THREAD + i);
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
