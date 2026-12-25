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
