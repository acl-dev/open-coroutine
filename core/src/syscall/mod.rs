use crate::common::beans::BeanFactory;
use crate::common::constants::CONFIG_BEAN;
use crate::config::Config;
use crate::scheduler::SchedulableCoroutine;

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
    BeanFactory::peek_bean::<Config>(CONFIG_BEAN).is_some_and(Config::hook)
        || SchedulableCoroutine::current().is_some()
        || cfg!(feature = "ci")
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
