use windows_sys::Win32::System::Diagnostics::Debug::CONTEXT;

impl_unpreemptive_syscall!(
    RtlCaptureContextSyscall,
    RtlCaptureContextSyscallFacade -> RawRtlCaptureContextSyscall
    impl_facade!(RtlCaptureContextSyscallFacade),
    impl_raw!(RawRtlCaptureContextSyscall),
    RtlCaptureContext(contextrecord: *mut CONTEXT) -> ()
);
