use crate::impl_display_by_debug;
use dashmap::DashMap;
use std::cell::RefCell;
use std::ffi::c_void;
use std::fmt::Debug;

/// Type-erased entry on the thread-local context stack: the executing
/// context plus monomorphized shims that bind/unbind it in a coroutine local.
struct CoroutineContextEntry {
    ptr: *const c_void,
    bind: unsafe fn(*const c_void, &CoroutineLocal<'_>),
    unbind: unsafe fn(*const c_void, &CoroutineLocal<'_>),
}

thread_local! {
    static CONTEXT_STACK: RefCell<Vec<CoroutineContextEntry >> = const { RefCell::new(Vec::new()) };
}

/// RAII guard that pushes a layer's context onto this thread's context
/// stack; the scheduler binds every live entry into each resumed
/// coroutine's local before `resume` and unbinds them right after, so a
/// suspended coroutine never retains references to stale contexts.
#[must_use]
pub(crate) struct CoroutineLocalGuard;

impl CoroutineLocalGuard {
    /// Push `ctx` as the innermost executing context on this thread.
    ///
    /// The referent must outlive the guard; entries are only read while a
    /// scheduling call is in progress on the same thread.
    pub(crate) fn enter<T: BindCoroutineContext>(ctx: &T) -> Self {
        CONTEXT_STACK.with(|stack| {
            stack.borrow_mut().push(CoroutineContextEntry {
                ptr: std::ptr::from_ref(ctx).cast::<c_void>(),
                bind: Self::bind_shim::<T>,
                unbind: Self::unbind_shim::<T>,
            });
        });
        Self
    }

    /// Monomorphized `bind` shim erasing `T` for the context stack.
    ///
    /// # Safety
    /// `ptr` must be a valid `*const T` for a live `T: BindCoroutineContext`.
    unsafe fn bind_shim<T: BindCoroutineContext>(ptr: *const c_void, local: &CoroutineLocal<'_>) {
        // SAFETY: upheld by the caller (`ContextEntry` invariant).
        unsafe { &*ptr.cast::<T>() }.bind_context(local);
    }

    /// Monomorphized `unbind` shim erasing `T` for the context stack.
    ///
    /// # Safety
    /// `ptr` must be a valid `*const T` for a live `T: BindCoroutineContext`.
    unsafe fn unbind_shim<T: BindCoroutineContext>(ptr: *const c_void, local: &CoroutineLocal<'_>) {
        // SAFETY: upheld by the caller (`ContextEntry` invariant).
        unsafe { &*ptr.cast::<T>() }.unbind_context(local);
    }

    /// Bind every live context on this thread's stack into `local`,
    /// outermost first so inner layers overwrite shared keys.
    pub(crate) fn bind_all(local: &CoroutineLocal<'_>) {
        let _ = CONTEXT_STACK.try_with(|stack| {
            for entry in stack.borrow().iter() {
                // SAFETY: a live entry's referent is the `self` of a layer
                // (`Scheduler`/`CoroutinePool`/`EventLoop`) that owns the
                // scheduling call it guards, so it outlives every `bind_all`
                // on this thread. Entries are pushed by `enter` and popped by
                // `Drop`; `mem::forget`-ing a guard could leave a stale entry,
                // same caveat as any TLS guard — all uses are `pub(crate)`.
                unsafe { (entry.bind)(entry.ptr, local) };
            }
        });
    }

    /// Remove every live context's keys from `local`. Called by the
    /// scheduler right after a coroutine's `resume` returns, while the
    /// coroutine is still alive — suspended coroutines must not retain
    /// references to contexts that may be gone by their next resume.
    pub(crate) fn unbind_all(local: &CoroutineLocal<'_>) {
        let _ = CONTEXT_STACK.try_with(|stack| {
            for entry in stack.borrow().iter() {
                // SAFETY: same invariant as `bind_all`.
                unsafe { (entry.unbind)(entry.ptr, local) };
            }
        });
    }
}

impl Drop for CoroutineLocalGuard {
    fn drop(&mut self) {
        // `try_with`: TLS may already be destroyed during thread teardown.
        let _ = CONTEXT_STACK.try_with(|stack| {
            _ = stack.borrow_mut().pop();
        });
    }
}

/// Injects one layer's executing context into a coroutine local.
pub(crate) trait BindCoroutineContext {
    /// Bind the executing context of `self` into `local`.
    fn bind_context(&self, local: &CoroutineLocal<'_>);

    /// Remove the keys `bind_context` wrote from `local`.
    fn unbind_context(&self, local: &CoroutineLocal<'_>);
}

/// A struct for coroutines handles local args.
///
/// Values stored via `put` are boxed `V`s; references stored via `put_ref`
/// keep the referent's address directly — remove them with `remove_ref`,
/// since `remove` would free the referent.
#[repr(C)]
#[derive(Debug, Default)]
pub struct CoroutineLocal<'c>(DashMap<&'c str, usize>);

#[allow(clippy::must_use_candidate)]
impl<'c> CoroutineLocal<'c> {
    /// Put a value into the coroutine local.
    pub fn put<V>(&self, key: &'c str, val: V) -> Option<V> {
        let v = Box::leak(Box::new(val));
        self.0
            .insert(key, std::ptr::from_mut(v) as usize)
            .map(|ptr| unsafe { *Box::from_raw((ptr as *mut c_void).cast::<V>()) })
    }

    /// Put a reference into the coroutine local, storing its address without
    /// boxing; pair with `remove_ref`, since `remove` frees boxed values.
    pub fn put_ref<V>(&self, key: &'c str, val: &V) -> Option<&V> {
        self.0
            .insert(key, std::ptr::from_ref(val) as usize)
            .map(|ptr| unsafe { &*((ptr as *mut c_void).cast::<V>()) })
    }

    /// Get a value ref from the coroutine local.
    pub fn get_ref<V>(&self, key: &'c str) -> Option<&V> {
        self.0
            .get(key)
            .map(|ptr| unsafe { &*(*ptr as *mut c_void).cast::<V>() })
    }

    /// Get a mut value ref from the coroutine local.
    #[allow(clippy::mut_from_ref)]
    pub fn get_mut_ref<V>(&self, key: &'c str) -> Option<&mut V> {
        self.0
            .get(key)
            .map(|ptr| unsafe { &mut *(*ptr as *mut c_void).cast::<V>() })
    }

    /// Remove a key from the coroutine local.
    pub fn remove<V>(&self, key: &'c str) -> Option<V> {
        self.0
            .remove(key)
            .map(|(_, ptr)| unsafe { *Box::from_raw((ptr as *mut c_void).cast::<V>()) })
    }

    /// Remove a `put_ref` entry without freeing the referent.
    pub fn remove_ref<V>(&self, key: &'c str) -> Option<&V> {
        self.0
            .remove(key)
            .map(|(_, ptr)| unsafe { &*(ptr as *mut c_void).cast::<V>() })
    }
}

impl_display_by_debug!(CoroutineLocal<'c>);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_local() {
        let local = CoroutineLocal::default();
        assert!(local.put("1", 1).is_none());
        assert_eq!(Some(1), local.put("1", 2));
        assert_eq!(2, *local.get_ref::<i32>("1").unwrap());
        *local.get_mut_ref("1").unwrap() = 3;
        assert_eq!(Some(3), local.remove("1"));
    }

    struct TestCtx(&'static str);

    impl BindCoroutineContext for TestCtx {
        fn bind_context(&self, local: &CoroutineLocal<'_>) {
            _ = local.put_ref("ctx", self);
        }

        fn unbind_context(&self, local: &CoroutineLocal<'_>) {
            _ = local.remove_ref::<Self>("ctx");
        }
    }

    #[test]
    fn test_local_guard() {
        let local = CoroutineLocal::default();
        let outer = TestCtx("outer");
        let inner = TestCtx("inner");
        {
            let _outer_guard = CoroutineLocalGuard::enter(&outer);
            CoroutineLocalGuard::bind_all(&local);
            assert_eq!("outer", local.get_ref::<TestCtx>("ctx").unwrap().0);
            {
                let _inner_guard = CoroutineLocalGuard::enter(&inner);
                CoroutineLocalGuard::bind_all(&local);
                assert_eq!("inner", local.get_ref::<TestCtx>("ctx").unwrap().0);
                CoroutineLocalGuard::unbind_all(&local);
                assert!(local.get_ref::<TestCtx>("ctx").is_none());
            }
            CoroutineLocalGuard::bind_all(&local);
            assert_eq!("outer", local.get_ref::<TestCtx>("ctx").unwrap().0);
            CoroutineLocalGuard::unbind_all(&local);
            assert!(local.get_ref::<TestCtx>("ctx").is_none());
        }
        // Both guards dropped: the stack is empty again.
        let other = CoroutineLocal::default();
        CoroutineLocalGuard::bind_all(&other);
        assert!(other.get_ref::<TestCtx>("ctx").is_none());
    }
}
