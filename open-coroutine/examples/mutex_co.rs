use open_coroutine::task;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[open_coroutine::main(event_loop_size = 1, max_size = 8)]
pub fn main() {
    let mutex = Arc::new(Mutex::new(0usize));
    let counter = Arc::new(AtomicUsize::new(0));

    let holder_mutex = mutex.clone();
    let holder_counter = counter.clone();
    let holder = task!(
        move |()| {
            let mut value = holder_mutex.lock().expect("holder lock failed");
            // Suspend while holding the lock so the waiter has to block.
            std::thread::sleep(Duration::from_millis(200));
            *value += 1;
            drop(value);
            holder_counter.fetch_add(1, Ordering::SeqCst);
        },
        (),
    );

    let waiter_mutex = mutex.clone();
    let waiter_counter = counter.clone();
    let waiter = task!(
        move |()| {
            let mut value = waiter_mutex.lock().expect("waiter lock failed");
            *value += 1;
            drop(value);
            waiter_counter.fetch_add(1, Ordering::SeqCst);
        },
        (),
    );

    assert!(holder.join().expect("join holder failed").is_some());
    assert!(waiter.join().expect("join waiter failed").is_some());
    assert_eq!(2, counter.load(Ordering::SeqCst));
    assert_eq!(2, *mutex.lock().expect("final lock failed"));
}
