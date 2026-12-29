use crate::catch;
use crate::common::ordered_work_steal::Ordered;
use dashmap::mapref::entry::Entry;
use dashmap::{DashMap, DashSet};
use std::ffi::c_longlong;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

/// 做C兼容时会用到
pub type UserTaskFunc = extern "system-unwind" fn(usize) -> usize;

/// Shared per-pool completion state referenced by both the owning pool and
/// every task it submits, so a stolen task still delivers its result and
/// wakeup to the owner even if the owner pool has already stopped or dropped.
#[derive(Debug, Default)]
pub(crate) struct TaskStore<'t> {
    stopped: AtomicBool,
    waits: DashMap<u64, Arc<(Mutex<bool>, Condvar)>>,
    results: DashMap<u64, Result<Option<usize>, &'t str>>,
    no_waits: DashSet<u64>,
}

impl<'t> TaskStore<'t> {
    pub(crate) fn try_take_result(&self, task_id: u64) -> Option<Result<Option<usize>, &'t str>> {
        self.results.remove(&task_id).map(|(_, r)| r)
    }

    pub(crate) fn clean_result(&self, task_id: u64) -> bool {
        if self.try_take_result(task_id).is_some() {
            return true;
        }
        _ = self.no_waits.insert(task_id);
        false
    }

    pub(crate) fn register_wait(&self, task_id: u64) -> Arc<(Mutex<bool>, Condvar)> {
        // entry() makes check-or-insert atomic: concurrent first waiters
        // share one arc instead of racing insert and panicking on the assert.
        self.waits
            .entry(task_id)
            .or_insert_with(|| Arc::new((Mutex::new(true), Condvar::new())))
            .clone()
    }

    pub(crate) fn notify(&self, task_id: u64) {
        if let Some((_, arc)) = self.waits.remove(&task_id) {
            let (lock, cvar) = &*arc;
            let mut pending = lock.lock().expect("notify task failed");
            *pending = false;
            cvar.notify_one();
        }
    }

    pub(crate) fn finish(&self, task_id: u64, result: Result<Option<usize>, &'t str>) {
        if self.no_waits.remove(&task_id).is_some() {
            return;
        }
        if self.stopped.load(Ordering::Acquire) {
            return;
        }
        // `stop_and_clean` may publish a stopped error after the load above;
        // leave that entry intact instead of panicking on a duplicate insert.
        match self.results.entry(task_id) {
            Entry::Vacant(entry) => {
                _ = entry.insert(result);
                self.notify(task_id);
            }
            Entry::Occupied(_) => {
                assert!(
                    self.stopped.load(Ordering::Acquire),
                    "The previous result was not retrieved in a timely manner"
                );
            }
        }
    }

    pub(crate) fn stop_and_clean(&self) {
        self.stopped.store(true, Ordering::Release);
        // collect keys first — notify() removes from `waits`, which deadlocks
        // against the live iterator (BUGS.md B22).
        let task_ids: Vec<u64> = self.waits.iter().map(|r| *r.key()).collect();
        for task_id in task_ids {
            _ = self
                .results
                .entry(task_id)
                .or_insert(Err("The coroutine pool has stopped"));
            self.notify(task_id);
        }
    }
}

/// The task impls.
#[repr(C)]
#[derive(educe::Educe)]
#[educe(Debug)]
pub struct Task<'t> {
    id: u64,
    name: String,
    #[educe(Debug(ignore))]
    func: Box<dyn FnOnce(Option<usize>) -> Option<usize> + 't>,
    param: Option<usize>,
    priority: Option<c_longlong>,
    #[educe(Debug(ignore))]
    owner: Option<Arc<TaskStore<'t>>>,
}

impl<'t> Task<'t> {
    /// Create a new `Task` instance.
    pub fn new(
        name: String,
        func: impl FnOnce(Option<usize>) -> Option<usize> + 't,
        param: Option<usize>,
        priority: Option<c_longlong>,
    ) -> Self {
        let mut hasher = DefaultHasher::new();
        name.hash(&mut hasher);
        let id = hasher.finish();
        Task {
            id,
            name,
            func: Box::new(func),
            param,
            priority,
            owner: None,
        }
    }

    pub(crate) fn set_owner_if_none(&mut self, owner: &Arc<TaskStore<'t>>) {
        _ = self.owner.get_or_insert_with(|| owner.clone());
    }

    pub(crate) fn take_owner(&mut self) -> Option<Arc<TaskStore<'t>>> {
        self.owner.take()
    }

    /// get the task name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// get the task id.
    #[must_use]
    pub fn id(&self) -> u64 {
        self.id
    }

    /// execute the task
    ///
    /// # Errors
    /// if an exception occurred while executing this task.
    pub fn run<'e>(self) -> (String, Result<Option<usize>, &'e str>) {
        (
            self.name.clone(),
            catch!(
                || (self.func)(self.param),
                format!("task {} failed without message", self.name),
                format!("task {}", self.name)
            ),
        )
    }
}

impl Ordered for Task<'_> {
    fn priority(&self) -> Option<c_longlong> {
        self.priority
    }
}

#[cfg(test)]
mod tests {
    use crate::co_pool::task::Task;

    #[test]
    fn test() {
        let task = Task::new(
            String::from("test"),
            |p| {
                println!("hello");
                p
            },
            None,
            None,
        );
        assert_eq!((String::from("test"), Ok(None)), task.run());
    }

    #[test]
    fn test_panic() {
        let task = Task::new(
            String::from("test"),
            |_| {
                panic!("test panic, just ignore it");
            },
            None,
            None,
        );
        assert_eq!(
            (String::from("test"), Err("test panic, just ignore it")),
            task.run()
        );
    }
}
