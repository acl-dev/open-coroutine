use std::ffi::c_void;

impl_unpreemptive_syscall!(
    DispatchReleaseSyscall,
    DispatchReleaseSyscallFacade,
    RawDispatchReleaseSyscall,
    dispatch_release(object: *mut c_void) -> ()
);
