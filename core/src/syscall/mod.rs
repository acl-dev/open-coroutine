use crate::scheduler::SchedulableCoroutine;
use std::cell::Cell;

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

const SYSCALL_DEPTH_KEY: &str = "open_coroutine_syscall_depth";

/// Returns how many syscall dispatches are currently active on the running
/// coroutine. The hook layer uses this to send re-entered calls straight to
/// the real syscall entry point instead of dispatching again.
#[must_use]
pub fn dispatch_depth() -> u32 {
    SchedulableCoroutine::current()
        .and_then(|co| co.get::<Cell<u32>>(SYSCALL_DEPTH_KEY))
        .map_or(0, Cell::get)
}

/// Whether an intercepted syscall entry should enter the dispatch chain.
/// Non-coroutine callers and calls re-entered while a dispatch is already
/// active on this coroutine go straight to the real entry point.
pub(crate) fn should_dispatch() -> bool {
    (SchedulableCoroutine::current().is_some() || cfg!(feature = "ci")) && dispatch_depth() == 0
}

/// Marks the dynamic extent of a syscall dispatch on the current coroutine.
/// While the guard is alive, hooked calls made by OC internals (e.g. logging
/// writes) are routed to the real syscall by the hook layer.
pub(crate) struct DispatchGuard {
    counted: bool,
}

impl DispatchGuard {
    pub(crate) fn new() -> Self {
        let mut guard = Self { counted: false };
        if let Some(co) = SchedulableCoroutine::current() {
            if co.get::<Cell<u32>>(SYSCALL_DEPTH_KEY).is_none() {
                _ = co.put(SYSCALL_DEPTH_KEY, Cell::new(0u32));
            }
            if let Some(depth) = co.get::<Cell<u32>>(SYSCALL_DEPTH_KEY) {
                depth.set(depth.get().saturating_add(1));
                guard.counted = true;
            }
        }
        guard
    }
}

impl Drop for DispatchGuard {
    fn drop(&mut self) {
        if !self.counted {
            return;
        }
        if let Some(co) = SchedulableCoroutine::current()
            && let Some(depth) = co.get::<Cell<u32>>(SYSCALL_DEPTH_KEY)
        {
            depth.set(depth.get().saturating_sub(1));
        }
    }
}
