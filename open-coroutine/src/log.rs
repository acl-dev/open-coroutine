//! Logger configuration.
//!
//! The writer lives inside the hook library, so configuration is passed across
//! the FFI boundary. Call [`init`] before [`crate::init`]; calling it later
//! only updates the level.

pub use open_coroutine_core::common::log::{Level, LogConfig, LogConfigC, LogConfigFfi};
use std::ffi::c_int;

unsafe extern "C" {
    fn open_coroutine_log_init(config: *const LogConfigC) -> c_int;
}

/// Configures the framework logger.
///
/// If the framework is already running only [`LogConfig::level`] takes effect;
/// the directory, limits and rotation policy are fixed for the life of the
/// process.
pub fn init(config: &LogConfig) {
    let ffi = LogConfigFfi::new(config);
    assert_eq!(
        0,
        unsafe { open_coroutine_log_init(ffi.as_ptr()) },
        "open-coroutine log init failed !"
    );
}
