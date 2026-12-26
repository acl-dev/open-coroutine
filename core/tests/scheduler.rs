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
fn scheduler_event_bus() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    use open_coroutine_core::common::constants::CoroutineState;
    use open_coroutine_core::common::event_bus::EventSubscriber;
    use open_coroutine_core::coroutine::event::CoroutineStateChanged;
    use open_coroutine_core::scheduler::SchedulableCoroutineState;
    use std::sync::{Arc, Mutex, PoisonError};

    type StateEvent = CoroutineStateChanged<(), Option<usize>>;

    #[derive(Debug, Default)]
    struct Collector {
        seen: Arc<Mutex<Vec<SchedulableCoroutineState>>>,
    }

    impl EventSubscriber<StateEvent> for Collector {
        fn on_event(&self, event: &StateEvent) {
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(event.new_state);
        }
    }

    #[derive(Debug, Default)]
    struct PanickingOnTerminal;

    impl EventSubscriber<StateEvent> for PanickingOnTerminal {
        fn on_event(&self, event: &StateEvent) {
            match event.new_state {
                CoroutineState::Complete(_) | CoroutineState::Error(_) => {
                    panic!("test terminal state panic, just ignore it");
                }
                _ => {}
            }
        }
    }

    let mut scheduler = Scheduler::default();
    let seen = Arc::new(Mutex::new(Vec::new()));
    _ = scheduler.subscribe(PanickingOnTerminal)?;
    _ = scheduler.subscribe(Collector {
        seen: Arc::clone(&seen),
    })?;
    _ = scheduler.submit_co(|_, _| panic!("test panic, just ignore it"), None, None)?;
    _ = scheduler.submit_co(|_, _| None, None, None)?;
    scheduler.try_schedule()?;

    let seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(
        1,
        seen.iter()
            .filter(|state| matches!(state, CoroutineState::Complete(None)))
            .count()
    );
    assert_eq!(
        1,
        seen.iter()
            .filter(|state| matches!(state, CoroutineState::Error(_)))
            .count()
    );
    Ok(())
}

#[test]
fn scheduler_event_bus_scope_and_unsubscribe() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    use open_coroutine_core::co;
    use open_coroutine_core::common::event_bus::EventSubscriber;
    use open_coroutine_core::coroutine::event::CoroutineStateChanged;
    use open_coroutine_core::coroutine::suspender::Suspender;
    use open_coroutine_core::scheduler::SchedulableCoroutineState;
    use std::sync::{Arc, Mutex, PoisonError};

    type StateEvent = CoroutineStateChanged<(), Option<usize>>;

    #[derive(Debug)]
    struct Collector {
        target: Option<u64>,
        seen: Arc<Mutex<Vec<(u64, SchedulableCoroutineState)>>>,
    }

    impl EventSubscriber<StateEvent> for Collector {
        fn on_event(&self, event: &StateEvent) {
            if self.target.is_none_or(|id| id == event.coroutine_id) {
                self.seen
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((event.coroutine_id, event.new_state));
            }
        }
    }

    let mut scheduler = Scheduler::default();
    let local_seen = Arc::new(Mutex::new(Vec::new()));
    let co = co!(|_: &Suspender<(), ()>, ()| None)?;
    let co_id = co.id();
    _ = co.subscribe(Collector {
        target: Some(co_id),
        seen: Arc::clone(&local_seen),
    })?;
    // Subscribe after the coroutine was submitted: the shared scheduler bus
    // must still observe its events.
    _ = scheduler.submit_raw_co(co)?;
    let scheduler_seen = Arc::new(Mutex::new(Vec::new()));
    let handle = scheduler.subscribe(Collector {
        target: None,
        seen: Arc::clone(&scheduler_seen),
    })?;
    let other_id = scheduler.submit_co(|_, _| None, None, None)?;
    scheduler.try_schedule()?;

    assert!(
        local_seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .all(|(id, _)| *id == co_id)
    );
    assert!(
        !local_seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    );
    let scheduler_events = scheduler_seen
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    assert!(scheduler_events.iter().any(|(id, _)| *id == co_id));
    assert!(scheduler_events.iter().any(|(id, _)| *id == other_id));
    drop(scheduler_events);

    handle.unsubscribe();
    let after_id = scheduler.submit_co(|_, _| None, None, None)?;
    scheduler.try_schedule()?;
    assert!(
        !scheduler_seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|(id, _)| *id == after_id)
    );
    Ok(())
}

#[test]
fn scheduler_event_bus_filtered() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    use open_coroutine_core::common::constants::CoroutineState;
    use open_coroutine_core::common::event_bus::{EventFilter, EventSubscriber};
    use open_coroutine_core::coroutine::event::CoroutineStateChanged;
    use open_coroutine_core::scheduler::SchedulableCoroutineState;
    use std::sync::{Arc, Mutex, PoisonError};

    type StateEvent = CoroutineStateChanged<(), Option<usize>>;

    struct TerminalFilter;

    impl EventFilter<StateEvent> for TerminalFilter {
        fn matches(&self, event: &StateEvent) -> bool {
            matches!(
                event.new_state,
                CoroutineState::Complete(_) | CoroutineState::Canceled | CoroutineState::Error(_)
            )
        }
    }

    #[derive(Debug, Default)]
    struct TerminalCollector {
        seen: Arc<Mutex<Vec<SchedulableCoroutineState>>>,
    }

    impl EventSubscriber<StateEvent> for TerminalCollector {
        fn on_event(&self, event: &StateEvent) {
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(event.new_state);
        }
    }

    let mut scheduler = Scheduler::default();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let _subscription = scheduler.subscribe_filtered(
        TerminalFilter,
        TerminalCollector {
            seen: Arc::clone(&seen),
        },
    )?;
    _ = scheduler.submit_co(|_, _| None, None, None)?;
    scheduler.try_schedule()?;

    let seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(1, seen.len());
    assert!(matches!(seen[0], CoroutineState::Complete(None)));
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
