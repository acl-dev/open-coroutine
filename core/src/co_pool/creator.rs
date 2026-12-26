use crate::co_pool::CoroutinePool;
use crate::common::constants::CoroutineState;
use crate::common::event_bus::{EventFilter, EventSubscriber};
use crate::coroutine::event::CoroutineStateChanged;
use std::sync::atomic::Ordering;

#[repr(C)]
#[derive(Debug, Default)]
pub(crate) struct CoroutineCreatorFilter;

impl EventFilter<CoroutineStateChanged<(), Option<usize>>> for CoroutineCreatorFilter {
    fn matches(&self, event: &CoroutineStateChanged<(), Option<usize>>) -> bool {
        matches!(
            event.new_state,
            CoroutineState::Suspend((), _)
                | CoroutineState::Syscall((), _, _)
                | CoroutineState::Complete(_)
                | CoroutineState::Canceled
                | CoroutineState::Error(_)
        )
    }
}

#[repr(C)]
#[derive(Debug, Default)]
pub(crate) struct CoroutineCreator {}

impl EventSubscriber<CoroutineStateChanged<(), Option<usize>>> for CoroutineCreator {
    fn on_event(&self, event: &CoroutineStateChanged<(), Option<usize>>) {
        match event.new_state {
            CoroutineState::Suspend((), _) | CoroutineState::Syscall((), _, _) => {
                if let Some(pool) = CoroutinePool::current() {
                    _ = pool.try_grow();
                }
            }
            CoroutineState::Complete(_) => {
                if let Some(pool) = CoroutinePool::current() {
                    //worker协程正常退出
                    pool.running
                        .store(pool.get_running_size().saturating_sub(1), Ordering::Release);
                }
            }
            CoroutineState::Canceled | CoroutineState::Error(_) => {
                if let Some(pool) = CoroutinePool::current() {
                    //worker协程异常退出，需要先回收再创建
                    pool.running
                        .store(pool.get_running_size().saturating_sub(1), Ordering::Release);
                    _ = pool.try_grow();
                }
            }
            _ => {}
        }
    }
}
