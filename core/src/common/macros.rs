//! Check <https://www.rustwiki.org.cn/en/reference/introduction.html> for help information.

/// Constructs an event at the trace level.
#[allow(unused_macros)]
#[macro_export]
macro_rules! trace {
    ($( $args:expr ),*) => {
        #[cfg(all(debug_assertions, feature = "log"))]
        tracing::trace!( $( $args ),* );
    }
}

/// Constructs an event at the info level.
#[allow(unused_macros)]
#[macro_export]
macro_rules! info {
    ($( $args:expr ),*) => {
        #[cfg(feature = "log")]
        tracing::info!( $( $args ),* );
    }
}

/// Constructs an event at the warn level.
#[allow(unused_macros)]
#[macro_export]
macro_rules! warn {
    ($( $args:expr ),*) => {
        #[cfg(feature = "log")]
        tracing::warn!( $( $args ),* );
    }
}

/// Constructs an event at the error level.
#[allow(unused_macros)]
#[macro_export]
macro_rules! error {
    ($( $args:expr ),*) => {
        #[cfg(feature = "log")]
        tracing::error!( $( $args ),* );
    }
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
        $(, $local_key:expr)?
    ) => {
        thread_local! {
            // A VecDeque of currents, NOT a single pointer: nested
            // `enter_current` scopes must stack, and a lone pointer loses the
            // outer current whenever scopes do not unwind strictly LIFO
            // (e.g. a guard dropped from a signal-handler path or an early
            // return). Do NOT revert this to `Cell<*const c_void>`.
            //
            // `Cell<ManuallyDrop<VecDeque<..>>>` has no drop glue, so
            // `current()` never registers a TLS destructor on first access —
            // safe to probe from hooked-syscall paths, including inside std's
            // own TLS destructor-registration window (`destructors::register`
            // borrows a global RefCell while calling Fls/heap APIs that can
            // re-enter hooked syscalls). The buffer leaks at thread exit;
            // only threads that run scoped values ever allocate it.
            static $name: std::cell::Cell<
                std::mem::ManuallyDrop<
                    std::collections::VecDeque<*const std::ffi::c_void>,
                >,
            > = const {
                std::cell::Cell::new(std::mem::ManuallyDrop::new(
                    std::collections::VecDeque::new(),
                ))
            };
        }

        /// RAII guard returned by `enter_current`: pushes `current` as the
        /// innermost current on this thread and removes its own entry on
        /// drop. The entry is removed by pointer identity rather than blind
        /// `pop_front`, so an out-of-order drop cannot evict a still-live
        /// outer current.
        #[must_use]
        pub(crate) struct CurrentGuard {
            ptr: *const std::ffi::c_void,
        }

        impl CurrentGuard {
            fn enter<T>(current: &T) -> Self {
                #[cfg(feature = "preemptive")]
                let _guard = $crate::monitor::enter_critical();
                let ptr = core::ptr::from_ref(current).cast::<std::ffi::c_void>();
                let guard = Self { ptr };
                $name.with(|c| unsafe {
                    c.as_ptr()
                        .as_mut()
                        .expect("current deque not initialized")
                        .push_front(ptr);
                });
                guard
            }
        }

        impl Drop for CurrentGuard {
            fn drop(&mut self) {
                #[cfg(feature = "preemptive")]
                let _guard = $crate::monitor::enter_critical();
                _ = $name.try_with(|c| unsafe {
                    let deque = c
                        .as_ptr()
                        .as_mut()
                        .expect("current deque not initialized");
                    if let Some(pos) = deque.iter().position(|p| *p == self.ptr) {
                        _ = deque.remove(pos);
                    }
                });
            }
        }

        impl$(<$($generic $( : $trait_tt1 $( + $trait_tt2)*)?),+>)? $struct_name$(<$($generic),+>)? {
            /// Marks `current` as this thread's innermost current; the
            /// previous current is restored when the returned guard drops.
            #[must_use]
            pub(crate) fn enter_current(current: &Self) -> CurrentGuard {
                CurrentGuard::enter(current)
            }

            /// Get the current if has.
            ///
            /// For coroutine-scoped types the value injected into the running
            /// coroutine's local overrides the thread-local fallback.
            #[must_use]
            #[allow(unreachable_pub, dead_code)]
            pub fn current<'current>() -> Option<&'current Self> {
                $(
                    if let Some(co) = $crate::scheduler::SchedulableCoroutine::current()
                        && let Some(current) = co.local.get_ref::<Self>($local_key)
                    {
                        return Some(current);
                    }
                )?
                $name
                    .try_with(|c| unsafe {
                        let ptr = c
                            .as_ptr()
                            .as_ref()
                            .and_then(|deque| deque.front().copied())
                            .unwrap_or(core::ptr::null());
                        if ptr.is_null() {
                            None
                        } else {
                            // SAFETY: the pointer was stored by `enter_current`
                            // from a live `&Self`, and the owning guard restores
                            // or clears it before that reference can expire.
                            Some(&*ptr.cast::<Self>())
                        }
                    })
                    .ok()
                    .flatten()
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
