use std::ffi::c_void;
use windows_sys::Win32::System::Diagnostics::Debug::{
    CONTEXT, IMAGE_RUNTIME_FUNCTION_ENTRY, KNONVOLATILE_CONTEXT_POINTERS,
    RTL_VIRTUAL_UNWIND_HANDLER_TYPE,
};
use windows_sys::Win32::System::Kernel::EXCEPTION_ROUTINE;

impl_unpreemptive_syscall!(
    RtlVirtualUnwindSyscall,
    RtlVirtualUnwindSyscallFacade -> RawRtlVirtualUnwindSyscall
    impl_facade!(RtlVirtualUnwindSyscallFacade),
    impl_raw!(RawRtlVirtualUnwindSyscall),
    RtlVirtualUnwind(
        handlertype: RTL_VIRTUAL_UNWIND_HANDLER_TYPE,
        imagebase: u64,
        controlpc: u64,
        functionentry: *const IMAGE_RUNTIME_FUNCTION_ENTRY,
        contextrecord: *mut CONTEXT,
        handlerdata: *mut *mut c_void,
        establisherframe: *mut u64,
        contextpointers: *mut KNONVOLATILE_CONTEXT_POINTERS,
    ) -> EXCEPTION_ROUTINE
);
