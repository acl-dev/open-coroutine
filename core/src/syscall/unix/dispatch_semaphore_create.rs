use std::ffi::c_void;

impl_unpreemptive_syscall!(
    DispatchSemaphoreCreateSyscall,
    DispatchSemaphoreCreateSyscallFacade -> RawDispatchSemaphoreCreateSyscall
    impl_facade!(DispatchSemaphoreCreateSyscallFacade),
    impl_raw!(RawDispatchSemaphoreCreateSyscall),
    dispatch_semaphore_create(value: isize) -> *mut c_void
);
