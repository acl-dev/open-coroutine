use libc::pthread_mutex_t;
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    PthreadMutexTrylockSyscall,
    PthreadMutexTrylockSyscallFacade -> RawPthreadMutexTrylockSyscall
    impl_facade!(PthreadMutexTrylockSyscallFacade),
    impl_raw!(RawPthreadMutexTrylockSyscall),
    pthread_mutex_trylock(lock: *mut pthread_mutex_t) -> c_int
);
