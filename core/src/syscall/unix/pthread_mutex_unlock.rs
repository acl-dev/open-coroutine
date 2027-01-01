use libc::pthread_mutex_t;
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    PthreadMutexUnlockSyscall,
    PthreadMutexUnlockSyscallFacade -> RawPthreadMutexUnlockSyscall
    impl_facade!(PthreadMutexUnlockSyscallFacade),
    impl_raw!(RawPthreadMutexUnlockSyscall),
    pthread_mutex_unlock(lock: *mut pthread_mutex_t) -> c_int
);
