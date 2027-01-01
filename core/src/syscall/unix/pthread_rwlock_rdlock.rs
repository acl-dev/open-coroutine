use crate::io::EventLoops;
use libc::pthread_rwlock_t;
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    PthreadRwlockRdlockSyscall,
    PthreadRwlockRdlockSyscallFacade -> NioPthreadRwlockRdlockSyscall -> RawPthreadRwlockRdlockSyscall
    impl_facade!(PthreadRwlockRdlockSyscallFacade),
    NioPthreadRwlockRdlockSyscall,
    impl_raw!(RawPthreadRwlockRdlockSyscall),
    pthread_rwlock_rdlock(lock: *mut pthread_rwlock_t) -> c_int
);

#[repr(C)]
#[derive(Debug, Copy, Clone, Default)]
struct NioPthreadRwlockRdlockSyscall<I: PthreadRwlockRdlockSyscall> {
    inner: I,
}

impl<I: PthreadRwlockRdlockSyscall> PthreadRwlockRdlockSyscall
    for NioPthreadRwlockRdlockSyscall<I>
{
    fn pthread_rwlock_rdlock(&self, lock: *mut pthread_rwlock_t) -> c_int {
        if crate::syscall::is_bypass() {
            return self.inner.pthread_rwlock_rdlock(lock);
        }
        loop {
            let result =
                unsafe { (*crate::common::constants::unix::pthread_rwlock_tryrdlock)(lock) };
            if result != libc::EBUSY
                || EventLoops::wait_event(Some(crate::common::constants::SLICE)).is_err()
            {
                return result;
            }
        }
    }
}
