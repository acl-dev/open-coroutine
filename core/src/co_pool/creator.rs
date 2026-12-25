use crate::co_pool::CoroutinePool;
use crate::common::constants::{CURRENT_COROUTINE_POOL_KEY, OWNER_CTX_KEY};
use crate::common::event::{Event, EventKind, Subscriber};

#[repr(C)]
#[derive(Debug, Default)]
pub(crate) struct CoroutineCreator {}

impl Subscriber for CoroutineCreator {
    fn on_event(&self, event: &Event<'_, '_>) {
        let Some(owner_ptr) = event.local.get_ptr(OWNER_CTX_KEY) else {
            return;
        };
        let current = event.local.get_ptr(CURRENT_COROUTINE_POOL_KEY);
        match event.kind {
            EventKind::SUSPEND | EventKind::SYSCALL => {
                let Some(ptr) = current else {
                    return;
                };
                // SAFETY: the scheduler injects the executing pool pointer
                // into the coroutine local before resuming it and restores it
                // on every resume; it is live for the synchronous dispatch.
                let pool = unsafe { &*ptr.cast::<CoroutinePool>() };
                _ = pool.try_grow();
            }
            EventKind::COMPLETE | EventKind::CANCELED | EventKind::ERROR => {
                // SAFETY: the owner pool incremented `running` when it
                // submitted this coroutine and keeps itself alive until the
                // coroutine completes and decrements it.
                let owner = unsafe { &*owner_ptr.cast::<CoroutinePool>() };
                owner.decrement_running();
                _ = event.local.remove_ptr(OWNER_CTX_KEY);
                if event.kind != EventKind::COMPLETE
                    && let Some(ptr) = current
                {
                    // SAFETY: same as the SUSPEND/SYSCALL arm.
                    let pool = unsafe { &*ptr.cast::<CoroutinePool>() };
                    _ = pool.try_grow();
                }
            }
            _ => {}
        }
    }
}
