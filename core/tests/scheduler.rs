use open_coroutine_core::scheduler::Scheduler;
use std::time::Duration;

#[cfg(feature = "ci")]
use open_coroutine_core::common::ci::Guard;

#[test]
fn scheduler_basic() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let mut scheduler = Scheduler::default();
    _ = scheduler.submit_co(
        |_, _| {
            println!("1");
            None
        },
        None,
        None,
    )?;
    _ = scheduler.submit_co(
        |_, _| {
            println!("2");
            None
        },
        None,
        None,
    )?;
    scheduler.try_schedule()?;
    Ok(())
}

#[test]
fn scheduler_backtrace() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let mut scheduler = Scheduler::default();
    _ = scheduler.submit_co(|_, _| None, None, None)?;
    _ = scheduler.submit_co(
        |_, _| {
            println!("{}", std::backtrace::Backtrace::force_capture());
            None
        },
        None,
        None,
    )?;
    scheduler.try_schedule()?;
    Ok(())
}

#[test]
fn scheduler_suspend() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let mut scheduler = Scheduler::default();
    _ = scheduler.submit_co(
        |suspender, _| {
            println!("[coroutine1] suspend");
            suspender.suspend();
            println!("[coroutine1] back");
            None
        },
        None,
        None,
    )?;
    _ = scheduler.submit_co(
        |suspender, _| {
            println!("[coroutine2] suspend");
            suspender.suspend();
            println!("[coroutine2] back");
            None
        },
        None,
        None,
    )?;
    scheduler.try_schedule()?;
    Ok(())
}

#[test]
fn scheduler_delay() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let mut scheduler = Scheduler::default();
    _ = scheduler.submit_co(
        |suspender, _| {
            println!("[coroutine] delay");
            suspender.delay(Duration::from_millis(100));
            println!("[coroutine] back");
            None
        },
        None,
        None,
    )?;
    scheduler.try_schedule()?;
    std::thread::sleep(Duration::from_millis(100));
    scheduler.try_schedule()?;
    Ok(())
}

#[test]
fn scheduler_listener() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    use open_coroutine_core::coroutine::listener::Listener;
    use open_coroutine_core::coroutine::local::CoroutineLocal;
    use open_coroutine_core::scheduler::SchedulableCoroutineState;

    #[derive(Debug, Default)]
    struct TestListener {}
    impl Listener<(), Option<usize>> for TestListener {
        fn on_state_changed(
            &self,
            local: &CoroutineLocal,
            old_state: SchedulableCoroutineState,
            new_state: SchedulableCoroutineState,
        ) {
            println!("{} {}->{}", local, old_state, new_state);
        }

        fn on_complete(&self, _: &CoroutineLocal, _: SchedulableCoroutineState, _: Option<usize>) {
            panic!("test on_complete panic, just ignore it");
        }

        fn on_error(&self, _: &CoroutineLocal, _: SchedulableCoroutineState, _: &str) {
            panic!("test on_error panic, just ignore it");
        }
    }

    let mut scheduler = Scheduler::default();
    scheduler.add_listener(TestListener::default());
    _ = scheduler.submit_co(|_, _| panic!("test panic, just ignore it"), None, None)?;
    _ = scheduler.submit_co(
        |_, _| {
            println!("2");
            None
        },
        None,
        None,
    )?;
    scheduler.try_schedule()?;
    Ok(())
}

#[test]
fn scheduler_try_cancel_coroutine() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let mut scheduler = Scheduler::default();
    let co_id = scheduler.submit_co(
        |suspender, _| {
            println!("[coroutine1] suspend");
            suspender.suspend();
            println!("[coroutine1] back");
            None
        },
        None,
        None,
    )?;
    Scheduler::try_cancel_coroutine(co_id);
    _ = scheduler.submit_co(
        |suspender, _| {
            println!("[coroutine2] suspend");
            suspender.suspend();
            println!("[coroutine2] back");
            None
        },
        None,
        None,
    )?;
    scheduler.try_schedule()?;
    Ok(())
}

/// A coroutine submitted to scheduler A can be stolen through the global ready
/// queue and resumed by scheduler B. While executing on B (including across a
/// suspend/resume cycle), `current` must reflect B while `OWNER_CTX_KEY` and
/// listener callbacks stay bound to A.
#[test]
fn scheduler_stolen_coroutine_owner_accounting() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    use open_coroutine_core::common::constants::{
        CURRENT_SCHEDULER_KEY, DEFAULT_STACK_SIZE, OWNER_CTX_KEY,
    };
    use open_coroutine_core::coroutine::listener::Listener;
    use open_coroutine_core::coroutine::local::CoroutineLocal;
    use open_coroutine_core::scheduler::SchedulableCoroutineState;
    use std::sync::{Arc, Mutex};

    type CompletedLog = Arc<Mutex<Vec<(String, String, Option<usize>)>>>;

    #[derive(Debug, Clone)]
    struct RecordListener {
        completed: CompletedLog,
    }
    impl Listener<(), Option<usize>> for RecordListener {
        fn on_complete(
            &self,
            local: &CoroutineLocal,
            _: SchedulableCoroutineState,
            result: Option<usize>,
        ) {
            let owner = local
                .get_ref::<Scheduler>(OWNER_CTX_KEY)
                .map(|s| s.name().to_owned())
                .unwrap_or_default();
            let current = local
                .get_ref::<Scheduler>(CURRENT_SCHEDULER_KEY)
                .map(|s| s.name().to_owned())
                .unwrap_or_default();
            _ = local.remove_ref::<Scheduler>(OWNER_CTX_KEY);
            self.completed
                .lock()
                .expect("lock completed")
                .push((owner, current, result));
        }
    }

    let mut sched_a = Scheduler::new(String::from("sched-a"), DEFAULT_STACK_SIZE);
    let mut sched_b = Scheduler::new(String::from("sched-b"), DEFAULT_STACK_SIZE);
    let a_completed = Arc::new(Mutex::new(Vec::new()));
    let b_completed = Arc::new(Mutex::new(Vec::new()));
    sched_a.add_listener(RecordListener {
        completed: a_completed.clone(),
    });
    sched_b.add_listener(RecordListener {
        completed: b_completed.clone(),
    });

    let seen_in_co = Arc::new(Mutex::new(Vec::new()));
    let seen_clone = seen_in_co.clone();
    let co = open_coroutine_core::co!(
        Some(String::from("stolen-co")),
        move |suspender, ()| {
            let first = Scheduler::current()
                .map(|s| s.name().to_owned())
                .unwrap_or_default();
            suspender.suspend();
            let second = Scheduler::current()
                .map(|s| s.name().to_owned())
                .unwrap_or_default();
            seen_clone
                .lock()
                .expect("lock seen")
                .extend([first, second]);
            Some(42)
        },
        Some(DEFAULT_STACK_SIZE),
        None,
    )?;
    _ = co.put_ref(OWNER_CTX_KEY, &sched_a);
    let co_id = sched_a.submit_raw_co(co)?;

    // Scheduler B steals the coroutine from the shared ready queue and runs it
    // across a suspend/resume cycle to completion.
    let results = sched_b.try_schedule()?;
    assert_eq!(results.get(&co_id), Some(&Ok(Some(42))));
    assert_eq!(
        *seen_in_co.lock().expect("lock seen"),
        vec!["sched-b", "sched-b"],
        "Scheduler::current() inside the stolen coroutine must report the executing scheduler"
    );
    assert_eq!(
        *a_completed.lock().expect("lock a_completed"),
        vec![(String::from("sched-a"), String::from("sched-b"), Some(42))],
        "owner listener must fire with owner=A and current=B"
    );
    assert!(
        b_completed.lock().expect("lock b_completed").is_empty(),
        "thief listener must not fire for a stolen coroutine owned by A"
    );
    assert!(sched_a.try_schedule()?.is_empty());
    Ok(())
}
