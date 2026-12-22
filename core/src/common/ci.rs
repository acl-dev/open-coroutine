use std::io::Write;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Maximum duration of a single CI test run before the process is aborted.
const TIMEOUT: Duration = Duration::from_secs(120);

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// RAII guard that aborts the process if the current test hangs.
///
/// Keep the guard alive for the whole test; dropping it stops the watchdog.
/// If the test hangs before the guard is dropped, the watchdog calls
/// `std::process::exit(-1)` after the CI timeout.
#[derive(Debug)]
#[must_use = "dropping the guard stops the CI watchdog immediately"]
pub struct Guard {
    signal: Arc<(Mutex<bool>, Condvar)>,
    handle: Option<JoinHandle<()>>,
}

impl Guard {
    /// Start a watchdog thread for the current test and return its guard.
    pub fn init() -> Self {
        let test_name = std::thread::current()
            .name()
            .unwrap_or("<unknown test>")
            .to_owned();
        let signal = Arc::new((Mutex::new(false), Condvar::new()));
        let thread_signal = Arc::clone(&signal);
        let handle = std::thread::Builder::new()
            .name("open-coroutine-ci-watchdog".to_owned())
            .spawn(move || {
                let start_time = Instant::now();
                let (lock, cvar) = &*thread_signal;
                let mut stopped = lock_unpoisoned(lock);
                while !*stopped {
                    let elapsed = start_time.elapsed();
                    if elapsed >= TIMEOUT {
                        break;
                    }
                    let (next, result) = cvar
                        .wait_timeout(stopped, TIMEOUT.saturating_sub(elapsed))
                        .unwrap_or_else(PoisonError::into_inner);
                    stopped = next;
                    if result.timed_out() {
                        break;
                    }
                }
                if *stopped {
                    return;
                }
                drop(stopped);
                let cost = start_time.elapsed();
                assert!(cost >= TIMEOUT, "CI time consumption less than expected");
                // Bypass libtest's output capture so the failing test name is
                // visible even though `process::exit` skips normal teardown.
                let mut stderr = std::io::stderr().lock();
                let _ = writeln!(
                    stderr,
                    "CI test '{test_name}' timed out after {TIMEOUT:?}, exiting with -1"
                );
                let _ = stderr.flush();
                drop(stderr);
                std::process::exit(-1);
            })
            .expect("Unable to spawn the open-coroutine-ci-watchdog thread");
        Self {
            signal,
            handle: Some(handle),
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.signal;
        {
            let mut stopped = lock_unpoisoned(lock);
            *stopped = true;
        }
        cvar.notify_all();
        if let Some(handle) = self.handle.take() {
            _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Guard;

    #[test]
    fn test_guard() {
        let first = Guard::init();
        let second = Guard::init();
        drop(first);
        drop(second);
    }
}
