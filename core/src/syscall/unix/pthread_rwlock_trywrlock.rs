use libc::pthread_rwlock_t;
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    PthreadRwlockTrywrlockSyscall,
    PthreadRwlockTrywrlockSyscallFacade -> RawPthreadRwlockTrywrlockSyscall
    impl_facade!(PthreadRwlockTrywrlockSyscallFacade),
    impl_raw!(RawPthreadRwlockTrywrlockSyscall),
    pthread_rwlock_trywrlock(lock: *mut pthread_rwlock_t) -> c_int
);
