// Regression for timed futex waits inside a coroutine: std's
// `Condvar::wait_timeout` calls `SYS_futex(FUTEX_WAIT_BITSET)` with an
// absolute CLOCK_MONOTONIC deadline. If that deadline is misread as a
// relative duration the wait never expires and the coroutine hangs forever.

use open_coroutine::task;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

#[open_coroutine::main(event_loop_size = 1, max_size = 2)]
pub fn main() {
    #[cfg(feature = "ci")]
    let _guard = open_coroutine_core::common::ci::Guard::init();
    let handle = task!(
        |_| {
            let pair = (Mutex::new(false), Condvar::new());
            let guard = pair.0.lock().unwrap();
            let start = Instant::now();
            let (_guard, timeout) = pair
                .1
                .wait_timeout(guard, Duration::from_millis(50))
                .unwrap();
            assert!(
                timeout.timed_out(),
                "wait_timeout returned before its deadline"
            );
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "wait_timeout took {:?}",
                start.elapsed()
            );
        },
        (),
    );
    assert!(handle.join().expect("coroutine task panicked").is_some());
}
