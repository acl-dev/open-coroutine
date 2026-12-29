/// outputs:
/// ```
/// coroutine1 launched
/// coroutine2 launched
/// coroutine3 launched
/// loop2 end
/// loop1 end
/// ```
#[open_coroutine::main(event_loop_size = 1, max_size = 3)]
pub fn main() -> std::io::Result<()> {
    cfg_if::cfg_if! {
        if #[cfg(feature = "preemptive")] {
            use open_coroutine::task;
            use std::sync::atomic::{AtomicBool, Ordering};
            use std::sync::{Arc, Condvar, Mutex};
            use std::time::Duration;

            #[cfg(feature = "ci")]
            let _guard = open_coroutine_core::common::ci::Guard::init();

            static TEST_FLAG1: AtomicBool = AtomicBool::new(true);
            static TEST_FLAG2: AtomicBool = AtomicBool::new(true);
            let pair = Arc::new((Mutex::new(true), Condvar::new()));
            let pair2 = Arc::clone(&pair);
            let handler = std::thread::Builder::new()
                .name("preemptive".to_string())
                .spawn(move || {
                    let join = task!(
                        |_| {
                            println!("coroutine1 launched");
                            while TEST_FLAG1.load(Ordering::Relaxed) {}
                            println!("loop1 end");
                        },
                        (),
                    );
                    _ = task!(
                        |_| {
                            println!("coroutine2 launched");
                            while TEST_FLAG2.load(Ordering::Relaxed) {}
                            println!("loop2 end");
                            TEST_FLAG1.store(false, Ordering::Relaxed);
                        },
                        (),
                    );
                    _ = task!(
                        |_| {
                            println!("coroutine3 launched");
                            TEST_FLAG2.store(false, Ordering::Relaxed);
                        },
                        (),
                    );
                    join.timeout_join(Duration::from_millis(3000)).expect("join failed");

                    let (lock, cvar) = &*pair2;
                    let mut pending = lock.lock().unwrap();
                    *pending = false;
                    // notify the condvar that the value has changed.
                    cvar.notify_one();
                })
                .expect("failed to spawn thread");

            // wait for the thread to start up
            let (lock, cvar) = &*pair;
            let result = cvar
                .wait_timeout_while(
                    lock.lock().unwrap(),
                    Duration::from_millis(3000),
                    |&mut pending| pending,
                )
                .unwrap();
            if result.1.timed_out() {
                Err(std::io::Error::other(
                    "preemptive schedule failed",
                ))
            } else {
                handler.join().unwrap();
                assert!(!TEST_FLAG1.load(Ordering::Relaxed));
                Ok(())
            }
        } else {
            println!("please enable preemptive feature");
            Ok(())
        }
    }
}
