//! Panic and crash logging.
//!
//! The panic hook is chained: a monitor hook installed later (preemptive
//! builds) calls this one through `take_hook`, so the coroutine state
//! transition and the log record both happen exactly once.
//!
//! Fatal signals (on unix) cannot run normal logging code, so their handler
//! only appends a fixed message to the fatal file and stderr with the original
//! `write` and then re-raises the signal.

use super::LOGGER;
use std::io::Write as _;
use std::panic::PanicHookInfo;
use std::sync::atomic::{AtomicBool, Ordering};

static INSTALLED: AtomicBool = AtomicBool::new(false);
/// Set by [`super::fatal`] before it aborts, so the `SIGABRT` handler does not
/// repeat the record the fatal path already wrote.
static HAS_FATAL: AtomicBool = AtomicBool::new(false);

/// Marks that a fatal record has already been written for this abort.
pub(crate) fn mark_fatal() {
    HAS_FATAL.store(true, Ordering::Release);
}

pub(crate) fn install() {
    if INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info: &PanicHookInfo<'_>| {
        let mut message = Vec::new();
        let _ = write!(
            message,
            "panic: {info}\nbacktrace:\n{}\n",
            std::backtrace::Backtrace::force_capture()
        );
        if let Some(logger) = LOGGER.get() {
            logger.write_direct(&message);
        } else {
            super::sys::write_stderr(&message);
        }
        previous(info);
    }));
    #[cfg(unix)]
    crash::install();
}

#[cfg(unix)]
mod crash {
    use super::{HAS_FATAL, LOGGER};
    use crate::common::constants;
    use crate::common::log::sys;
    use once_cell::sync::OnceCell;
    use std::ffi::{CString, c_int};
    use std::sync::atomic::Ordering;

    /// The fatal file is opened lazily in the handler, so no empty file is
    /// created at startup. The path is built once here, where allocation is
    /// still allowed.
    static FATAL_PATH: OnceCell<CString> = OnceCell::new();

    const fn message(signal: c_int) -> &'static [u8] {
        match signal {
            libc::SIGSEGV => b"open-coroutine: SIGSEGV: segmentation fault\n",
            libc::SIGBUS => b"open-coroutine: SIGBUS: bus error\n",
            libc::SIGFPE => b"open-coroutine: SIGFPE: floating point exception\n",
            libc::SIGILL => b"open-coroutine: SIGILL: illegal instruction\n",
            libc::SIGABRT => b"open-coroutine: SIGABRT: aborted\n",
            _ => b"open-coroutine: fatal signal\n",
        }
    }

    extern "C" fn handle(signal: c_int) {
        if !HAS_FATAL.load(Ordering::Acquire) {
            let message = message(signal);
            sys::write_stderr(message);
            if let Some(path) = FATAL_PATH.get() {
                let fd = unsafe {
                    (*constants::unix::openat)(
                        libc::AT_FDCWD,
                        path.as_ptr(),
                        libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND | libc::O_CLOEXEC,
                        0o644_u32,
                    )
                };
                if fd >= 0 {
                    _ = sys::write_all_fd(fd, message);
                    _ = unsafe { (*constants::unix::close)(fd) };
                }
            }
        }
        // `SA_RESETHAND` restored the default disposition on entry, so this
        // terminates once the handler returns instead of looping.
        unsafe {
            _ = libc::raise(signal);
        }
    }

    pub(super) fn install() {
        if let Some(logger) = LOGGER.get() {
            let dir = &logger.config.dir;
            _ = sys::create_dir_all(dir);
            let path = dir.join(format!("{}.fatal", logger.config.prefix));
            if let Ok(path) = CString::new(path.as_os_str().as_encoded_bytes()) {
                _ = FATAL_PATH.set(path);
            }
        }
        // Resolve the real syscalls now: `Lazy` initialisation takes a lock
        // and is not async-signal-safe.
        _ = once_cell::sync::Lazy::force(&constants::unix::write);
        _ = once_cell::sync::Lazy::force(&constants::unix::openat);
        _ = once_cell::sync::Lazy::force(&constants::unix::close);
        let handler: extern "C" fn(c_int) = handle;
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = handler as libc::sighandler_t;
        action.sa_flags = libc::SA_RESETHAND;
        unsafe {
            _ = libc::sigemptyset(&raw mut action.sa_mask);
            for signal in [
                libc::SIGSEGV,
                libc::SIGBUS,
                libc::SIGFPE,
                libc::SIGILL,
                libc::SIGABRT,
            ] {
                _ = libc::sigaction(signal, &raw const action, std::ptr::null_mut());
            }
        }
    }
}
