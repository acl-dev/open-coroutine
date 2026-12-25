use crate::co_pool::CoroutinePool;
use crate::common::event::{Event, EventKind, Subscriber};

#[repr(C)]
#[derive(Debug, Default)]
pub(crate) struct CoroutineCreator {}

impl Subscriber for CoroutineCreator {
    fn on_event(&self, event: &Event<'_, '_>) {
        let ctx = event.executor_ctx;
        if ctx.is_null() {
            return;
        }
        // SAFETY: only CoroutinePool registers this subscriber and sets
        // `executor_ctx` to its live `self` pointer for the synchronous
        // scheduling step on this single-threaded bus.
        let pool = unsafe { &*ctx.cast::<CoroutinePool>() };
        if event.kind == EventKind::SUSPEND || event.kind == EventKind::SYSCALL {
            _ = pool.try_grow();
        } else if event.kind == EventKind::COMPLETE {
            pool.decrement_running();
        } else if event.kind == EventKind::CANCELED || event.kind == EventKind::ERROR {
            pool.decrement_running();
            _ = pool.try_grow();
        }
    }
}
