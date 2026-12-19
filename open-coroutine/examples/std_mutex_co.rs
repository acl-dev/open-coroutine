#[cfg(not(any(target_os = "linux", target_os = "android")))]
use open_coroutine::task;
#[cfg(not(any(target_os = "linux", target_os = "android")))]
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
#[cfg(not(any(target_os = "linux", target_os = "android")))]
use std::sync::{Arc, Mutex};
#[cfg(not(any(target_os = "linux", target_os = "android")))]
use std::time::{Duration, Instant};

// TODO(linux-futex): `std::sync::Mutex` blocks through the futex syscall on
// Linux/Android, which is not hooked yet — enable this test there once the
// futex interpose lands.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn run() {
    let mutex = Box::leak(Box::new(Mutex::new(0u32)));
    let lock = mutex as *mut Mutex<u32>;
    let locked = Arc::new(AtomicBool::new(false));
    let acquired = Arc::new(AtomicUsize::new(0));

    // Holder coroutine: takes the lock, sleeps (yielding the coroutine)
    // while holding it, then releases it.
    let (l, m) = (locked.clone(), lock);
    _ = task!(
        move |_| unsafe {
            {
                let mut guard = (*m).lock().unwrap();
                *guard += 1;
                l.store(true, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(300));
            }
        },
        (),
    );

    // Wait until the holder owns the lock.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !locked.load(Ordering::SeqCst) {
        assert!(Instant::now() < deadline, "holder never acquired the mutex");
        std::thread::sleep(Duration::from_millis(1));
    }

    // Waiter coroutine: the contended Mutex::lock must yield the coroutine
    // instead of blocking the event-loop thread.
    let (a, m) = (acquired.clone(), lock);
    _ = task!(
        move |_| unsafe {
            let guard = (*m).lock().unwrap();
            a.fetch_add(1, Ordering::SeqCst);
            drop(guard);
        },
        (),
    );

    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(acquired.load(Ordering::SeqCst), 1);
}

#[open_coroutine::main(event_loop_size = 1, max_size = 2)]
pub fn main() {
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    run();
}
