use crate::common::beans::BeanFactory;
use crate::common::constants::CONFIG_BEAN;
use crate::config::Config;
use crate::scheduler::SchedulableCoroutine;
use std::cell::Cell;

const SYSCALL_DEPTH_KEY: &str = "open_coroutine_syscall_depth";

/// Returns how many syscall dispatches are currently active on the running
/// coroutine. Dispatch only happens inside coroutines, so the depth is
/// always 0 on plain threads.
fn dispatch_depth() -> u32 {
    SchedulableCoroutine::current()
        .and_then(|co| co.get::<Cell<u32>>(SYSCALL_DEPTH_KEY))
        .map_or(0, Cell::get)
}

/// Whether a syscall entering the facade layer should bypass the coroutine
/// dispatch chain and go straight to the real entry point.
///
/// Dispatch only happens for coroutine callers: the hook detours intercept
/// every thread's calls, but OC runtime internals, foreign threads and
/// nested dispatch frames must reach the real entry point — routing them
/// through `EventLoops::wait_event` would hijack event loops they don't
/// own. `Config::hook == false` disables dispatching entirely.
///
/// The `Config::hook` flag is read from the globally unique `Config` bean
/// registered by `EventLoops::init`; the hook detours no longer evaluate
/// the dispatch decision themselves. `peek_bean` is used because this runs
/// inside the hooked-syscall path: initializing the bean factory here would
/// re-enter hooked syscalls (`read` via `available_parallelism`) and
/// deadlock.
pub(crate) fn is_bypass() -> bool {
    !BeanFactory::peek_bean::<Config>(CONFIG_BEAN).is_some_and(Config::hook)
        || SchedulableCoroutine::current().is_none()
        || dispatch_depth() > 0
}

/// Marks the dynamic extent of a syscall dispatch on the running coroutine.
/// While the guard is alive, hooked calls made by OC internals (e.g. logging
/// writes) make `is_bypass()` return true and are routed to the real
/// entry point. Outside a coroutine the guard is a no-op.
pub(crate) struct ReentrantGuard {
    scope: ReentrantScope,
}

#[derive(Copy, Clone)]
enum ReentrantScope {
    None,
    Coroutine,
}

impl ReentrantGuard {
    pub(crate) fn new() -> Self {
        let Some(co) = SchedulableCoroutine::current() else {
            return Self {
                scope: ReentrantScope::None,
            };
        };
        if co.get::<Cell<u32>>(SYSCALL_DEPTH_KEY).is_none() {
            _ = co.put(SYSCALL_DEPTH_KEY, Cell::new(0u32));
        }
        if let Some(depth) = co.get::<Cell<u32>>(SYSCALL_DEPTH_KEY) {
            depth.set(depth.get().saturating_add(1));
            return Self {
                scope: ReentrantScope::Coroutine,
            };
        }
        Self {
            scope: ReentrantScope::None,
        }
    }
}

impl Drop for ReentrantGuard {
    fn drop(&mut self) {
        if matches!(self.scope, ReentrantScope::Coroutine)
            && let Some(co) = SchedulableCoroutine::current()
            && let Some(depth) = co.get::<Cell<u32>>(SYSCALL_DEPTH_KEY)
        {
            depth.set(depth.get().saturating_sub(1));
        }
    }
}

macro_rules! syscall_mod {
    ($($mod_name: ident);*$(;)?) => {
        $(
            pub use $mod_name::$mod_name;
            mod $mod_name;
        )*
    }
}

#[cfg(unix)]
pub use unix::*;

#[cfg(unix)]
mod unix;

#[cfg(windows)]
pub use windows::*;

#[allow(non_snake_case)]
#[cfg(windows)]
mod windows;

#[cfg(test)]
mod tests {
    use super::{ReentrantGuard, dispatch_depth};

    #[test]
    fn test_dispatch_depth_is_zero_outside_coroutine() {
        // Dispatch only happens inside coroutines; on a plain thread the depth
        // counter stays 0 and the guard is a no-op.
        assert_eq!(dispatch_depth(), 0);
        let _guard = ReentrantGuard::new();
        assert_eq!(dispatch_depth(), 0);
    }
}
