use std::ffi::c_void;

impl_unpreemptive_syscall!(
    DispatchReleaseSyscall,
    DispatchReleaseSyscallFacade -> RawDispatchReleaseSyscall
    impl_facade!(DispatchReleaseSyscallFacade),
    impl_raw!(RawDispatchReleaseSyscall),
    dispatch_release(object: *mut c_void) -> ()
);
