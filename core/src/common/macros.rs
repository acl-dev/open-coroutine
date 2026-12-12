//! Check <https://www.rustwiki.org.cn/en/reference/introduction.html> for help information.

// Without the `log` feature the standard `log` macros are not re-exported
// from the crate root. These no-op stand-ins keep call sites free of `cfg`;
// their arguments are never evaluated.

/// No-op stand-in for `trace!` when the `log` feature is off.
#[cfg(not(feature = "log"))]
#[allow(unused_macros)]
#[macro_export]
macro_rules! trace {
    ($($args:tt)*) => {};
}

/// No-op stand-in for `debug!` when the `log` feature is off.
#[cfg(not(feature = "log"))]
#[allow(unused_macros)]
#[macro_export]
macro_rules! debug {
    ($($args:tt)*) => {};
}

/// No-op stand-in for `info!` when the `log` feature is off.
#[cfg(not(feature = "log"))]
#[allow(unused_macros)]
#[macro_export]
macro_rules! info {
    ($($args:tt)*) => {};
}

/// No-op stand-in for `warn!` when the `log` feature is off.
#[cfg(not(feature = "log"))]
#[allow(unused_macros)]
#[macro_export]
macro_rules! warn {
    ($($args:tt)*) => {};
}

/// No-op stand-in for `error!` when the `log` feature is off.
#[cfg(not(feature = "log"))]
#[allow(unused_macros)]
#[macro_export]
macro_rules! error {
    ($($args:tt)*) => {};
}

/// Writes a fatal record, flushes the logger, and aborts the process.
#[allow(unused_macros)]
#[macro_export]
macro_rules! fatal {
    ($($args:tt)*) => {{
        #[cfg(feature = "log")]
        {
            $crate::common::log::fatal(format_args!($($args)*), file!(), line!());
        }
        #[cfg(not(feature = "log"))]
        {
            std::process::abort();
        }
    }};
}

/// Catch panic.
#[macro_export]
macro_rules! catch {
    ($f:expr, $msg:expr, $arg:expr) => {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe($f)).map_err(|e| {
            let message = if let Some(msg) = e.downcast_ref::<&'static str>() {
                *msg
            } else {
                $msg.leak()
            };
            $crate::error!("{} failed with error:{}", $arg, message);
            message
        })
    };
}

/// Fast impl `Display` trait for `Debug` types.
#[allow(unused_macros)]
#[macro_export]
macro_rules! impl_display_by_debug {
    ($struct_name:ident$(<$($generic1:tt $( : $trait_tt1: tt $( + $trait_tt2: tt)*)?),+>)?
        $(where $(
            $generic2:tt $( : $trait_tt3: tt $( + $trait_tt4: tt)*)?
        ),+)?
    ) => {
        impl$(<$($generic1 $( : $trait_tt1 $( + $trait_tt2)*)?),+>)? std::fmt::Display
            for $struct_name$(<$($generic1),+>)?
        where
            $struct_name$(<$($generic1),+>)?: std::fmt::Debug,
            $($($generic2 $( : $trait_tt3 $( + $trait_tt4)*)?),+,)?
        {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                std::fmt::Debug::fmt(self, f)
            }
        }
    };
}

/// Fast impl `Current` for a type.
/// This crate use `std` cause `#![no_std]` not support `thread_local!`.
#[allow(unused_macros)]
#[macro_export]
macro_rules! impl_current_for {
    (
        $name:ident,
        $struct_name:ident$(<$($generic:tt $( : $trait_tt1: tt $( + $trait_tt2: tt)*)?),+>)?
    ) => {
        thread_local! {
            static $name: crossbeam_utils::atomic::AtomicCell<std::collections::VecDeque<*const std::ffi::c_void>> =
                const { crossbeam_utils::atomic::AtomicCell::new(std::collections::VecDeque::new()) };
        }

        impl$(<$($generic $( : $trait_tt1 $( + $trait_tt2)*)?),+>)? $struct_name$(<$($generic),+>)? {
            /// Init the current.
            pub(crate) fn init_current(current: &Self) {
                $name.with(|s| unsafe {
                    s.as_ptr()
                        .as_mut()
                        .unwrap_or_else(|| {
                            panic!(
                                "thread:{} init {} current failed",
                                std::thread::current().name().unwrap_or("unknown"),
                                stringify!($name)
                            )
                        })
                        .push_front(core::ptr::from_ref(current).cast::<std::ffi::c_void>());
                });
            }

            /// Get the current if has.
            #[must_use]
            #[allow(unreachable_pub)]
            pub fn current<'current>() -> Option<&'current Self> {
                $name.try_with(|s| unsafe {
                    s.as_ptr()
                        .as_ref()
                        .unwrap_or_else(|| {
                            panic!(
                                "thread:{} get {} current failed",
                                std::thread::current().name().unwrap_or("unknown"),
                                stringify!($name)
                            )
                        })
                        .front()
                        .map(|ptr| &*(*ptr).cast::<Self>())
                })
                .ok()
                .flatten()
            }

            /// Clean the current.
            pub(crate) fn clean_current() {
                _ = $name.try_with(|s| unsafe {
                    _ = s.as_ptr()
                        .as_mut()
                        .unwrap_or_else(|| {
                            panic!(
                                "thread:{} clean {} current failed",
                                std::thread::current().name().unwrap_or("unknown"),
                                stringify!($name)
                            )
                        })
                        .pop_front();
                });
            }
        }
    };
}

/// Fast impl common traits for `Named` types.
/// Check <https://www.rustwiki.org.cn/en/reference/introduction.html> for help information.
#[macro_export]
macro_rules! impl_for_named {
    ($struct_name:ident$(<$($generic:tt $( : $trait_tt1: tt $( + $trait_tt2: tt)*)?),+>)?) => {
        $crate::impl_ord_for_named!($struct_name$(<$($generic $( : $trait_tt1 $( + $trait_tt2)*)?),+>)?);
        $crate::impl_hash_for_named!($struct_name$(<$($generic $( : $trait_tt1 $( + $trait_tt2)*)?),+>)?);
    };
}

/// Fast impl `Eq` for `Named` types.
#[macro_export]
macro_rules! impl_eq_for_named {
    ($struct_name:ident$(<$($generic:tt $( : $trait_tt1: tt $( + $trait_tt2: tt)*)?),+>)?) => {
        impl$(<$($generic $( : $trait_tt1 $( + $trait_tt2)*)?),+>)? PartialEq<Self>
            for $struct_name$(<$($generic),+>)?
        {
            fn eq(&self, other: &Self) -> bool {
                self.name().eq(other.name())
            }
        }

        impl$(<$($generic $( : $trait_tt1 $( + $trait_tt2)*)?),+>)? Eq
            for $struct_name$(<$($generic),+>)?
        {
        }
    };
}

/// Fast impl `Ord` for `Named` types.
#[macro_export]
macro_rules! impl_ord_for_named {
    ($struct_name:ident$(<$($generic:tt $( : $trait_tt1: tt $( + $trait_tt2: tt)*)?),+>)?) => {
        $crate::impl_eq_for_named!($struct_name$(<$($generic $( : $trait_tt1 $( + $trait_tt2)*)?),+>)?);

        impl$(<$($generic $( : $trait_tt1 $( + $trait_tt2)*)?),+>)? PartialOrd<Self>
            for $struct_name$(<$($generic),+>)?
        {
            fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
                Some(self.cmp(other))
            }
        }

        impl$(<$($generic $( : $trait_tt1 $( + $trait_tt2)*)?),+>)? Ord
            for $struct_name$(<$($generic),+>)?
        {
            fn cmp(&self, other: &Self) -> std::cmp::Ordering {
                self.name().cmp(other.name())
            }
        }
    }
}

/// Fast impl `std::hash::Hash` for `Named` types.
#[macro_export]
macro_rules! impl_hash_for_named {
    ($struct_name:ident$(<$($generic:tt $( : $trait_tt1: tt $( + $trait_tt2: tt)*)?),+>)?) => {
        impl$(<$($generic $( : $trait_tt1 $( + $trait_tt2)*)?),+>)? std::hash::Hash
            for $struct_name$(<$($generic),+>)?
        {
            fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
                self.name().hash(state)
            }
        }
    }
}
