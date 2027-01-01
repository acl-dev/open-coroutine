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
        .and_then(|co| co.get_ref::<Cell<u32>>(SYSCALL_DEPTH_KEY))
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
        if co.get_ref::<Cell<u32>>(SYSCALL_DEPTH_KEY).is_none() {
            _ = co.put(SYSCALL_DEPTH_KEY, Cell::new(0u32));
        }
        if let Some(depth) = co.get_ref::<Cell<u32>>(SYSCALL_DEPTH_KEY) {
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
            && let Some(depth) = co.get_ref::<Cell<u32>>(SYSCALL_DEPTH_KEY)
        {
            depth.set(depth.get().saturating_sub(1));
        }
    }
}

/// Declares a syscall chain, its layer implementations and the public entry
/// point in one invocation.
///
/// Syntax:
///
/// ```ignore
/// impl_unpreemptive_syscall!(
///     TraitName,
///     Facade -> #[cfg(...)] Middle -> ... -> Raw
///     impl_facade!(Facade),
///     impl_layer!(Middle),
///     impl_raw!(Raw),
///     syscall(args...) -> Ret
/// );
/// ```
///
/// The arrow chain is the exact dispatch order (each layer may be gated with
/// `#[cfg(..)]`); the following comma-separated list pairs every chain node
/// with its implementation. A generator macro call `impl_xxx!(Node)` is
/// expanded with the trait and signature appended
/// (`impl_xxx!(Node, TraitName, syscall(...) -> Ret)`); a bare `Node` means
/// the implementation is hand-written in the surrounding module. The trait
/// itself and the dispatch entry point are always generated. The comma after
/// the arrow chain is optional.
#[allow(unused_macro_rules)]
macro_rules! impl_unpreemptive_syscall {
    // The parameter list is captured as a single `tt` group so it can be
    // re-emitted inside the middle-layer repetition below (a repeated
    // `$arg:ident : $arg_type:ty` list cannot nest inside it). Downstream
    // macros (`impl_trait!`/`impl_syscall!`/`impl_facade!`/`impl_raw!`/layer
    // macros) see through the group and re-parse it.
    ($trait_name:ident, $($rest:tt)*) => {
        impl_unpreemptive_syscall!(@chain $trait_name [] $($rest)*);
    };
    (
        @chain $trait_name:ident [$($chain:tt)*] $facade:ident $($rest:tt)*
    ) => {
        impl_unpreemptive_syscall!(@after_layer
            $trait_name
            [$($chain)* ( $facade )]
            $($rest)*
        );
    };
    (
        @after_layer $trait_name:ident [$($chain:tt)*]
        -> #[cfg($($cond:tt)*)] $layer:ident $($rest:tt)*
    ) => {
        impl_unpreemptive_syscall!(@after_layer
            $trait_name
            [$($chain)* ( #[cfg($($cond)*)] $layer )]
            $($rest)*
        );
    };
    (
        @after_layer $trait_name:ident [$($chain:tt)*]
        -> $layer:ident $($rest:tt)*
    ) => {
        impl_unpreemptive_syscall!(@after_layer
            $trait_name
            [$($chain)* ( $layer )]
            $($rest)*
        );
    };
    (
        @after_layer $trait_name:ident [$($chain:tt)*] , $($rest:tt)*
    ) => {
        impl_unpreemptive_syscall!(@specs $trait_name [$($chain)*] $($rest)*);
    };
    (
        @after_layer $trait_name:ident [$($chain:tt)*] $($rest:tt)*
    ) => {
        impl_unpreemptive_syscall!(@specs $trait_name [$($chain)*] $($rest)*);
    };
    (
        @specs $trait_name:ident [$($chain:tt)*] $($rest:tt)*
    ) => {
        impl_unpreemptive_syscall!(@munch $trait_name [$($chain)*] [] $($rest)*);
    };
    // Tail: the remaining input is `signature` — emit trait, dispatch entry
    // and every generator macro collected from the node specs.
    // The `-> !` arm must precede the generic one: `!` parses as a `ty`, but a
    // `ty` fragment is opaque to downstream matchers, so `impl_trait!`'s
    // diverging arm only matches when `!` is re-emitted as a literal token.
    (
        @munch $trait_name:ident [$($chain:tt)*]
        [$($gen:ident , $name:ident)*]
        $syscall:ident $params:tt -> !
    ) => {
        impl_trait!($trait_name, $syscall $params -> !);

        impl_syscall!(@canonical [$($chain)*] $syscall $params -> !);

        $( $gen ! ( $name , $trait_name , $syscall $params -> ! ) ; )*
    };
    (
        @munch $trait_name:ident [$($chain:tt)*]
        [$($gen:ident , $name:ident)*]
        $syscall:ident $params:tt -> $ret:ty
    ) => {
        impl_trait!($trait_name, $syscall $params -> $ret);

        impl_syscall!(@canonical [$($chain)*] $syscall $params -> $ret);

        $( $gen ! ( $name , $trait_name , $syscall $params -> $ret ) ; )*
    };
    // Node generated by a macro: `impl_nio_read!(Name) ,`
    (
        @munch $trait_name:ident [$($chain:tt)*]
        [$($gen:ident , $name:ident)*]
        $next_gen:ident ! ( $next_name:ident ) , $($rest:tt)*
    ) => {
        impl_unpreemptive_syscall!(@munch
            $trait_name
            [$($chain)*]
            [$($gen , $name)* $next_gen , $next_name]
            $($rest)*
        );
    };
    // Node with a hand-written impl: `Name ,`
    (
        @munch $trait_name:ident [$($chain:tt)*]
        [$($gen:ident , $name:ident)*]
        $next:ident , $($rest:tt)*
    ) => {
        impl_unpreemptive_syscall!(@munch
            $trait_name
            [$($chain)*]
            [$($gen , $name)*]
            $($rest)*
        );
    };
}

/// Declares a syscall trait: `trait XSyscall { fn name(&self, ..) -> ..; }`.
#[allow(unused_macro_rules)]
macro_rules! impl_trait {
    // Diverging syscalls (`-> !`, e.g. `abort`): `!` is not allowed in
    // parameter position on MSRV, and these never return, so they carry no
    // `socket_result` hook.
    (
        $trait_name:ident,
        $syscall:ident($($arg:ident : $arg_type:ty),* $(,)?) -> !
    ) => {
        trait $trait_name {
            #[allow(clippy::too_many_arguments)]
            fn $syscall(&self, $($arg: $arg_type),*) -> !;
        }
    };
    (
        $trait_name:ident,
        $syscall:ident($($arg:ident : $arg_type:ty),* $(,)?) -> $ret:ty
    ) => {
        trait $trait_name {
            #[allow(clippy::too_many_arguments)]
            fn $syscall(&self, $($arg: $arg_type),*) -> $ret;

            /// Completion-IO layers (`io_uring`/`IOCP`) invoke this with the
            /// async result before returning early, because that path bypasses
            /// the NIO layer where fd metadata bookkeeping normally runs.
            /// Arguments mirror the syscall's own parameters. Default no-op.
            #[doc(hidden)]
            #[allow(dead_code, clippy::too_many_arguments, unused_variables)]
            fn socket_result(&self, _result: $ret, $($arg: $arg_type),*) {}
        }
    };
}

/// Builds the static layer chain and the public syscall entry point.
///
/// The chain is written with `->`, and any layer may be conditionally
/// included with `#[cfg(...)]`:
///
/// ```ignore
/// impl_syscall!(
///     Facade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] Io -> Nio -> Raw,
///     syscall(args...) -> Ret
/// );
/// ```
#[allow(unused_macro_rules)]
macro_rules! impl_syscall {
    // Public arrow-chain form: `Facade -> #[cfg(..)] Layer -> ... -> Raw, sig`.
    ($first:ident $($rest:tt)*) => {
        impl_syscall!(@after_layer [ ( $first ) ] $($rest)*);
    };
    (
        @after_layer [$($chain:tt)*]
        -> #[cfg($($cond:tt)*)] $layer:ident $($rest:tt)*
    ) => {
        impl_syscall!(@after_layer
            [$($chain)* ( #[cfg($($cond)*)] $layer )]
            $($rest)*
        );
    };
    (
        @after_layer [$($chain:tt)*] -> $layer:ident $($rest:tt)*
    ) => {
        impl_syscall!(@after_layer
            [$($chain)* ( $layer )]
            $($rest)*
        );
    };
    (
        @after_layer [$($chain:tt)*] , $syscall:ident($($arg:ident : $arg_type:ty),*$(,)?) -> $ret:ty
    ) => {
        impl_syscall!(@canonical [$($chain)*] $syscall($($arg: $arg_type),*) -> $ret);
    };
    (
        @after_layer [$($chain:tt)*] $syscall:ident($($arg:ident : $arg_type:ty),*$(,)?) -> $ret:ty
    ) => {
        impl_syscall!(@canonical [$($chain)*] $syscall($($arg: $arg_type),*) -> $ret);
    };
    // Internal canonical form used by `impl_unpreemptive_syscall!`.
    (
        @canonical [$($chain:tt)*] $syscall:ident($($arg:ident : $arg_type:ty),*$(,)?) -> $ret:ty
    ) => {
        #[allow(clippy::too_many_arguments)]
        #[must_use]
        pub fn $syscall(
            $($arg: $arg_type),*
        ) -> $ret {
            impl_syscall!(@chain [] [] [ $($chain)* ]);
            CHAIN.$syscall($($arg, )*)
        }
    };
    // Recursively compose `Layer1<Layer2<...<Raw>>>`, emitting a cfg-selected
    // static declaration for each conditional layer combination.
    (
        @chain [$($open:tt)*] [$($close:tt)*] [ ( $last:ident ) ]
    ) => {
        static CHAIN: std::sync::LazyLock<$($open)* $last $($close)*> =
            std::sync::LazyLock::new(Default::default);
    };
    (
        @chain [$($open:tt)*] [$($close:tt)*]
        [ ( #[cfg($($cond:tt)*)] $layer:ident ) $($rest:tt)* ]
    ) => {
        cfg_if::cfg_if! {
            if #[cfg($($cond)*)] {
                impl_syscall!(@chain
                    [$($open)* $layer <]
                    [$($close)* >]
                    [ $($rest)* ]
                );
            } else {
                impl_syscall!(@chain
                    [$($open)*]
                    [$($close)*]
                    [ $($rest)* ]
                );
            }
        }
    };
    (
        @chain [$($open:tt)*] [$($close:tt)*] [ ( $layer:ident ) $($rest:tt)* ]
    ) => {
        impl_syscall!(@chain
            [$($open)* $layer <]
            [$($close)* >]
            [ $($rest)* ]
        );
    };
}

#[allow(unused_macro_rules)]
macro_rules! impl_facade {
    // Diverging syscalls (`-> !`, e.g. `abort`): there is no exit path, so the
    // result binding, exit log and `Running` transition are omitted. This arm
    // must precede the generic one — `!` also parses as a `ty` fragment.
    (
        $struct_name:ident, $trait_name: ident,
        $syscall: ident($($arg: ident : $arg_type: ty),*$(,)?) -> !
    ) => {
        #[repr(C)]
        #[derive(Debug, Default)]
        struct $struct_name<I: $trait_name> {
            inner: I,
        }

        impl<I: $trait_name> $trait_name for $struct_name<I> {
            fn $syscall(
                &self,
                $($arg: $arg_type),*
            ) -> ! {
                if $crate::syscall::is_bypass() || $crate::syscall::is_reentrant() {
                    self.inner.$syscall($($arg, )*);
                }
                let _guard = $crate::syscall::ReentrantGuard::new();
                let syscall_name = $crate::common::constants::SyscallName::$syscall;
                $crate::info!("enter syscall {}", syscall_name);
                if let Some(co) = $crate::scheduler::SchedulableCoroutine::current() {
                    let new_state = $crate::common::constants::SyscallState::Executing;
                    if co.syscall((), syscall_name, new_state).is_err() {
                        $crate::error!("{} change to syscall {} {} failed !",
                            co.name(), syscall_name, new_state
                        );
                    }
                }
                self.inner.$syscall($($arg, )*)
            }
        }
    };
    (
        $struct_name:ident, $trait_name: ident,
        $syscall: ident($($arg: ident : $arg_type: ty),*$(,)?) -> $result: ty
    ) => {
        #[repr(C)]
        #[derive(Debug, Default)]
        struct $struct_name<I: $trait_name> {
            inner: I,
        }

        impl<I: $trait_name> $trait_name for $struct_name<I> {
            fn $syscall(
                &self,
                $($arg: $arg_type),*
            ) -> $result {
                if $crate::syscall::is_bypass() || $crate::syscall::is_reentrant() {
                    return self.inner.$syscall($($arg, )*);
                }
                let _guard = $crate::syscall::ReentrantGuard::new();
                let syscall_name = $crate::common::constants::SyscallName::$syscall;
                $crate::info!("enter syscall {}", syscall_name);
                if let Some(co) = $crate::scheduler::SchedulableCoroutine::current() {
                    let new_state = $crate::common::constants::SyscallState::Executing;
                    if co.syscall((), syscall_name, new_state).is_err() {
                        $crate::error!("{} change to syscall {} {} failed !",
                            co.name(), syscall_name, new_state
                        );
                    }
                }
                let r = self.inner.$syscall($($arg, )*);
                // Coroutine bookkeeping and logging run below the syscall
                // layers and can clobber the thread's errno/last-error, so
                // the syscall's value is preserved across them.
                let saved_errno = std::io::Error::last_os_error();
                if let Some(co) = $crate::scheduler::SchedulableCoroutine::current() {
                    if co.running().is_err() {
                        $crate::error!("{} change to running state failed !", co.name());
                    }
                }
                $crate::info!("exit syscall {} {:?} {}", syscall_name, r, saved_errno);
                if let Some(e) = saved_errno.raw_os_error() {
                    $crate::syscall::set_errno(e.try_into().unwrap_or_default());
                }
                r
            }
        }
    }
}

macro_rules! impl_raw {
    (
        $struct_name: ident, $trait_name: ident,
        $syscall: ident($($arg: ident : $arg_type: ty),*$(,)?) -> $result: ty
    ) => {
        #[repr(C)]
        #[derive(Debug, Copy, Clone, Default)]
        struct $struct_name {}

        impl $trait_name for $struct_name {
            fn $syscall(
                &self,
                $($arg: $arg_type),*
            ) -> $result {
                // Invoke the original entry point resolved once in
                // `constants::unix`/`constants::windows` — the hook registry
                // first, then `dlsym(RTLD_NEXT)`/the direct import when no
                // hook is installed.
                cfg_if::cfg_if! {
                    if #[cfg(unix)] {
                        unsafe { (*$crate::common::constants::unix::$syscall)($($arg),*) }
                    } else {
                        unsafe { (*$crate::common::constants::windows::$syscall)($($arg),*) }
                    }
                }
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
