use crate::io::EventLoops;
use libc::pthread_mutex_t;
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    PthreadMutexLockSyscall,
    PthreadMutexLockSyscallFacade -> NioPthreadMutexLockSyscall -> RawPthreadMutexLockSyscall
    impl_facade!(PthreadMutexLockSyscallFacade),
    NioPthreadMutexLockSyscall,
    impl_raw!(RawPthreadMutexLockSyscall),
    pthread_mutex_lock(lock: *mut pthread_mutex_t) -> c_int
);

#[repr(C)]
#[derive(Debug, Copy, Clone, Default)]
struct NioPthreadMutexLockSyscall<I: PthreadMutexLockSyscall> {
    inner: I,
}

impl<I: PthreadMutexLockSyscall> PthreadMutexLockSyscall for NioPthreadMutexLockSyscall<I> {
    fn pthread_mutex_lock(
        &self,
        lock: *mut pthread_mutex_t,
    ) -> c_int {
        if crate::syscall::is_bypass() {
            return self.inner.pthread_mutex_lock(lock);
        }
        loop {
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
