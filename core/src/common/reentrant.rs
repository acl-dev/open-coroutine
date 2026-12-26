//! Generic reentrancy guard shared by syscall dispatch and the event bus.
//!
//! Depth is tracked per coroutine when running inside one (so a suspended
//! coroutine's guard does not affect other coroutines on the same thread), and
//! falls back to per-thread storage for calls made outside a coroutine (e.g.
//! scheduler-driven event publication).
//!
//! Each subsystem passes its own static key, so independent guards (syscall
//! dispatch vs. event publishing) do not interfere with each other.

use crate::scheduler::SchedulableCoroutine;
use std::cell::Cell;

thread_local! {
    static THREAD_DEPTHS: std::cell::RefCell<Vec<(&'static str, u32)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn thread_depth(key: &'static str) -> u32 {
    THREAD_DEPTHS.with(|depths| {
        depths
            .borrow()
            .iter()
            .find(|(stored, _)| *stored == key)
            .map_or(0, |(_, depth)| *depth)
    })
}

fn increment_thread_depth(key: &'static str) {
    THREAD_DEPTHS.with(|depths| {
        let mut depths = depths.borrow_mut();
        if let Some((_, depth)) = depths.iter_mut().find(|(stored, _)| *stored == key) {
            *depth = depth.saturating_add(1);
        } else {
            depths.push((key, 1));
        }
    });
}

fn decrement_thread_depth(key: &'static str) {
    THREAD_DEPTHS.with(|depths| {
        let mut depths = depths.borrow_mut();
        if let Some(index) = depths.iter().position(|(stored, _)| *stored == key) {
            let remaining = depths
                .get(index)
                .map_or(0, |(_, depth)| depth.saturating_sub(1));
            if remaining == 0 {
                _ = depths.swap_remove(index);
            } else if let Some((_, depth)) = depths.get_mut(index) {
                *depth = remaining;
            }
        }
    });
}

/// Current reentrancy depth for `key` in the active execution context.
#[must_use]
pub(crate) fn depth(key: &'static str) -> u32 {
    let coroutine_depth = SchedulableCoroutine::current()
        .and_then(|co| co.get::<Cell<u32>>(key))
        .map_or(0, Cell::get);
    coroutine_depth.saturating_add(thread_depth(key))
}

/// Whether `key` is already active in the current execution context.
#[must_use]
pub(crate) fn is_reentrant(key: &'static str) -> bool {
    depth(key) > 0
}

/// Marks a dynamic extent as reentrant for `key` until dropped.
#[must_use]
pub(crate) struct ReentrantGuard {
    key: &'static str,
    scope: ReentrantScope,
}

#[derive(Copy, Clone)]
enum ReentrantScope {
    Thread,
    Coroutine,
}

impl ReentrantGuard {
    pub(crate) fn new(key: &'static str) -> Self {
        if let Some(co) = SchedulableCoroutine::current() {
            if co.get::<Cell<u32>>(key).is_none() {
                _ = co.put(key, Cell::new(0u32));
            }
            if let Some(depth) = co.get::<Cell<u32>>(key) {
                depth.set(depth.get().saturating_add(1));
                return Self {
                    key,
                    scope: ReentrantScope::Coroutine,
                };
            }
        }
        increment_thread_depth(key);
        Self {
            key,
            scope: ReentrantScope::Thread,
        }
    }

    /// Enters a reentrant scope unless `key` is already active.
    pub(crate) fn try_new(key: &'static str) -> Option<Self> {
        if is_reentrant(key) {
            None
        } else {
            Some(Self::new(key))
        }
    }
}

impl Drop for ReentrantGuard {
    fn drop(&mut self) {
        match self.scope {
            ReentrantScope::Coroutine => {
                if let Some(co) = SchedulableCoroutine::current()
                    && let Some(depth) = co.get::<Cell<u32>>(self.key)
                {
                    depth.set(depth.get().saturating_sub(1));
                }
            }
            ReentrantScope::Thread => decrement_thread_depth(self.key),
        }
    }
}
