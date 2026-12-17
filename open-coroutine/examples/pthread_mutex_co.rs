#[cfg(unix)]
use open_coroutine::task;
#[cfg(unix)]
use std::sync::Arc;
#[cfg(unix)]
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
#[cfg(unix)]
use std::time::{Duration, Instant};

#[cfg(unix)]
fn run() {
    let mutex = Box::leak(Box::new(
        std::mem::MaybeUninit::<libc::pthread_mutex_t>::uninit(),
    ));
    let lock = unsafe {
        assert_eq!(
            libc::pthread_mutex_init(mutex.as_mut_ptr(), std::ptr::null()),
            0
        );
        mutex.assume_init_mut() as *mut libc::pthread_mutex_t
    };
    let locked = Arc::new(AtomicBool::new(false));
    let acquired = Arc::new(AtomicUsize::new(0));

    // Holder coroutine: takes the lock, holds it across a coroutine sleep,
    // then releases it.
    let (m, l) = (lock, locked.clone());
    _ = task!(
        move |_| unsafe {
            assert_eq!(libc::pthread_mutex_lock(m), 0);
            l.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(libc::pthread_mutex_unlock(m), 0);
        },
        (),
    );

    // Wait until the holder owns the lock.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !locked.load(Ordering::SeqCst) {
        assert!(Instant::now() < deadline, "holder never acquired the mutex");
        std::thread::sleep(Duration::from_millis(1));
    }

    // Waiter coroutine: the contended pthread_mutex_lock must yield the
    // coroutine instead of blocking the event-loop thread.
    let (m, a) = (lock, acquired.clone());
    _ = task!(
        move |_| unsafe {
            assert_eq!(libc::pthread_mutex_lock(m), 0);
            a.fetch_add(1, Ordering::SeqCst);
            assert_eq!(libc::pthread_mutex_unlock(m), 0);
        },
        (),
    );

    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(acquired.load(Ordering::SeqCst), 1);
    unsafe {
        _ = libc::pthread_mutex_destroy(lock);
    }
}

#[open_coroutine::main(event_loop_size = 1, max_size = 2)]
pub fn main() {
    #[cfg(unix)]
    run();
}
