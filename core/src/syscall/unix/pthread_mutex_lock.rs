use crate::net::EventLoops;
use crate::scheduler::SchedulableCoroutine;
use libc::pthread_mutex_t;
use std::ffi::c_int;

trait PthreadMutexLockSyscall {
    extern "C" fn pthread_mutex_lock(
        &self,
        lock: *mut pthread_mutex_t,
    ) -> c_int;
}

impl_syscall!(PthreadMutexLockSyscallFacade, NioPthreadMutexLockSyscall, RawPthreadMutexLockSyscall,
    pthread_mutex_lock(lock: *mut pthread_mutex_t) -> c_int
);

impl_facade!(PthreadMutexLockSyscallFacade, PthreadMutexLockSyscall,
    pthread_mutex_lock(lock: *mut pthread_mutex_t) -> c_int
);

#[repr(C)]
#[derive(Debug, Copy, Clone, Default)]
struct NioPthreadMutexLockSyscall<I: PthreadMutexLockSyscall> {
    inner: I,
}

impl<I: PthreadMutexLockSyscall> PthreadMutexLockSyscall for NioPthreadMutexLockSyscall<I> {
    extern "C" fn pthread_mutex_lock(
        &self,
        lock: *mut pthread_mutex_t,
    ) -> c_int {
        if SchedulableCoroutine::current().is_none() {
            return self.inner.pthread_mutex_lock(lock);
        }
        loop {
            // Call the resolved real entry point. `libc::pthread_mutex_trylock`
            // would re-enter the interposed trylock hook, corrupting the
            // coroutine's syscall state (it replaces the outer `lock` syscall
            // with `trylock`) and logging a spurious state-transition error.
            let r = unsafe { (*crate::common::constants::unix::pthread_mutex_trylock)(lock) };
            if 0 == r
                || r != libc::EBUSY
                || EventLoops::wait_event(Some(crate::common::constants::SLICE)).is_err()
            {
                return r;
            }
        }
    }
}

impl_raw!(RawPthreadMutexLockSyscall, PthreadMutexLockSyscall,
    pthread_mutex_lock(lock: *mut pthread_mutex_t) -> c_int
);
