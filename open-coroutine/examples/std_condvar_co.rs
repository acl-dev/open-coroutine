// Regression for `Condvar::wait_timeout` inside a coroutine on Apple
// platforms: std reaches the kernel through
// `pthread_cond_timedwait_relative_np`, which must yield the coroutine
// between slices instead of blocking the event-loop thread. The ticker
// coroutine keeps running while the waiter is inside the condvar wait —
// if the wait blocked the thread, it would starve.

use open_coroutine::task;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[open_coroutine::main(event_loop_size = 1, max_size = 2)]
pub fn main() {
    #[cfg(feature = "ci")]
    let _guard = open_coroutine_core::common::ci::Guard::init();
    let ticks = Arc::new(AtomicUsize::new(0));

    let t = ticks.clone();
    let ticker = task!(
        move |_| {
            for _ in 0..5 {
                std::thread::sleep(Duration::from_millis(10));
                t.fetch_add(1, Ordering::SeqCst);
            }
        },
        (),
    );

    let waiter = task!(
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

    assert!(waiter.join().expect("waiter task panicked").is_some());
    assert!(ticker.join().expect("ticker task panicked").is_some());
    assert!(
        ticks.load(Ordering::SeqCst) >= 2,
        "event loop starved during wait_timeout: {} ticks",
        ticks.load(Ordering::SeqCst)
    );
}
