use crate::io::EventLoops;
use libc::pthread_rwlock_t;
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    PthreadRwlockWrlockSyscall,
    PthreadRwlockWrlockSyscallFacade -> NioPthreadRwlockWrlockSyscall -> RawPthreadRwlockWrlockSyscall
    impl_facade!(PthreadRwlockWrlockSyscallFacade),
    NioPthreadRwlockWrlockSyscall,
    impl_raw!(RawPthreadRwlockWrlockSyscall),
    pthread_rwlock_wrlock(lock: *mut pthread_rwlock_t) -> c_int
);

#[repr(C)]
#[derive(Debug, Copy, Clone, Default)]
struct NioPthreadRwlockWrlockSyscall<I: PthreadRwlockWrlockSyscall> {
    inner: I,
}

impl<I: PthreadRwlockWrlockSyscall> PthreadRwlockWrlockSyscall
    for NioPthreadRwlockWrlockSyscall<I>
{
    fn pthread_rwlock_wrlock(&self, lock: *mut pthread_rwlock_t) -> c_int {
        if crate::syscall::is_bypass() {
            return self.inner.pthread_rwlock_wrlock(lock);
        }
        loop {
            let result =
                unsafe { (*crate::common::constants::unix::pthread_rwlock_trywrlock)(lock) };
            if result != libc::EBUSY
                || EventLoops::wait_event(Some(crate::common::constants::SLICE)).is_err()
            {
                return result;
            }
        }
    }
}
