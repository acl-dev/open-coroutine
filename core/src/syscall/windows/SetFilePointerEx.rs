use std::ffi::c_longlong;
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Storage::FileSystem::SET_FILE_POINTER_MOVE_METHOD;

impl_unpreemptive_syscall!(
    SetFilePointerExSyscall,
    SetFilePointerExSyscallFacade -> RawSetFilePointerExSyscall
    impl_facade!(SetFilePointerExSyscallFacade),
    impl_raw!(RawSetFilePointerExSyscall),
    SetFilePointerEx(
        hfile: HANDLE,
        lidistancetomove: c_longlong,
        lpnewfilepointer: *mut c_longlong,
        dwmovemethod: SET_FILE_POINTER_MOVE_METHOD
    ) -> BOOL
);
