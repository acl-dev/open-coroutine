use std::ffi::c_void;

impl_unpreemptive_syscall!(
    DispatchSemaphoreSignalSyscall,
    DispatchSemaphoreSignalSyscallFacade,
    RawDispatchSemaphoreSignalSyscall,
    dispatch_semaphore_signal(dsema: *mut c_void) -> isize
);
