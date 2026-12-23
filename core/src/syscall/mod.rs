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

/// Whether the running coroutine is already inside an active syscall dispatch
/// frame, i.e. a hooked syscall is being issued from within OC internals
/// while the outer dispatch is still on the stack.
pub(crate) fn is_reentrant() -> bool {
    dispatch_depth() > 0
}

/// Whether a syscall should skip the facade layer and completion IO layers
/// (`io_uring`/IOCP) and continue through NIO -> Raw.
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
}

/// Marks the dynamic extent of a syscall dispatch on the running coroutine.
/// While the guard is alive, hooked calls made by OC internals (e.g. logging
/// writes) make `is_reentrant()` return true and skip re-entering dispatch.
/// Outside a coroutine the guard is a no-op.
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

/// Syscalls that never suspend and need no `NIO`/`IO_URING` emulation layers
/// generated for them: `Facade -> Raw` only (the two-name `impl_syscall!`
/// arm). Despite the name the macro accepts middle layers — each middle is
/// either a short layer-macro call `impl_nio_read!(NioXSyscall)` /
/// `impl_io_uring!(IoXSyscall)` (expanded here with the trait name and
/// signature) or a bare ident naming a hand-written layer impl
/// (`NioCloseSyscall`). Middle names feed the `impl_syscall!` chain in
/// declaration order: none -> `Facade -> Raw`, one -> `Facade -> Middle ->
/// Raw`, two -> `Facade -> Io -> Nio -> Raw`.
#[allow(unused_macros, unused_macro_rules)]
macro_rules! impl_unpreemptive_syscall {
    // The parameter list is captured as a single `tt` group so it can be
    // re-emitted inside the middle-layer repetition below (a repeated
    // `$arg:ident : $arg_type:ty` list cannot nest inside it). Downstream
    // macros (`impl_trait!`/`impl_syscall!`/`impl_facade!`/`impl_raw!`/layer
    // macros) see through the group and re-parse it.
    (
        $trait_name:ident, $facade:ident, $($rest:tt)*
    ) => {
        impl_unpreemptive_syscall!(@munch [] [] $trait_name $facade $($rest)*);
    };
    // Tail: the remaining input is `Raw , signature` — emit the definition.
    // The `-> !` arm must precede the generic one: `!` parses as a `ty`, but a
    // `ty` fragment is opaque to downstream matchers, so `impl_facade!`'s
    // diverging arm only matches when `!` is re-emitted as a literal token.
    (
        @munch [$($chain:ident)*] [$( ( $gen:ident , $name:ident ) )*]
        $trait_name:ident $facade:ident
        $raw:ident , $syscall:ident $params:tt -> !
    ) => {
        impl_trait!($trait_name, $syscall $params -> !);

        impl_syscall!($facade $(, $chain)* , $raw, $syscall $params -> !);

        impl_facade!($facade, $trait_name, $syscall $params -> !);

        $( $gen ! ( $name , $trait_name , $syscall $params -> ! ) ; )*

        impl_raw!($raw, $trait_name, $syscall $params -> !);
    };
    (
        @munch [$($chain:ident)*] [$( ( $gen:ident , $name:ident ) )*]
        $trait_name:ident $facade:ident
        $raw:ident , $syscall:ident $params:tt -> $ret:ty
    ) => {
        impl_trait!($trait_name, $syscall $params -> $ret);

        impl_syscall!($facade $(, $chain)* , $raw, $syscall $params -> $ret);

        impl_facade!($facade, $trait_name, $syscall $params -> $ret);

        $( $gen ! ( $name , $trait_name , $syscall $params -> $ret ) ; )*

        impl_raw!($raw, $trait_name, $syscall $params -> $ret);
    };
    // Middle layer generated by a layer macro: `impl_nio_read!(Name) ,`
    (
        @munch [$($chain:ident)*] [$($specs:tt)*]
        $trait_name:ident $facade:ident
        $gen:ident ! ( $name:ident ) , $($rest:tt)*
    ) => {
        impl_unpreemptive_syscall!(@munch
            [ $($chain)* $name ]
            [ $($specs)* ( $gen , $name ) ]
            $trait_name $facade $($rest)*
        );
    };
    // Middle layer with a hand-written impl: `Name ,`
    (
        @munch [$($chain:ident)*] [$($specs:tt)*]
        $trait_name:ident $facade:ident
        $name:ident , $($rest:tt)*
    ) => {
        impl_unpreemptive_syscall!(@munch
            [ $($chain)* $name ] [ $($specs)* ]
            $trait_name $facade $($rest)*
        );
    };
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

pub use unwind::*;
mod unwind;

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
