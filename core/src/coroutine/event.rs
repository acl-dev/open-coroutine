//! Events published by coroutines on the generic event bus.

use crate::common::constants::CoroutineState;
use crate::coroutine::local::CoroutineLocal;
use std::fmt::Debug;
use std::sync::Arc;

/// Published once after a coroutine commits a state transition.
#[derive(Debug, Clone)]
pub struct CoroutineStateChanged<Yield, Return> {
    /// Id of the coroutine whose state changed.
    pub coroutine_id: u64,
    /// Coroutine-local storage shared with the coroutine.
    pub local: Arc<CoroutineLocal>,
    /// State before the transition.
    pub old_state: CoroutineState<Yield, Return>,
    /// State after the transition (includes completion results and error messages).
    pub new_state: CoroutineState<Yield, Return>,
}
