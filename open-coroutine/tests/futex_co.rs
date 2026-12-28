// 64-bit only: test 1 feeds an invalid syscall number to `libc::syscall`,
// and arm32's `arm_syscall` raises SIGILL for out-of-window numbers instead
// of returning -ENOSYS. On 64-bit targets every out-of-range number yields
// -ENOSYS, so the whole file is gated to pointer-width-64 unixes.
#![cfg(all(
    any(target_os = "linux", target_os = "android"),
    target_pointer_width = "64"
))]

use open_coroutine::task;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[open_coroutine::main(event_loop_size = 1, max_size = 2)]
pub fn main() {
    #[cfg(feature = "ci")]
    let _guard = open_coroutine_core::common::ci::Guard::init();

    // 1. Invalid syscall number through the hooked `syscall(2)` fallback must
    //    preserve libc semantics: return -1 with errno == ENOSYS (not -ENOSYS,
    //    and not -1 with errno clobbered to EPERM).
    let invalid = task!(
        |_| {
            let r = unsafe { libc::syscall(999_999) };
            let errno = std::io::Error::last_os_error().raw_os_error();
            assert_eq!(r, -1, "invalid syscall must return -1, got {r}");
            assert_eq!(
                errno,
                Some(libc::ENOSYS),
                "invalid syscall must set ENOSYS, got {errno:?}"
            );
        },
        (),
    );
    assert!(
        invalid
            .join()
            .expect("invalid syscall task panicked")
            .is_some()
    );

    // 2. Direct `SYS_futex` semantics inside a coroutine.
    let direct_futex = task!(
        |_| {
            let word = AtomicU32::new(7);
            let ptr = word.as_ptr();

            // FUTEX_WAKE passthrough with no waiters returns 0.
            let woke = unsafe {
                libc::syscall(
                    libc::SYS_futex,
                    ptr,
                    libc::FUTEX_WAKE | libc::FUTEX_PRIVATE_FLAG,
                    1u32,
                    std::ptr::null::<libc::timespec>(),
                    std::ptr::null_mut::<u32>(),
                    0u32,
                )
            };
            assert_eq!(woke, 0, "FUTEX_WAKE with no waiters must return 0");

            // FUTEX_WAIT with mismatched value returns -1 / EAGAIN immediately.
            let r = unsafe {
                libc::syscall(
                    libc::SYS_futex,
                    ptr,
                    libc::FUTEX_WAIT | libc::FUTEX_PRIVATE_FLAG,
                    99u32,
                    std::ptr::null::<libc::timespec>(),
                    std::ptr::null_mut::<u32>(),
                    0u32,
                )
            };
            assert_eq!(r, -1, "mismatched FUTEX_WAIT must return -1");
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::EAGAIN),
                "mismatched FUTEX_WAIT must set EAGAIN"
            );

            // Invalid timespec returns -1 / EINVAL.
            let bad_ts = libc::timespec {
                tv_sec: 0,
                tv_nsec: 1_000_000_000,
            };
            let r = unsafe {
                libc::syscall(
                    libc::SYS_futex,
                    ptr,
                    libc::FUTEX_WAIT | libc::FUTEX_PRIVATE_FLAG,
                    7u32,
                    &raw const bad_ts,
                    std::ptr::null_mut::<u32>(),
                    0u32,
                )
            };
            assert_eq!(r, -1, "invalid timespec must return -1");
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::EINVAL),
                "invalid timespec must set EINVAL"
            );

            // FUTEX_WAIT_BITSET with val3 == 0 returns -1 / EINVAL.
            let r = unsafe {
                libc::syscall(
                    libc::SYS_futex,
                    ptr,
                    libc::FUTEX_WAIT_BITSET | libc::FUTEX_PRIVATE_FLAG,
                    7u32,
                    std::ptr::null::<libc::timespec>(),
                    std::ptr::null_mut::<u32>(),
                    0u32,
                )
            };
            assert_eq!(r, -1, "FUTEX_WAIT_BITSET with val3==0 must return -1");
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::EINVAL),
                "FUTEX_WAIT_BITSET with val3==0 must set EINVAL"
            );

            // FUTEX_WAIT relative timeout returns -1 / ETIMEDOUT.
            let rel = libc::timespec {
                tv_sec: 0,
                tv_nsec: 30_000_000,
            };
            let r = unsafe {
                libc::syscall(
                    libc::SYS_futex,
                    ptr,
                    libc::FUTEX_WAIT | libc::FUTEX_PRIVATE_FLAG,
                    7u32,
                    &raw const rel,
                    std::ptr::null_mut::<u32>(),
                    0u32,
                )
            };
            assert_eq!(r, -1, "timed out FUTEX_WAIT must return -1");
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::ETIMEDOUT),
                "timed out FUTEX_WAIT must set ETIMEDOUT"
            );

            // FUTEX_WAIT_BITSET absolute CLOCK_MONOTONIC timeout returns -1 / ETIMEDOUT.
            let mut mono = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            assert_eq!(
                unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut mono) },
                0
            );
            let mono_deadline = add_ns(mono, 30_000_000);
            let r = unsafe {
                libc::syscall(
                    libc::SYS_futex,
                    ptr,
                    libc::FUTEX_WAIT_BITSET | libc::FUTEX_PRIVATE_FLAG,
                    7u32,
                    &raw const mono_deadline,
                    std::ptr::null_mut::<u32>(),
                    libc::FUTEX_BITSET_MATCH_ANY,
                )
            };
            assert_eq!(
                r, -1,
                "timed out FUTEX_WAIT_BITSET (MONOTONIC) must return -1"
            );
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::ETIMEDOUT),
                "timed out FUTEX_WAIT_BITSET (MONOTONIC) must set ETIMEDOUT"
            );

            // FUTEX_WAIT_BITSET absolute CLOCK_REALTIME timeout returns -1 / ETIMEDOUT.
            let mut real = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            assert_eq!(
                unsafe { libc::clock_gettime(libc::CLOCK_REALTIME, &raw mut real) },
                0
            );
            let real_deadline = add_ns(real, 30_000_000);
            let r = unsafe {
                libc::syscall(
                    libc::SYS_futex,
                    ptr,
                    libc::FUTEX_WAIT_BITSET | libc::FUTEX_PRIVATE_FLAG | libc::FUTEX_CLOCK_REALTIME,
                    7u32,
                    &raw const real_deadline,
                    std::ptr::null_mut::<u32>(),
                    libc::FUTEX_BITSET_MATCH_ANY,
                )
            };
            assert_eq!(
                r, -1,
                "timed out FUTEX_WAIT_BITSET (REALTIME) must return -1"
            );
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::ETIMEDOUT),
                "timed out FUTEX_WAIT_BITSET (REALTIME) must set ETIMEDOUT"
            );
        },
        (),
    );
    assert!(
        direct_futex
            .join()
            .expect("direct futex task panicked")
            .is_some()
    );

    // 3. `FUTEX_WAIT` must yield the coroutine so a ticker on the same
    //    single-thread event loop keeps running while waiting.
    let ticks = Arc::new(AtomicUsize::new(0));
    let done = Arc::new(AtomicBool::new(false));
    let word = Arc::new(AtomicU32::new(0));

    let t = ticks.clone();
    let d = done.clone();
    let ticker = task!(
        move |_| {
            for _ in 0..8 {
                if d.load(Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
                t.fetch_add(1, Ordering::SeqCst);
            }
        },
        (),
    );

    let w = word.clone();
    let d = done.clone();
    let waiter = task!(
        move |_| {
            let rel = libc::timespec {
                tv_sec: 0,
                tv_nsec: 80_000_000,
            };
            let r = unsafe {
                libc::syscall(
                    libc::SYS_futex,
                    w.as_ptr(),
                    libc::FUTEX_WAIT | libc::FUTEX_PRIVATE_FLAG,
                    0u32,
                    &raw const rel,
                    std::ptr::null_mut::<u32>(),
                    0u32,
                )
            };
            d.store(true, Ordering::SeqCst);
            assert_eq!(r, -1);
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::ETIMEDOUT)
            );
        },
        (),
    );

    assert!(waiter.join().expect("waiter task panicked").is_some());
    assert!(ticker.join().expect("ticker task panicked").is_some());
    assert!(
        ticks.load(Ordering::SeqCst) >= 2,
        "event loop starved during FUTEX_WAIT: {} ticks",
        ticks.load(Ordering::SeqCst)
    );

    // 4. `std::sync::Condvar::wait_timeout` must also yield the coroutine.
    let cv_ticks = Arc::new(AtomicUsize::new(0));
    let t = cv_ticks.clone();
    let cv_ticker = task!(
        move |_| {
            for _ in 0..6 {
                std::thread::sleep(Duration::from_millis(10));
                t.fetch_add(1, Ordering::SeqCst);
            }
        },
        (),
    );
    let cv_waiter = task!(
        |_| {
            let pair = (Mutex::new(false), Condvar::new());
            let guard = pair.0.lock().unwrap();
            let start = Instant::now();
            let (_guard, timeout) = pair
                .1
                .wait_timeout(guard, Duration::from_millis(60))
                .unwrap();
            assert!(timeout.timed_out());
            assert!(start.elapsed() < Duration::from_secs(2));
        },
        (),
    );
    assert!(cv_waiter.join().expect("condvar waiter panicked").is_some());
    assert!(cv_ticker.join().expect("condvar ticker panicked").is_some());
    assert!(
        cv_ticks.load(Ordering::SeqCst) >= 2,
        "event loop starved during Condvar::wait_timeout: {} ticks",
        cv_ticks.load(Ordering::SeqCst)
    );

    // 5. `FUTEX_WAIT` + waker coroutine on the same single-thread event loop.
    let wake_word = Arc::new(AtomicU32::new(0));
    let w = wake_word.clone();
    let waiter = task!(
        move |_| {
            let rel = libc::timespec {
                tv_sec: 2,
                tv_nsec: 0,
            };
            let r = unsafe {
                libc::syscall(
                    libc::SYS_futex,
                    w.as_ptr(),
                    libc::FUTEX_WAIT | libc::FUTEX_PRIVATE_FLAG,
                    0u32,
                    &raw const rel,
                    std::ptr::null_mut::<u32>(),
                    0u32,
                )
            };
            // Either woken directly (0) or observed the updated word (EAGAIN).
            if r == -1 {
                assert_eq!(
                    std::io::Error::last_os_error().raw_os_error(),
                    Some(libc::EAGAIN),
                    "woken FUTEX_WAIT must return 0 or -1/EAGAIN"
                );
            } else {
                assert_eq!(r, 0);
            }
        },
        (),
    );
    let w = wake_word.clone();
    let waker = task!(
        move |_| {
            std::thread::sleep(Duration::from_millis(20));
            w.store(1, Ordering::SeqCst);
            let _ = unsafe {
                libc::syscall(
                    libc::SYS_futex,
                    w.as_ptr(),
                    libc::FUTEX_WAKE | libc::FUTEX_PRIVATE_FLAG,
                    1u32,
                    std::ptr::null::<libc::timespec>(),
                    std::ptr::null_mut::<u32>(),
                    0u32,
                )
            };
        },
        (),
    );
    assert!(waiter.join().expect("futex waiter panicked").is_some());
    assert!(waker.join().expect("futex waker panicked").is_some());

    // 6. `FUTEX_WAIT_BITSET` forwards `val3`: non-matching wake bitset must not
    //    wake the waiter; matching bitset must wake it.
    let bit_word = Arc::new(AtomicU32::new(0));
    let bw = bit_word.clone();
    let bit_waiter = task!(
        move |_| {
            let mut mono = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            assert_eq!(
                unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut mono) },
                0
            );
            let deadline = add_ns(mono, 2_000_000_000);
            let r = unsafe {
                libc::syscall(
                    libc::SYS_futex,
                    bw.as_ptr(),
                    libc::FUTEX_WAIT_BITSET | libc::FUTEX_PRIVATE_FLAG,
                    0u32,
                    &raw const deadline,
                    std::ptr::null_mut::<u32>(),
                    0b0010u32,
                )
            };
            if r == -1 {
                assert_eq!(
                    std::io::Error::last_os_error().raw_os_error(),
                    Some(libc::EAGAIN)
                );
            } else {
                assert_eq!(r, 0);
            }
        },
        (),
    );
    let bw = bit_word.clone();
    let bit_waker = task!(
        move |_| {
            std::thread::sleep(Duration::from_millis(20));
            // Non-matching bitset: must wake 0.
            let woke_none = unsafe {
                libc::syscall(
                    libc::SYS_futex,
                    bw.as_ptr(),
                    libc::FUTEX_WAKE_BITSET | libc::FUTEX_PRIVATE_FLAG,
                    1u32,
                    std::ptr::null::<libc::timespec>(),
                    std::ptr::null_mut::<u32>(),
                    0b0001u32,
                )
            };
            assert_eq!(woke_none, 0);
            bw.store(1, Ordering::SeqCst);
            let _ = unsafe {
                libc::syscall(
                    libc::SYS_futex,
                    bw.as_ptr(),
                    libc::FUTEX_WAKE_BITSET | libc::FUTEX_PRIVATE_FLAG,
                    1u32,
                    std::ptr::null::<libc::timespec>(),
                    std::ptr::null_mut::<u32>(),
                    0b0010u32,
                )
            };
        },
        (),
    );
    assert!(bit_waiter.join().expect("bit waiter panicked").is_some());
    assert!(bit_waker.join().expect("bit waker panicked").is_some());
}

fn add_ns(ts: libc::timespec, ns: u64) -> libc::timespec {
    let total_ns = u128::try_from(ts.tv_sec).unwrap_or(0) * 1_000_000_000
        + u128::try_from(ts.tv_nsec).unwrap_or(0)
        + u128::from(ns);
    libc::timespec {
        tv_sec: i64::try_from(total_ns / 1_000_000_000).expect("tv_sec overflow"),
        tv_nsec: i64::try_from(total_ns % 1_000_000_000).expect("tv_nsec overflow"),
    }
}

#[test]
fn futex_co() {
    main();
}
