use crate::catch;
use crate::common::ordered_work_steal::Ordered;
use std::ffi::c_longlong;
use std::hash::{DefaultHasher, Hash, Hasher};

/// 做C兼容时会用到
pub type UserTaskFunc = extern "C-unwind" fn(usize) -> usize;

/// The task impls.
#[repr(C)]
#[derive(educe::Educe)]
#[educe(Debug)]
pub struct Task<'t> {
    id: u64,
    owner_name: String,
    name: String,
    #[educe(Debug(ignore))]
    func: Box<dyn FnOnce(Option<usize>) -> Option<usize> + 't>,
    param: Option<usize>,
    priority: Option<c_longlong>,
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
            owner_name: String::new(),
            name,
            func: Box::new(func),
            param,
            priority,
        }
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

    pub(crate) fn set_owner_name(&mut self, owner_name: &str) {
        owner_name.clone_into(&mut self.owner_name);
    }

    pub(crate) fn owner_name(&self) -> &str {
        &self.owner_name
    }

    /// execute the task
    ///
    /// # Errors
    /// if an exception occurred while executing this task.
    pub fn run(self) -> (String, Result<Option<usize>, &'static str>) {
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
