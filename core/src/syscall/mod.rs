use crate::common::beans::BeanFactory;
use crate::common::constants::CONFIG_BEAN;
use crate::config::Config;
use crate::scheduler::SchedulableCoroutine;
use std::cell::Cell;

const SYSCALL_DEPTH_KEY: &str = "open_coroutine_syscall_depth";

thread_local! {
    static THREAD_DISPATCH_DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// Returns how many syscall dispatches are currently active on the current
/// execution context: the running coroutine when there is one, otherwise the
/// current OS thread.
fn dispatch_depth() -> u32 {
    if let Some(co) = SchedulableCoroutine::current() {
        co.get::<Cell<u32>>(SYSCALL_DEPTH_KEY).map_or(0, Cell::get)
    } else {
        THREAD_DISPATCH_DEPTH.with(Cell::get)
    }
}

/// Whether a syscall entering the facade layer should be dispatched to the
/// coroutine scheduler or bypass straight to the real entry point.
///
/// The `Config::hook` force-dispatch flag is read from the globally unique
/// `Config` bean registered by `EventLoops::init`; the hook detours no
/// longer evaluate the dispatch decision themselves. `peek_bean` is used
/// because this runs inside the hooked-syscall path: initializing the bean
/// factory here would re-enter hooked syscalls (`read` via
/// `available_parallelism`) and deadlock.
pub(crate) fn should_dispatch() -> bool {
    (BeanFactory::peek_bean::<Config>(CONFIG_BEAN).is_some_and(Config::hook)
        || SchedulableCoroutine::current().is_some()
        || cfg!(feature = "ci"))
        && dispatch_depth() == 0
}

/// Marks the dynamic extent of a syscall dispatch on the current coroutine
/// (or OS thread for non-coroutine dispatch). While the guard is alive, hooked
/// calls made by OC internals (e.g. logging writes) fail `should_dispatch()`
/// and are routed to the real entry point.
pub(crate) struct ReentrantGuard {
    scope: ReentrantScope,
}

#[derive(Copy, Clone)]
enum ReentrantScope {
    None,
    Coroutine,
    Thread,
}

impl ReentrantGuard {
    pub(crate) fn new() -> Self {
        if let Some(co) = SchedulableCoroutine::current() {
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
        } else {
            THREAD_DISPATCH_DEPTH.with(|depth| depth.set(depth.get().saturating_add(1)));
            Self {
                scope: ReentrantScope::Thread,
            }
        }
    }
}

impl Drop for ReentrantGuard {
    fn drop(&mut self) {
        match self.scope {
            ReentrantScope::None => {}
            ReentrantScope::Coroutine => {
                if let Some(co) = SchedulableCoroutine::current()
                    && let Some(depth) = co.get::<Cell<u32>>(SYSCALL_DEPTH_KEY)
                {
                    depth.set(depth.get().saturating_sub(1));
                }
            }
            ReentrantScope::Thread => {
                THREAD_DISPATCH_DEPTH.with(|depth| depth.set(depth.get().saturating_sub(1)));
            }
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
    fn test_dispatch_guard_tracks_depth_per_thread() {
        assert_eq!(dispatch_depth(), 0);
        let outer = ReentrantGuard::new();
        assert_eq!(dispatch_depth(), 1);
        {
            let _guard = ReentrantGuard::new();
            assert_eq!(dispatch_depth(), 2);
        }
        assert_eq!(dispatch_depth(), 1);
        drop(outer);
        assert_eq!(dispatch_depth(), 0);
    }
}
