#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
use unix as platform;
#[cfg(windows)]
use windows as platform;

/// Preemption signal number, aligned with Unix `SIGURG`.
#[cfg(not(windows))]
const SIGURG: i32 = libc::SIGURG;
#[cfg(windows)]
const SIGURG: i32 = 16;

/// Cancellation signal number, aligned with Unix `SIGVTALRM`.
const SIGVTALRM: i32 = 26;

/// Logical thread-interruption signal.
///
/// The numbers match Unix signal values and do not collide with Windows CRT
/// signals; each platform backend maps the variant to its native delivery
/// mechanism.
#[repr(i32)]
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(crate) enum Signal {
    /// Preempt the coroutine running on the target thread.
    Preempt = SIGURG,
    /// Cancel the coroutine running on the target thread.
    Cancel = SIGVTALRM,
}

impl From<Signal> for std::ffi::c_int {
    fn from(signal: Signal) -> Self {
        match signal {
            Signal::Preempt => SIGURG,
            Signal::Cancel => SIGVTALRM,
        }
    }
}

impl TryFrom<std::ffi::c_int> for Signal {
    type Error = ();

    fn try_from(signal: std::ffi::c_int) -> Result<Self, Self::Error> {
        match signal {
            SIGURG => Ok(Self::Preempt),
            SIGVTALRM => Ok(Self::Cancel),
            _ => Err(()),
        }
    }
}

/// Platform-native signal or hijack handler.
#[cfg(unix)]
pub(crate) type Handler = extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut std::ffi::c_void);

/// Platform-native signal or hijack handler.
///
/// Matches the Windows CRT signal handler signature (`void (__cdecl *)(int)`).
#[cfg(windows)]
pub(crate) type Handler = extern "C" fn(std::ffi::c_int);

/// Register `handler` for `signal`.
pub(crate) fn register_handler(signal: Signal, handler: Handler) -> std::io::Result<()> {
    platform::register_handler(signal, handler)
}

/// Send `signal` to `thread`; returns false if not registered or delivery failed.
pub(crate) fn send_to_thread(thread: usize, signal: Signal) -> bool {
    platform::send_to_thread(thread, signal)
}

/// Current thread id in the platform's native representation.
pub(crate) fn current_thread_id() -> usize {
    platform::current_thread_id()
}

/// Unblock `signal` on the calling thread.
///
/// A signal handler is entered with its own signal blocked; clearing it from
/// the thread mask lets the same signal re-enter the handler.
#[cfg(unix)]
pub(crate) fn unblock_signal(signal: Signal) -> std::io::Result<()> {
    platform::unblock_signal(signal)
}
