use crate::co_pool::CoroutinePool;
use crate::common::constants::{CURRENT_COROUTINE_POOL_KEY, CoroutineState, OWNER_CTX_KEY};
use crate::coroutine::listener::Listener;
use crate::coroutine::local::CoroutineLocal;
use crate::scheduler::SchedulableCoroutineState;

#[repr(C)]
#[derive(Debug, Default)]
pub(crate) struct CoroutineCreator {}

impl Listener<(), Option<usize>> for CoroutineCreator {
    fn on_state_changed(
        &self,
        local: &CoroutineLocal,
        _: SchedulableCoroutineState,
        new_state: SchedulableCoroutineState,
    ) {
        // The scheduler injects the executing pool into the coroutine local
        // before every resume, and the owner pool is stored at submit time;
        // both references stay live for the synchronous dispatch (the owner
        // keeps `running > 0` until this coroutine's terminal transition).
        let Some(owner) = local.get_ref::<CoroutinePool<'_>>(OWNER_CTX_KEY) else {
            return;
        };
        let current = local.get_ref::<CoroutinePool<'_>>(CURRENT_COROUTINE_POOL_KEY);
        match new_state {
            CoroutineState::Suspend((), _) | CoroutineState::Syscall((), _, _) => {
                let Some(pool) = current else {
                    return;
                };
                _ = pool.try_grow();
            }
            CoroutineState::Complete(_) | CoroutineState::Canceled | CoroutineState::Error(_) => {
                owner.decrement_running();
                _ = local.remove_ref::<CoroutinePool<'_>>(OWNER_CTX_KEY);
                if !matches!(new_state, CoroutineState::Complete(_))
                    && let Some(pool) = current
                {
                    _ = pool.try_grow();
                }
            }
            _ => {}
        }
    }
}
