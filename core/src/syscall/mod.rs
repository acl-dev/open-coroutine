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

/// Syscalls that never suspend and need no `NIO`/`IO_URING` emulation layers
/// generated for them: `Facade -> Raw` only (the two-name `impl_syscall!`
/// arm). Despite the name the macro accepts middle layers — each middle is
/// either a short layer-macro call `impl_nio_read!(NioXSyscall)` /
/// `impl_io_uring!(IoXSyscall)` (expanded here with the trait name and
/// signature) or a bare ident naming a hand-written layer impl
/// (`NioCloseSyscall`). Middle names feed the `impl_syscall!` chain in
/// declaration order: none -> `Facade -> Raw`, one -> `Facade -> Middle ->
/// Raw`, two -> `Facade -> Io -> Nio -> Raw`.
#[allow(unused_macro_rules)]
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
    // Tail with a hand-written Raw layer (`custom RawName , signature`): used
    // by ABI-special entry points whose `VaList` must be decoded by `cmd`
    // instead of being forwarded into a C `...` slot.
    (
        @munch [$($chain:ident)*] [$( ( $gen:ident , $name:ident ) )*]
        $trait_name:ident $facade:ident
        custom $raw:ident , $syscall:ident $params:tt -> $ret:ty
    ) => {
        impl_trait!($trait_name, $syscall $params -> $ret);

        impl_syscall!($facade $(, $chain)* , $raw, $syscall $params -> $ret);

        impl_facade!($facade, $trait_name, $syscall $params -> $ret);

        $( $gen ! ( $name , $trait_name , $syscall $params -> $ret ) ; )*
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

/// Declares a syscall trait: `trait XSyscall { fn name(&self, ..) -> ..; }`.
#[allow(unused_macro_rules)]
macro_rules! impl_trait {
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
            fn note_result(&self, _result: $ret, $($arg: $arg_type),*) {}
        }
    };
}

/// Builds the static layer chain and the public syscall entry point.
/// Middle layers are platform completion-IO (`io_uring` on Linux,
/// `IOCP` on Windows): `Facade -> Io -> Nio -> Raw` when the feature is
/// enabled, `Facade -> Nio -> Raw` otherwise.
macro_rules! impl_syscall {
    (
        $facade_struct_name:ident, $iocp_struct_name: ident, $nio_struct_name: ident, $raw_struct_name: ident,
        $syscall: ident($($arg: ident : $arg_type: ty),*$(,)?) -> $result: ty
    ) => {
        #[allow(clippy::too_many_arguments)]
        #[must_use]
        pub fn $syscall(
            $($arg: $arg_type),*
        ) -> $result {
            cfg_if::cfg_if! {
                if #[cfg(any(
                    all(target_os = "linux", feature = "completion_io"),
                    all(windows, feature = "completion_io")
                ))] {
                    static CHAIN: std::sync::LazyLock<
                        $facade_struct_name<$iocp_struct_name<$nio_struct_name<$raw_struct_name>>>
                    > = std::sync::LazyLock::new(Default::default);
                } else {
                    static CHAIN: std::sync::LazyLock<$facade_struct_name<$nio_struct_name<$raw_struct_name>>> =
                        std::sync::LazyLock::new(Default::default);
                }
            }
            CHAIN.$syscall($($arg, )*)
        }
    };
    (
        $facade_struct_name:ident, $nio_struct_name: ident, $raw_struct_name: ident,
        $syscall: ident($($arg: ident : $arg_type: ty),*$(,)?) -> $result: ty
    ) => {
        #[allow(clippy::too_many_arguments)]
        #[must_use]
        pub fn $syscall(
            $($arg: $arg_type),*
        ) -> $result {
            static CHAIN: std::sync::LazyLock<$facade_struct_name<$nio_struct_name<$raw_struct_name>>> =
                std::sync::LazyLock::new(Default::default);
            CHAIN.$syscall($($arg, )*)
        }
    };
    (
        $facade_struct_name:ident, $raw_struct_name: ident,
        $syscall: ident($($arg: ident : $arg_type: ty),*$(,)?) -> $result: ty
    ) => {
        #[allow(clippy::too_many_arguments)]
        #[must_use]
        pub fn $syscall(
            $($arg: $arg_type),*
        ) -> $result {
            static CHAIN: std::sync::LazyLock<$facade_struct_name<$raw_struct_name >> =
                std::sync::LazyLock::new(Default::default);
            CHAIN.$syscall($($arg, )*)
        }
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
    // Variadic entry carrying C variadic arguments as a named `VaList`: it is
    // `Clone` but not `Copy`, so each forward clones the cursor.
    (
        $struct_name:ident, $trait_name: ident,
        $syscall: ident(
            $fd: ident : $fd_type: ty,
            $cmd: ident : $cmd_type: ty,
            $va: ident : VaList<'_> $(,)?
        ) -> $result: ty
    ) => {
        #[repr(C)]
        #[derive(Debug, Default)]
        struct $struct_name<I: $trait_name> {
            inner: I,
        }

        impl<I: $trait_name> $trait_name for $struct_name<I> {
            fn $syscall(&self, $fd: $fd_type, $cmd: $cmd_type, $va: VaList<'_>) -> $result {
                if $crate::syscall::is_bypass() || $crate::syscall::is_reentrant() {
                    return self.inner.$syscall($fd, $cmd, $va);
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
                let r = self.inner.$syscall($fd, $cmd, $va.clone());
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
