// Exercise the lock primitive selected by Rust's standard library, rather
// than calling libc::pthread_rwlock_* directly. Depending on the target,
// std::sync::RwLock reaches pthread rwlocks or the platform's wait primitive.
use open_coroutine::task;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

#[open_coroutine::main(event_loop_size = 1, max_size = 3)]
pub fn main() {
    #[cfg(feature = "ci")]
    let _guard = open_coroutine_core::common::ci::Guard::init();

    let lock = Arc::new(RwLock::new(0_u32));
    let holder_locked = Arc::new(AtomicBool::new(false));
    let waiter_acquired = Arc::new(AtomicBool::new(false));
    let ticks = Arc::new(AtomicUsize::new(0));

    // Keep the write guard across a hooked sleep. The sleep yields the only
    // event-loop thread while the lock remains owned by this coroutine.
    let (lock_for_holder, holder_flag) = (lock.clone(), holder_locked.clone());
    let holder = task!(
        move |_| {
            let mut guard = lock_for_holder.write().expect("holder write lock");
            *guard += 1;
            holder_flag.store(true, Ordering::Release);
            std::thread::sleep(Duration::from_millis(300));
            drop(guard);
        },
        (),
    );

    let deadline = Instant::now() + Duration::from_secs(5);
    while !holder_locked.load(Ordering::Acquire) {
        assert!(
            Instant::now() < deadline,
            "holder never acquired std RwLock"
        );
        std::thread::sleep(Duration::from_millis(1));
    }

    // This read-lock acquisition contends with the holder's write lock. It
    // must suspend the waiter coroutine, not block the sole event-loop thread.
    let (lock_for_waiter, acquired_flag) = (lock.clone(), waiter_acquired.clone());
    let waiter = task!(
        move |_| {
            let value = *lock_for_waiter.read().expect("waiter read lock");
            assert_eq!(value, 1);
            acquired_flag.store(true, Ordering::Release);
        },
        (),
    );

    // A third coroutine must continue to make progress while the reader waits.
    let tick_counter = ticks.clone();
    let ticker = task!(
        move |_| {
            for _ in 0..5 {
                std::thread::sleep(Duration::from_millis(10));
                tick_counter.fetch_add(1, Ordering::SeqCst);
            }
        },
        (),
    );

    assert!(holder.join().expect("holder task panicked").is_some());
    assert!(waiter.join().expect("waiter task panicked").is_some());
    assert!(ticker.join().expect("ticker task panicked").is_some());
    assert!(
        waiter_acquired.load(Ordering::Acquire),
        "std RwLock waiter never acquired"
    );
    assert!(
        ticks.load(Ordering::SeqCst) >= 2,
        "event loop starved while std RwLock was contended: {} ticks",
        ticks.load(Ordering::SeqCst)
    );

    // Reverse the contention direction as well: hold a shared read guard and
    // make a second coroutine wait for the exclusive write guard.
    let reader_locked = Arc::new(AtomicBool::new(false));
    let writer_acquired = Arc::new(AtomicBool::new(false));
    let (lock_for_reader, reader_flag) = (lock.clone(), reader_locked.clone());
    let reader = task!(
        move |_| {
            let guard = lock_for_reader.read().expect("holder read lock");
            reader_flag.store(true, Ordering::Release);
            std::thread::sleep(Duration::from_millis(300));
            drop(guard);
        },
        (),
    );

    let deadline = Instant::now() + Duration::from_secs(5);
    while !reader_locked.load(Ordering::Acquire) {
        assert!(
            Instant::now() < deadline,
            "reader never acquired std RwLock"
        );
        std::thread::sleep(Duration::from_millis(1));
    }

    let (lock_for_writer, writer_flag) = (lock.clone(), writer_acquired.clone());
    let writer = task!(
        move |_| {
            let mut guard = lock_for_writer.write().expect("waiter write lock");
            *guard += 1;
            writer_flag.store(true, Ordering::Release);
        },
        (),
    );

    let tick_counter = ticks.clone();
    let ticker = task!(
        move |_| {
            for _ in 0..5 {
                std::thread::sleep(Duration::from_millis(10));
                tick_counter.fetch_add(1, Ordering::SeqCst);
            }
        },
        (),
    );

    assert!(reader.join().expect("reader task panicked").is_some());
    assert!(writer.join().expect("writer task panicked").is_some());
    assert!(ticker.join().expect("ticker task panicked").is_some());
    assert!(
        writer_acquired.load(Ordering::Acquire),
        "std RwLock writer never acquired"
    );
    assert_eq!(*lock.read().expect("final read lock"), 2);
}
