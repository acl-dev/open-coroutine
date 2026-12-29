#[cfg(feature = "ci")]
use open_coroutine_core::common::ci::Guard;

/// A call that may unwind keeps the caller's landing pads (and therefore
/// destructor glue for locals) alive even in release builds.
#[inline(never)]
fn spin_forever() -> ! {
    loop {
        std::hint::black_box(());
    }
}

struct DropFlag(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Release);
    }
}

#[test]
fn co_pool_basic() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let mut pool = open_coroutine_core::co_pool::CoroutinePool::default();
    pool.set_max_size(1);
    assert!(pool.is_empty());
    _ = pool.submit_task(
        Some(String::from("test_panic")),
        |_| panic!("test panic, just ignore it"),
        None,
        None,
    )?;
    assert!(!pool.is_empty());
    pool.submit_task(
        Some(String::from("test_simple")),
        |_| {
            println!("2");
            Some(2)
        },
        None,
        None,
    )?;
    pool.try_schedule_task()
}

#[test]
fn co_pool_suspend() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let mut pool = open_coroutine_core::co_pool::CoroutinePool::default();
    pool.set_max_size(2);
    _ = pool.submit_task(
        None,
        |param| {
            println!("[coroutine] delay");
            if let Some(suspender) = open_coroutine_core::scheduler::SchedulableSuspender::current()
            {
                suspender.delay(std::time::Duration::from_millis(100));
            }
            println!("[coroutine] back");
            param
        },
        None,
        None,
    )?;
    _ = pool.submit_task(
        None,
        |_| {
            println!("middle");
            Some(1)
        },
        None,
        None,
    )?;
    pool.try_schedule_task()?;
    std::thread::sleep(std::time::Duration::from_millis(200));
    pool.try_schedule_task()
}

#[test]
fn co_pool_stop() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let pool = open_coroutine_core::co_pool::CoroutinePool::default();
    pool.set_max_size(1);
    _ = pool.submit_task(None, |_| panic!("test panic, just ignore it"), None, None)?;
    pool.submit_task(
        None,
        |_| {
            println!("2");
            Some(2)
        },
        None,
        None,
    )
    .map(|_| ())
}

#[test]
fn co_pool_cancel() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let mut pool = open_coroutine_core::co_pool::CoroutinePool::default();
    pool.set_max_size(1);
    assert!(pool.is_empty());
    let task_id = pool.submit_task(
        Some(String::from("test_panic")),
        |_| panic!("test panic, just ignore it"),
        None,
        None,
    )?;
    assert!(!pool.is_empty());
    open_coroutine_core::co_pool::CoroutinePool::try_cancel_task(task_id);
    pool.submit_task(
        Some(String::from("test_simple")),
        |_| {
            println!("2");
            Some(2)
        },
        None,
        None,
    )?;
    pool.try_schedule_task()
}

#[test]
fn co_pool_cancel_running_task() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let mut pool = open_coroutine_core::co_pool::CoroutinePool::default();
    pool.set_max_size(1);
    let started = Arc::new(AtomicBool::new(false));
    let started_in_task = Arc::clone(&started);
    let task_id = pool.submit_task(
        Some(String::from("running_cancel")),
        move |_| {
            started_in_task.store(true, Ordering::Release);
            spin_forever()
        },
        None,
        None,
    )?;
    let canceller = std::thread::spawn(move || {
        while !started.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        open_coroutine_core::co_pool::CoroutinePool::try_cancel_task(task_id);
    });
    pool.try_schedule_task()?;
    canceller.join().expect("canceller thread panicked");
    assert_eq!(0, pool.get_running_size());
    Ok(())
}

/// Cancelling a running task must unwind its coroutine stack so locals (here a
/// `MutexGuard`) are dropped; otherwise the lock stays held forever and any
/// other thread touching it hangs.
#[test]
fn co_pool_cancel_running_task_releases_guard() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let mut pool = open_coroutine_core::co_pool::CoroutinePool::default();
    pool.set_max_size(1);
    let started = Arc::new(AtomicBool::new(false));
    let started_in_task = Arc::clone(&started);
    let mutex = Arc::new(std::sync::Mutex::new(()));
    let mutex_in_task = Arc::clone(&mutex);
    let dropped = Arc::new(AtomicBool::new(false));
    let dropped_in_task = Arc::clone(&dropped);
    let task_id = pool.submit_task(
        Some(String::from("running_cancel_guard")),
        move |_| {
            let _guard = (
                mutex_in_task.lock().expect("lock held"),
                DropFlag(dropped_in_task),
            );
            started_in_task.store(true, Ordering::Release);
            spin_forever()
        },
        None,
        None,
    )?;
    let canceller = std::thread::spawn(move || {
        while !started.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        open_coroutine_core::co_pool::CoroutinePool::try_cancel_task(task_id);
    });
    pool.try_schedule_task()?;
    canceller.join().expect("canceller thread panicked");
    assert_eq!(0, pool.get_running_size());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while !dropped.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(
        dropped.load(Ordering::Acquire),
        "cancellation must drop locals"
    );
    // Cancellation unwinds via a panic, so the guard poisons the mutex while
    // dropping; clearing poison proves the lock itself was released.
    mutex.clear_poison();
    let probe = std::thread::spawn(move || mutex.try_lock().is_ok());
    assert!(
        probe.join().expect("probe thread panicked"),
        "cancellation must drop locals and release the mutex"
    );
    Ok(())
}

/// A coroutine submitted to pool A can be stolen through the global ready
/// queue and resumed by pool B's scheduler. Its terminal transition must be
/// accounted to the *owner* (A), not the *executing* pool (B) — BUGS.md B21.
#[test]
fn co_pool_stolen_coroutine_owner_accounting() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let pool_a = open_coroutine_core::co_pool::CoroutinePool::default();
    let mut pool_b = open_coroutine_core::co_pool::CoroutinePool::default();
    let a_running = pool_a.get_running_size();
    let b_running = pool_b.get_running_size();
    // Completes on first resume; owned by pool A.
    pool_a.submit_co(|_, _| Some(0), None, None)?;
    assert_eq!(a_running + 1, pool_a.get_running_size());
    // Pool B steals the coroutine from the shared ready queue and runs it.
    pool_b.try_schedule_task()?;
    assert_eq!(
        a_running,
        pool_a.get_running_size(),
        "owner pool must reclaim the stolen coroutine's running count"
    );
    assert_eq!(b_running, pool_b.get_running_size());
    Ok(())
}

/// A `wait_task_result` timeout leaves its entry in `waits`. `stop()` ->
/// `do_clean` then iterates `waits` while `notify` removes from it — a
/// same-shard read/write self-deadlock. The pool must stop promptly.
#[test]
fn wait_task_result_timeout_then_pool_stop() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let mut pool = open_coroutine_core::co_pool::CoroutinePool::default();
    // task_id with no task behind it: the wait times out and registers a
    // `waits` entry that nothing will ever notify.
    let result = pool.wait_task_result(7, std::time::Duration::from_millis(50));
    assert!(result.is_err());
    pool.stop(std::time::Duration::from_secs(1))?;
    Ok(())
}

/// A task submitted to pool A can be stolen through the shared task queue and
/// executed by pool B. Its result must be routed back to the *owner* (A), not
/// the *executing* pool (B).
#[test]
fn co_pool_stolen_task_owner_accounting() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let pool_a = open_coroutine_core::co_pool::CoroutinePool::default();
    let mut pool_b = open_coroutine_core::co_pool::CoroutinePool::default();
    let task_id =
        pool_a.submit_task(Some(String::from("stolen_task")), |_| Some(42), None, None)?;
    // Pool B steals the task from the shared task queue and runs it.
    pool_b.try_schedule_task()?;
    assert_eq!(
        Some(Ok(Some(42))),
        pool_a.try_take_task_result(task_id),
        "owner pool must receive the stolen task's result"
    );
    assert_eq!(
        None,
        pool_b.try_take_task_result(task_id),
        "thief pool must not keep the stolen task's result"
    );
    Ok(())
}

/// A stolen task that suspends on pool B can finish after its owner pool A has
/// already timed out waiters, run `do_clean`, and dropped. The task must keep
/// the owner's completion store alive via `Arc` without UAF or panicking on
/// the stopped result entry.
#[test]
fn co_pool_stolen_task_completes_after_owner_stopped() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let pool_a = open_coroutine_core::co_pool::CoroutinePool::default();
    let mut pool_b = open_coroutine_core::co_pool::CoroutinePool::default();
    let finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let finished_clone = finished.clone();
    let task_id = pool_a.submit_task(
        Some(String::from("stolen_task_after_stop")),
        move |_| {
            if let Some(suspender) = open_coroutine_core::scheduler::SchedulableSuspender::current()
            {
                suspender.delay(std::time::Duration::from_millis(80));
            }
            finished_clone.store(true, std::sync::atomic::Ordering::Release);
            Some(99)
        },
        None,
        None,
    )?;
    // Pool B steals and starts the task, then returns while it is delayed.
    pool_b.try_schedule_task()?;
    assert!(!finished.load(std::sync::atomic::Ordering::Acquire));
    // Leave a waiter entry in pool A so drop -> do_clean writes a stopped error.
    assert!(
        pool_a
            .wait_task_result(task_id, std::time::Duration::from_millis(5))
            .is_err()
    );
    drop(pool_a);
    // Resume the stolen task on pool B after pool A is gone.
    std::thread::sleep(std::time::Duration::from_millis(120));
    pool_b.try_schedule_task()?;
    assert!(finished.load(std::sync::atomic::Ordering::Acquire));
    assert_eq!(None, pool_b.try_take_task_result(task_id));
    Ok(())
}

/// A waiter blocked in `wait_task_result` on the owner pool must be woken by
/// the completion of a task stolen and run by another pool — not merely learn
/// about the result via `try_take_task_result` after the fact.
#[test]
fn co_pool_stolen_task_wakes_owner_waiter() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let pool_a = open_coroutine_core::co_pool::CoroutinePool::default();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let task_id = pool_a.submit_task(
        Some(String::from("stolen_task_wakes_waiter")),
        move |_| {
            _ = started_tx.send(());
            std::thread::sleep(std::time::Duration::from_millis(150));
            Some(7)
        },
        None,
        None,
    )?;
    let thief = std::thread::spawn(move || -> std::io::Result<()> {
        let mut pool_b = open_coroutine_core::co_pool::CoroutinePool::default();
        pool_b.try_schedule_task()
    });
    // Wait until the thief pool is executing the task, then register as a
    // blocked waiter while the task is still sleeping inside its closure.
    started_rx
        .recv()
        .expect("stolen task must start on the thief pool");
    let wait_start = std::time::Instant::now();
    let result = pool_a.wait_task_result(task_id, std::time::Duration::from_secs(2))?;
    assert!(
        wait_start.elapsed() < std::time::Duration::from_secs(1),
        "owner waiter must be woken by completion, not wake only after timeout"
    );
    assert_eq!(Ok(Some(7)), result);
    thief.join().expect("thief thread panicked")?;
    Ok(())
}

/// `clean_task_result` before a stolen task runs must mark the owner's store
/// (`no_waits`), so completion on the thief pool discards the result instead
/// of storing it in either pool.
#[test]
fn co_pool_clean_before_stolen_task_runs_discards_result() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let pool_a = open_coroutine_core::co_pool::CoroutinePool::default();
    let mut pool_b = open_coroutine_core::co_pool::CoroutinePool::default();
    let task_id = pool_a.submit_task(
        Some(String::from("cleaned_stolen_task")),
        |_| Some(5),
        None,
        None,
    )?;
    pool_a.clean_task_result(task_id);
    pool_b.try_schedule_task()?;
    assert_eq!(
        None,
        pool_a.try_take_task_result(task_id),
        "cleaned owner result must not be delivered"
    );
    assert_eq!(None, pool_b.try_take_task_result(task_id));
    Ok(())
}

/// `Task::id` is a hash of the task name, so two pools can submit distinct
/// tasks with the same `task_id`. The per-owner stores must keep their results
/// isolated instead of letting one pool's result overwrite or consume the
/// other's.
#[test]
fn co_pool_same_name_tasks_keep_results_per_owner() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let mut pool_a = open_coroutine_core::co_pool::CoroutinePool::default();
    let mut pool_b = open_coroutine_core::co_pool::CoroutinePool::default();
    let task_a = pool_a.submit_task(
        Some(String::from("duplicate_task_name")),
        |_| Some(11),
        None,
        None,
    )?;
    let task_b = pool_b.submit_task(
        Some(String::from("duplicate_task_name")),
        |_| Some(22),
        None,
        None,
    )?;
    assert_eq!(
        task_a, task_b,
        "same-name tasks are expected to collide on task_id"
    );
    pool_a.try_schedule_task()?;
    pool_b.try_schedule_task()?;
    assert_eq!(
        Some(Ok(Some(11))),
        pool_a.try_take_task_result(task_a),
        "pool A must only see its own task's result"
    );
    assert_eq!(
        Some(Ok(Some(22))),
        pool_b.try_take_task_result(task_b),
        "pool B must only see its own task's result"
    );
    Ok(())
}
