use windows_sys::Win32::System::Diagnostics::Debug::CONTEXT;

impl_unpreemptive_syscall!(
    RtlCaptureContextSyscall,
    RtlCaptureContextSyscallFacade,
    RawRtlCaptureContextSyscall,
    RtlCaptureContext(contextrecord: *mut CONTEXT) -> ()
);
