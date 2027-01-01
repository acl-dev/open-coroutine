use libc::pthread_rwlock_t;
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    PthreadRwlockUnlockSyscall,
    PthreadRwlockUnlockSyscallFacade -> RawPthreadRwlockUnlockSyscall
    impl_facade!(PthreadRwlockUnlockSyscallFacade),
    impl_raw!(RawPthreadRwlockUnlockSyscall),
    pthread_rwlock_unlock(lock: *mut pthread_rwlock_t) -> c_int
);
