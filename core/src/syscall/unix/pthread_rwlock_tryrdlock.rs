use libc::pthread_rwlock_t;
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    PthreadRwlockTryrdlockSyscall,
    PthreadRwlockTryrdlockSyscallFacade -> RawPthreadRwlockTryrdlockSyscall
    impl_facade!(PthreadRwlockTryrdlockSyscallFacade),
    impl_raw!(RawPthreadRwlockTryrdlockSyscall),
    pthread_rwlock_tryrdlock(lock: *mut pthread_rwlock_t) -> c_int
);
