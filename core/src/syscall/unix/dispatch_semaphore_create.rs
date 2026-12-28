use std::ffi::c_void;

impl_unpreemptive_syscall!(
    DispatchSemaphoreCreateSyscall,
    DispatchSemaphoreCreateSyscallFacade,
    RawDispatchSemaphoreCreateSyscall,
    dispatch_semaphore_create(value: isize) -> *mut c_void
);
