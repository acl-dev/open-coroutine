use std::ffi::c_void;

impl_unpreemptive_syscall!(
    DispatchSemaphoreSignalSyscall,
    DispatchSemaphoreSignalSyscallFacade -> RawDispatchSemaphoreSignalSyscall
    impl_facade!(DispatchSemaphoreSignalSyscallFacade),
    impl_raw!(RawDispatchSemaphoreSignalSyscall),
    dispatch_semaphore_signal(dsema: *mut c_void) -> isize
);
