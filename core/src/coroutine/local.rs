use crate::impl_display_by_debug;
use dashmap::DashMap;
use std::ffi::c_void;

/// todo provide macro like [`std::thread_local`]
/// A struct for coroutines handles local args.
#[repr(C)]
#[derive(Debug, Default)]
pub struct CoroutineLocal(DashMap<String, usize>);

#[allow(clippy::must_use_candidate)]
impl CoroutineLocal {
    /// Put a value into the coroutine local.
    pub fn put<V>(&self, key: &str, val: V) -> Option<V> {
        let v = Box::leak(Box::new(val));
        self.0
            .insert(key.to_owned(), std::ptr::from_mut(v) as usize)
            .map(|ptr| unsafe { *Box::from_raw((ptr as *mut c_void).cast::<V>()) })
    }

    /// Get a value ref from the coroutine local.
    pub fn get<V>(&self, key: &str) -> Option<&V> {
        self.0
            .get(key)
            .map(|ptr| unsafe { &*(*ptr as *mut c_void).cast::<V>() })
    }

    /// Get a mut value ref from the coroutine local.
    #[allow(clippy::mut_from_ref)]
    pub fn get_mut<V>(&self, key: &str) -> Option<&mut V> {
        self.0
            .get(key)
            .map(|ptr| unsafe { &mut *(*ptr as *mut c_void).cast::<V>() })
    }

    /// Remove a key from the coroutine local.
    pub fn remove<V>(&self, key: &str) -> Option<V> {
        self.0
            .remove(key)
            .map(|ptr| unsafe { *Box::from_raw((ptr.1 as *mut c_void).cast::<V>()) })
    }
}

impl_display_by_debug!(CoroutineLocal);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_local() {
        let local = CoroutineLocal::default();
        assert_eq!(None, local.put::<i32>("1", 1));
        assert_eq!(Some(1), local.put("1", 2));
        assert_eq!(2, *local.get::<i32>("1").unwrap());
        *local.get_mut::<i32>("1").unwrap() = 3;
        assert_eq!(Some(3), local.remove::<i32>("1"));
    }
}
