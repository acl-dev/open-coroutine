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

/// Test-only delivery signal; must not collide with `Preempt`/`Cancel`.
///
/// Dedicated slot so tests never race the first-registration-wins slots
/// claimed by `monitor` (`Preempt`) or `Coroutine::resume_with` (`Cancel`).
#[cfg(all(test, not(windows)))]
const SIGTEST: i32 = libc::SIGUSR1;
#[cfg(all(test, windows))]
const SIGTEST: i32 = 30;

/// Logical thread-interruption signal.
///
/// The numbers match Unix signal values and do not collide with Windows CRT
/// signals; each platform backend maps the variant to its native delivery
/// mechanism.
#[repr(i32)]
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Signal {
    /// Preempt the coroutine running on the target thread.
    Preempt = SIGURG,
    /// Cancel the coroutine running on the target thread.
    Cancel = SIGVTALRM,
    /// Test-only delivery signal; never registered outside tests.
    #[cfg(test)]
    Test = SIGTEST,
}

impl From<Signal> for std::ffi::c_int {
    fn from(signal: Signal) -> Self {
        match signal {
            Signal::Preempt => SIGURG,
            Signal::Cancel => SIGVTALRM,
            #[cfg(test)]
            Signal::Test => SIGTEST,
        }
    }
}

impl TryFrom<std::ffi::c_int> for Signal {
    type Error = ();

    fn try_from(signal: std::ffi::c_int) -> Result<Self, Self::Error> {
        match signal {
            SIGURG => Ok(Self::Preempt),
            SIGVTALRM => Ok(Self::Cancel),
            #[cfg(test)]
            SIGTEST => Ok(Self::Test),
            _ => Err(()),
        }
    }
}

/// Platform-native signal or hijack handler.
///
/// On Unix the handler receives the full `sigaction` `SA_SIGINFO` arguments.
#[cfg(unix)]
pub type Handler = extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut std::ffi::c_void);

/// Platform-native signal or hijack handler.
///
/// Matches the Windows CRT signal handler signature (`void (__cdecl *)(int)`).
#[cfg(windows)]
pub type Handler = extern "C" fn(std::ffi::c_int);

/// Register `handler` for `signal`.
///
/// Registration is first-wins and idempotent: once a handler has been
/// installed for `signal`, later calls return `Ok(())` without replacing it.
///
/// # Errors
///
/// Returns the OS error if installing the signal action fails.
pub fn register_handler(signal: Signal, handler: Handler) -> std::io::Result<()> {
    platform::register_handler(signal, handler)
}

/// Send `signal` to `thread`.
///
/// `thread` must be an id obtained from [`current_thread_id`] on the target
/// thread. Returns `false` when no handler is registered for `signal` or
/// delivery fails.
#[must_use]
pub fn send_to_thread(thread: usize, signal: Signal) -> bool {
    platform::send_to_thread(thread, signal)
}

/// Current thread id in the platform's native representation.
///
/// The returned value is the handle accepted by [`send_to_thread`].
#[must_use]
pub fn current_thread_id() -> usize {
    platform::current_thread_id()
}

/// Unblock `signal` on the calling thread.
///
/// A signal handler is entered with its own signal blocked; clearing it from
/// the thread mask lets the same signal re-enter the handler.
#[cfg(unix)]
pub fn unblock_signal(signal: Signal) -> std::io::Result<()> {
    platform::unblock_signal(signal)
}

/// Restores the thread's previous signal mask when dropped.
///
/// Created by [`block_signals`] and [`block_internal_signals`]. See
/// [`SignalGuard`] for why the runtime masks its own signals around blocking
/// waits.
#[cfg(unix)]
pub use unix::SignalGuard;

/// Block the runtime's own preemption (`Signal::Preempt`) and cancellation
/// (`Signal::Cancel`) signals on the calling thread until the returned guard
/// is dropped.
///
/// A POSIX condition-variable wait interrupted by a signal may return `0`
/// (indistinguishable from a real `cond_signal` wakeup) rather than `EINTR` —
/// on macOS `pthread_cond_timedwait_relative_np` does exactly this. Masking
/// the runtime's signals around a slice of the blocking inner wait keeps our
/// own preemption signals from being mistaken for a condition notification.
/// All other signals remain deliverable.
#[cfg(unix)]
#[must_use]
pub fn block_internal_signals() -> SignalGuard {
    platform::block_signals(&[Signal::Preempt, Signal::Cancel])
}

/// Block `signals` on the calling thread until the returned guard is dropped.
///
/// Signals that are already blocked remain blocked after the guard is dropped:
/// dropping the guard restores the thread's signal mask as it was when this
/// function was called.
#[cfg(unix)]
#[must_use]
pub fn block_signals(signals: &[Signal]) -> SignalGuard {
    unix::block_signals(signals)
}

#[cfg(test)]
mod tests {
    use super::{
        SIGTEST, SIGURG, SIGVTALRM, Signal, current_thread_id, register_handler, send_to_thread,
    };
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    #[cfg(unix)]
    use super::unblock_signal;

    #[test]
    fn test_signal_conversion() {
        assert_eq!(std::ffi::c_int::from(Signal::Preempt), SIGURG);
        assert_eq!(std::ffi::c_int::from(Signal::Cancel), SIGVTALRM);
        assert_eq!(Signal::try_from(SIGURG), Ok(Signal::Preempt));
        assert_eq!(Signal::try_from(SIGVTALRM), Ok(Signal::Cancel));
        assert!(Signal::try_from(2).is_err());
        assert_eq!(std::ffi::c_int::from(Signal::Test), SIGTEST);
        assert_eq!(Signal::try_from(SIGTEST), Ok(Signal::Test));
    }

    #[cfg(unix)]
    #[test]
    fn test_unblock_signal() -> std::io::Result<()> {
        fn blocked(signal: libc::c_int) -> bool {
            let mut current: libc::sigset_t = unsafe { std::mem::zeroed() };
            unsafe {
                assert_eq!(
                    libc::pthread_sigmask(libc::SIG_SETMASK, std::ptr::null(), &raw mut current,),
                    0
                );
                libc::sigismember(&raw const current, signal) == 1
            }
        }

        unsafe {
            let mut original: libc::sigset_t = std::mem::zeroed();
            assert_eq!(
                libc::pthread_sigmask(libc::SIG_SETMASK, std::ptr::null(), &raw mut original,),
                0
            );
            let mut set: libc::sigset_t = std::mem::zeroed();
            assert_eq!(libc::sigemptyset(&raw mut set), 0);
            assert_eq!(libc::sigaddset(&raw mut set, libc::SIGURG), 0);
            assert_eq!(
                libc::pthread_sigmask(libc::SIG_BLOCK, &raw const set, std::ptr::null_mut(),),
                0
            );
            assert!(blocked(libc::SIGURG));
            unblock_signal(Signal::Preempt)?;
            assert!(!blocked(libc::SIGURG));
            assert_eq!(
                libc::pthread_sigmask(libc::SIG_SETMASK, &raw const original, std::ptr::null_mut(),),
                0
            );
        }
        Ok(())
    }

    #[test]
    fn test_handler_delivery() -> std::io::Result<()> {
        static RECEIVED: AtomicI32 = AtomicI32::new(-1);
        static DONE: AtomicBool = AtomicBool::new(false);

        #[cfg(unix)]
        extern "C" fn handler(
            signum: libc::c_int,
            _siginfo: *mut libc::siginfo_t,
            _context: *mut std::ffi::c_void,
        ) {
            RECEIVED.store(signum, Ordering::Release);
        }
        #[cfg(windows)]
        extern "C" fn handler(signum: std::ffi::c_int) {
            RECEIVED.store(signum, Ordering::Release);
        }

        let (tx, rx) = mpsc::channel();
        let handle = std::thread::Builder::new()
            .name("signal_test_target".to_string())
            .spawn(move || {
                tx.send(current_thread_id()).expect("send thread id");
                let deadline = Instant::now() + Duration::from_secs(5);
                while RECEIVED.load(Ordering::Acquire) < 0 && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(1));
                }
                DONE.store(true, Ordering::Release);
            })?;
        let thread = rx.recv().expect("recv thread id");

        // Unregistered signals must not be delivered (unix would kill the
        // process on a default-disposition signal).
        assert!(!send_to_thread(thread, Signal::Test));

        register_handler(Signal::Test, handler)?;
        assert!(send_to_thread(thread, Signal::Test));

        let deadline = Instant::now() + Duration::from_secs(5);
        while RECEIVED.load(Ordering::Acquire) < 0 {
            assert!(Instant::now() < deadline, "handler was not invoked");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            RECEIVED.load(Ordering::Acquire),
            std::ffi::c_int::from(Signal::Test)
        );
        handle.join().expect("join thread");
        assert!(DONE.load(Ordering::Acquire));
        Ok(())
    }
}
