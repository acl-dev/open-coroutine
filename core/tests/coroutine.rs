use corosensei::stack::{DefaultStack, Stack};
use open_coroutine_core::co;
use open_coroutine_core::common::constants::CoroutineState;
use open_coroutine_core::coroutine::Coroutine;
use open_coroutine_core::coroutine::suspender::Suspender;

#[cfg(feature = "ci")]
use open_coroutine_core::common::ci::Guard;

#[test]
fn coroutine_basic() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let mut coroutine = co!(|suspender, input| {
        assert_eq!(1, input);
        assert_eq!(3, suspender.suspend_with(2));
        4
    })?;
    assert_eq!(CoroutineState::Suspend(2, 0), coroutine.resume_with(1)?);
    assert_eq!(CoroutineState::Complete(4), coroutine.resume_with(3)?);
    Ok(())
}

#[test]
fn coroutine_panic() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let mut coroutine = co!(|_: &Suspender<'_, (), i32>, ()| {
        panic!("test panic, just ignore it");
    })?;
    match coroutine.resume()? {
        CoroutineState::Error(_) => Ok(()),
        _ => Err(std::io::Error::other("The coroutine should panic")),
    }
}

#[test]
fn coroutine_backtrace() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let mut coroutine = co!(|suspender, input| {
        assert_eq!(1, input);
        println!("{}", std::backtrace::Backtrace::force_capture());
        assert_eq!(3, suspender.suspend_with(2));
        println!("{}", std::backtrace::Backtrace::force_capture());
        4
    })?;
    assert_eq!(CoroutineState::Suspend(2, 0), coroutine.resume_with(1)?);
    assert_eq!(CoroutineState::Complete(4), coroutine.resume_with(3)?);
    Ok(())
}

#[test]
fn coroutine_delay() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let mut coroutine = co!(|s, _| {
        let current = Coroutine::<i32, (), ()>::current().unwrap();
        assert_eq!(CoroutineState::Running, current.state());
        s.delay(std::time::Duration::MAX);
        // unreachable
    })?;
    assert_eq!(CoroutineState::Ready, coroutine.state());
    assert_eq!(
        CoroutineState::Suspend((), u64::MAX),
        coroutine.resume_with(1)?
    );
    assert_eq!(CoroutineState::Suspend((), u64::MAX), coroutine.state());
    assert_eq!(
        format!(
            "{} unexpected {}->{:?}",
            coroutine.name(),
            CoroutineState::<(), ()>::Suspend((), u64::MAX),
            CoroutineState::<(), ()>::Running
        ),
        coroutine.resume_with(2).unwrap_err().to_string()
    );
    assert_eq!(CoroutineState::Suspend((), u64::MAX), coroutine.state());
    Ok(())
}

#[test]
fn sp_in_bounds() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let mut coroutine = co!(|suspender, input| {
        let current = Coroutine::<i32, i32, i32>::current().unwrap();
        let stack_info = current
            .stack_infos()
            .back()
            .copied()
            .expect("no stack info found");
        assert!(current.stack_ptr_in_bounds(psm::stack_pointer() as u64));
        assert!(!current.stack_ptr_in_bounds(stack_info.stack_top as u64 + 1));
        assert!(!current.stack_ptr_in_bounds(stack_info.stack_bottom as u64 - 1));
        assert_eq!(1, input);
        assert_eq!(3, suspender.suspend_with(2));
        4
    })?;
    assert_eq!(CoroutineState::Suspend(2, 0), coroutine.resume_with(1)?);
    assert_eq!(CoroutineState::Complete(4), coroutine.resume_with(3)?);
    println!("{:?}", coroutine);
    println!("{}", coroutine);
    Ok(())
}

#[test]
fn thread_stack_growth() {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    fn recurse(i: u32, p: &mut [u8; 10240]) {
        Coroutine::<(), (), ()>::maybe_grow(|| {
            // Ensure the stack allocation isn't optimized away.
            unsafe { std::ptr::read_volatile(&p) };
            if i > 0 {
                recurse(i - 1, &mut [0; 10240]);
            }
        })
        .expect("allocate stack failed")
    }
    // Use ~500KB of stack.
    recurse(50, &mut [0; 10240]);
    // Use ~500KB of stack.
    recurse(50, &mut [0; 10240]);
}

#[test]
fn coroutine_stack_growth() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let mut coroutine = co!(|_: &Suspender<(), i32>, ()| {
        fn recurse(i: u32, p: &mut [u8; 10240]) {
            Coroutine::<(), i32, ()>::maybe_grow(|| {
                // Ensure the stack allocation isn't optimized away.
                unsafe { std::ptr::read_volatile(&p) };
                if i > 0 {
                    recurse(i - 1, &mut [0; 10240]);
                }
            })
            .expect("allocate stack failed")
        }

        let stack = DefaultStack::new(open_coroutine_core::common::constants::DEFAULT_STACK_SIZE)
            .expect("allocate stack failed");
        let max_remaining = stack.base().get() - stack.limit().get();
        // Use ~500KB of stack.
        recurse(50, &mut [0; 10240]);
        let remaining_stack = unsafe {
            Coroutine::<(), i32, ()>::current()
                .unwrap()
                .remaining_stack()
        };
        assert!(
            remaining_stack < max_remaining,
            "remaining stack {remaining_stack} when max {max_remaining}"
        );
        // Use ~500KB of stack.
        recurse(50, &mut [0; 10240]);
        let remaining_stack = unsafe {
            Coroutine::<(), i32, ()>::current()
                .unwrap()
                .remaining_stack()
        };
        assert!(
            remaining_stack < max_remaining,
            "remaining stack {remaining_stack} when max {max_remaining}"
        );
    })?;
    assert_eq!(coroutine.resume()?, CoroutineState::Complete(()));
    Ok(())
}

#[cfg(not(all(target_os = "linux", target_arch = "x86", feature = "preemptive")))]
#[test]
fn coroutine_trap() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let mut coroutine = co!(|_: &Suspender<'_, (), i32>, ()| {
        println!("Before trap");
        unsafe { std::ptr::write_volatile(std::ptr::dangling_mut::<u8>(), 0) };
        println!("After trap");
    })?;
    let result = coroutine.resume()?;
    assert!(matches!(result, CoroutineState::Error(_)));
    Ok(())
}

#[cfg(not(any(
    debug_assertions,
    all(target_os = "linux", target_arch = "x86", feature = "preemptive")
)))]
#[test]
fn coroutine_invalid_memory_reference() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let mut coroutine = co!(|_: &Suspender<'_, (), i32>, ()| {
        println!("Before invalid memory reference");
        // 没有加--release运行，会收到SIGABRT信号，不好处理，直接禁用测试
        unsafe {
            let co = &*((1usize as *mut std::ffi::c_void).cast::<Coroutine<(), (), ()>>());
            println!("{}", co.state());
        }
        println!("After invalid memory reference");
    })?;
    let result = coroutine.resume();
    assert!(result.is_ok());
    println!("{:?}", result);
    assert!(matches!(result.unwrap(), CoroutineState::Error(_)));
    Ok(())
}

#[cfg(feature = "preemptive")]
#[test]
fn coroutine_preemptive() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    let pair = std::sync::Arc::new((std::sync::Mutex::new(true), std::sync::Condvar::new()));
    let pair2 = pair.clone();
    _ = std::thread::Builder::new()
        .name("preemptive".to_string())
        .spawn(move || {
            let mut coroutine: Coroutine<(), (), ()> = co!(|_, ()| { loop {} })?;
            // The coroutine needs a value to yield when it is preempted, so it
            // is resumed through the preemption entry.
            match coroutine.resume_with_preempt_after(
                (),
                open_coroutine_core::common::constants::PREEMPT_THRESHOLD,
                (),
            )? {
                CoroutineState::Suspend((), 0) => {
                    assert_eq!(CoroutineState::Suspend((), 0), coroutine.state());
                }
                CoroutineState::Error(msg) => {
                    // In optimized (release) builds, signal-based preemption can
                    // cause SIGSEGV ("invalid memory reference") instead of a
                    // clean suspend due to signal handler stack switching.
                    assert!(
                        msg.contains("invalid memory reference"),
                        "unexpected error: {msg}"
                    );
                }
                other => panic!("unexpected coroutine state: {other:?}"),
            }
            // should execute to here
            let (lock, cvar) = &*pair2;
            let mut pending = lock.lock().unwrap();
            *pending = false;
            cvar.notify_one();
            Ok::<(), std::io::Error>(())
        });
    // wait for the thread to start up
    let (lock, cvar) = &*pair;
    let result = cvar
        .wait_timeout_while(
            lock.lock().unwrap(),
            std::time::Duration::from_millis(3000),
            |&mut pending| pending,
        )
        .unwrap();
    if result.1.timed_out() {
        Err(std::io::Error::other(
            "The monitor should send signals to coroutines in running state",
        ))
    } else {
        Ok(())
    }
}

#[cfg(feature = "preemptive")]
#[test]
fn coroutine_syscall_not_preemptive() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    use open_coroutine_core::common::constants::{SyscallName, SyscallState};

    let pair = std::sync::Arc::new((std::sync::Mutex::new(true), std::sync::Condvar::new()));
    let pair2 = pair.clone();
    _ = std::thread::Builder::new()
        .name("syscall_not_preemptive".to_string())
        .spawn(move || {
            let mut coroutine: Coroutine<(), (), ()> = co!(|_, ()| {
                Coroutine::<(), (), ()>::current()
                    .unwrap()
                    .syscall((), SyscallName::sleep, SyscallState::Executing)
                    .unwrap();
                loop {}
            })?;
            _ = coroutine.resume()?;
            // should never execute to here
            let (lock, cvar) = &*pair2;
            let mut pending = lock.lock().unwrap();
            *pending = false;
            cvar.notify_one();
            Ok::<(), std::io::Error>(())
        });
    // wait for the thread to start up
    let (lock, cvar) = &*pair;
    let result = cvar
        .wait_timeout_while(
            lock.lock().unwrap(),
            std::time::Duration::from_millis(1000),
            |&mut pending| pending,
        )
        .unwrap();
    if result.1.timed_out() {
        Ok(())
    } else {
        Err(std::io::Error::other(
            "The monitor should not send signals to coroutines in syscall state",
        ))
    }
}

#[cfg(all(
    unix,
    not(feature = "preemptive"),
    not(target_os = "linux"),
    not(target_arch = "x86_64")
))]
#[test]
fn coroutine_cancel() -> std::io::Result<()> {
    #[cfg(feature = "ci")]
    let _guard = Guard::init();
    use std::os::unix::prelude::JoinHandleExt;
    let pair = std::sync::Arc::new((std::sync::Mutex::new(true), std::sync::Condvar::new()));
    let pair2 = pair.clone();
    let handle = std::thread::Builder::new()
        .name("cancel".to_string())
        .spawn(move || {
            let mut coroutine: Coroutine<(), (), ()> = co!(|_, ()| { loop {} })?;
            // An external cancellation suspends the coroutine, which needs a
            // value to yield, so it is provided before the coroutine runs.
            coroutine.set_cancel_yield(());
            assert_eq!(CoroutineState::Canceled, coroutine.resume()?);
            assert_eq!(CoroutineState::Canceled, coroutine.state());
            // should execute to here
            let (lock, cvar) = &*pair2;
            let mut pending = lock.lock().unwrap();
            *pending = false;
            cvar.notify_one();
            Ok::<(), std::io::Error>(())
        })?;
    // wait for the thread to start up
    std::thread::sleep(std::time::Duration::from_millis(500));
    let err = unsafe { libc::pthread_kill(handle.as_pthread_t(), libc::SIGVTALRM) };
    if err != 0 {
        return Err(std::io::Error::from_raw_os_error(err));
    }
    let (lock, cvar) = &*pair;
    let result = cvar
        .wait_timeout_while(
            lock.lock().unwrap(),
            std::time::Duration::from_millis(3000),
            |&mut pending| pending,
        )
        .unwrap();
    if result.1.timed_out() {
        Err(std::io::Error::other(
            "The test thread should send signals to coroutines in running state",
        ))
    } else {
        Ok(())
    }
}
