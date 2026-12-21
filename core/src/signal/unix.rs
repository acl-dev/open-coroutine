use super::{Handler, Signal};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};

static PREEMPT_INSTALLED: AtomicBool = AtomicBool::new(false);
static CANCEL_INSTALLED: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
static TEST_INSTALLED: AtomicBool = AtomicBool::new(false);

fn registered(signal: Signal) -> &'static AtomicBool {
    match signal {
        Signal::Preempt => &PREEMPT_INSTALLED,
        Signal::Cancel => &CANCEL_INSTALLED,
        #[cfg(test)]
        Signal::Test => &TEST_INSTALLED,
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
