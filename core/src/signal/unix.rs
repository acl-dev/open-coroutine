use super::{Handler, Signal};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};

static PREEMPT_INSTALLED: AtomicBool = AtomicBool::new(false);
static CANCEL_INSTALLED: AtomicBool = AtomicBool::new(false);

fn registered(signal: Signal) -> &'static AtomicBool {
    match signal {
        Signal::Preempt => &PREEMPT_INSTALLED,
        Signal::Cancel => &CANCEL_INSTALLED,
    }
}

pub(super) fn current_thread_id() -> usize {
    // pthread_t is integer- or pointer-typed per target (it can literally
    // be usize on some linux archs, making `as usize` a trivial cast);
    // round-trip through *mut () keeps this valid everywhere.
    unsafe { libc::pthread_self() as *mut () as usize }
}

pub(super) fn register_handler(signal: Signal, handler: Handler) -> io::Result<()> {
    let installed = registered(signal);
    if installed.load(Ordering::Acquire) {
        return Ok(());
    }
    let os_signal: libc::c_int = signal.into();
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = handler as *const () as usize;
    action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
    unsafe {
        if libc::sigemptyset(&raw mut action.sa_mask) != 0
            || libc::sigaddset(&raw mut action.sa_mask, os_signal) != 0
            || libc::sigaction(os_signal, &raw const action, std::ptr::null_mut()) != 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    installed.store(true, Ordering::Release);
    Ok(())
}

pub(super) fn send_to_thread(thread: usize, signal: Signal) -> bool {
    if !registered(signal).load(Ordering::Acquire) {
        return false;
    }
    unsafe { libc::pthread_kill(thread as *mut () as libc::pthread_t, signal.into()) == 0 }
}

pub(super) fn unblock_signal(signal: Signal) -> io::Result<()> {
    let os_signal: libc::c_int = signal.into();
    let mut set: libc::sigset_t = unsafe { std::mem::zeroed() };
    unsafe {
        if libc::sigemptyset(&raw mut set) != 0 || libc::sigaddset(&raw mut set, os_signal) != 0 {
            return Err(io::Error::last_os_error());
        }
        let err = libc::pthread_sigmask(libc::SIG_UNBLOCK, &raw const set, std::ptr::null_mut());
        if err != 0 {
            return Err(io::Error::from_raw_os_error(err));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_signal_conversion() {
        use super::Signal;

        assert_eq!(libc::c_int::from(Signal::Preempt), libc::SIGURG);
        assert_eq!(libc::c_int::from(Signal::Cancel), libc::SIGVTALRM);
        assert_eq!(Signal::try_from(libc::SIGURG), Ok(Signal::Preempt));
        assert_eq!(Signal::try_from(libc::SIGVTALRM), Ok(Signal::Cancel));
        assert!(Signal::try_from(libc::SIGUSR1).is_err());
    }

    #[test]
    fn test_unblock_signal() -> std::io::Result<()> {
        use super::Signal;

        fn blocked(signal: libc::c_int) -> bool {
            let mut current: libc::sigset_t = unsafe { std::mem::zeroed() };
            unsafe {
                assert_eq!(
                    libc::pthread_sigmask(libc::SIG_SETMASK, std::ptr::null(), &raw mut current,),
                    0
                );
                libc::sigismember(&raw const current, signal) == 1
            }
        }

        unsafe {
            let mut original: libc::sigset_t = std::mem::zeroed();
            assert_eq!(
                libc::pthread_sigmask(libc::SIG_SETMASK, std::ptr::null(), &raw mut original,),
                0
            );
            let mut set: libc::sigset_t = std::mem::zeroed();
            assert_eq!(libc::sigemptyset(&raw mut set), 0);
            assert_eq!(libc::sigaddset(&raw mut set, libc::SIGURG), 0);
            assert_eq!(
                libc::pthread_sigmask(libc::SIG_BLOCK, &raw const set, std::ptr::null_mut(),),
                0
            );
            assert!(blocked(libc::SIGURG));
            super::unblock_signal(Signal::Preempt)?;
            assert!(!blocked(libc::SIGURG));
            assert_eq!(
                libc::pthread_sigmask(libc::SIG_SETMASK, &raw const original, std::ptr::null_mut(),),
                0
            );
        }
        Ok(())
    }

    #[test]
    fn test() -> std::io::Result<()> {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::mpsc;
        use std::time::Duration;

        static SIGNALED: AtomicBool = AtomicBool::new(false);
        extern "C" fn handler(_: libc::c_int) {
            SIGNALED.store(true, Ordering::Relaxed);
        }
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = handler as *const () as usize;
        action.sa_flags = libc::SA_RESTART;
        unsafe {
            assert_eq!(libc::sigemptyset(&raw mut action.sa_mask), 0);
            assert_eq!(libc::sigaddset(&raw mut action.sa_mask, libc::SIGUSR1), 0);
            assert_eq!(
                libc::sigaction(libc::SIGUSR1, &raw const action, std::ptr::null_mut()),
                0
            );
        }

        SIGNALED.store(false, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            tx.send(super::current_thread_id()).expect("send thread id");
            std::thread::sleep(Duration::from_secs(2));
        });
        let thread = rx.recv().expect("recv thread id");
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(
            unsafe { libc::pthread_kill(thread as *mut () as libc::pthread_t, libc::SIGUSR1,) },
            0
        );
        std::thread::sleep(Duration::from_secs(2));
        assert!(SIGNALED.load(Ordering::Relaxed));
        handle.join().expect("join thread");
        Ok(())
    }
}
