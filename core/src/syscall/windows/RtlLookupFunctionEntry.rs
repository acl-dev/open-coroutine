use windows_sys::Win32::System::Diagnostics::Debug::{
    IMAGE_RUNTIME_FUNCTION_ENTRY, UNWIND_HISTORY_TABLE,
};

impl_unpreemptive_syscall!(
    RtlLookupFunctionEntrySyscall,
    RtlLookupFunctionEntrySyscallFacade -> RawRtlLookupFunctionEntrySyscall
    impl_facade!(RtlLookupFunctionEntrySyscallFacade),
    impl_raw!(RawRtlLookupFunctionEntrySyscall),
    RtlLookupFunctionEntry(
        controlpc: u64,
        imagebase: *mut u64,
        historytable: *mut UNWIND_HISTORY_TABLE,
    ) -> *mut IMAGE_RUNTIME_FUNCTION_ENTRY
);
