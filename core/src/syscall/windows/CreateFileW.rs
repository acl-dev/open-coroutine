use std::ffi::c_uint;
use windows_sys::core::PCWSTR;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_CREATION_DISPOSITION, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_MODE,
};

trait CreateFileWSyscall {
    extern "system" fn CreateFileW(
        &self,
        lpfilename: PCWSTR,
        dwdesiredaccess: c_uint,
        dwsharemode: FILE_SHARE_MODE,
        lpsecurityattributes: *const SECURITY_ATTRIBUTES,
        dwcreationdisposition: FILE_CREATION_DISPOSITION,
        dwflagsandattributes: FILE_FLAGS_AND_ATTRIBUTES,
        htemplatefile: HANDLE,
    ) -> HANDLE;
}

impl_syscall!(CreateFileWSyscallFacade, NioCreateFileWSyscall, RawCreateFileWSyscall,
    CreateFileW(
        lpfilename: PCWSTR,
        dwdesiredaccess: c_uint,
        dwsharemode: FILE_SHARE_MODE,
        lpsecurityattributes: *const SECURITY_ATTRIBUTES,
        dwcreationdisposition: FILE_CREATION_DISPOSITION,
        dwflagsandattributes: FILE_FLAGS_AND_ATTRIBUTES,
        htemplatefile: HANDLE
    ) -> HANDLE
);

impl_facade!(CreateFileWSyscallFacade, CreateFileWSyscall,
    CreateFileW(
        lpfilename: PCWSTR,
        dwdesiredaccess: c_uint,
        dwsharemode: FILE_SHARE_MODE,
        lpsecurityattributes: *const SECURITY_ATTRIBUTES,
        dwcreationdisposition: FILE_CREATION_DISPOSITION,
        dwflagsandattributes: FILE_FLAGS_AND_ATTRIBUTES,
        htemplatefile: HANDLE
    ) -> HANDLE
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioCreateFileWSyscall<I: CreateFileWSyscall> {
    inner: I,
}

impl<I: CreateFileWSyscall> CreateFileWSyscall for NioCreateFileWSyscall<I> {
    extern "system" fn CreateFileW(
        &self,
        lpfilename: PCWSTR,
        dwdesiredaccess: c_uint,
        dwsharemode: FILE_SHARE_MODE,
        lpsecurityattributes: *const SECURITY_ATTRIBUTES,
        dwcreationdisposition: FILE_CREATION_DISPOSITION,
        dwflagsandattributes: FILE_FLAGS_AND_ATTRIBUTES,
        htemplatefile: HANDLE,
    ) -> HANDLE {
        #[cfg(feature = "iocp")]
        {
            use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_FLAG_OVERLAPPED, FILE_TYPE_DISK, FILE_TYPE_PIPE, GetFileType,
            };
            // Overlapped-capable handles let synchronous-style ReadFile/
            // WriteFile run on the IOCP data plane; the flag is only forced
            // under `iocp` because without it the raw calls keep their
            // synchronous semantics.
            let handle = self.inner.CreateFileW(
                lpfilename,
                dwdesiredaccess,
                dwsharemode,
                lpsecurityattributes,
                dwcreationdisposition,
                dwflagsandattributes | FILE_FLAG_OVERLAPPED,
                htemplatefile,
            );
            if handle == INVALID_HANDLE_VALUE {
                // Some device names reject FILE_FLAG_OVERLAPPED; retry once
                // without it so genuine open failures still report correctly.
                return self.inner.CreateFileW(
                    lpfilename,
                    dwdesiredaccess,
                    dwsharemode,
                    lpsecurityattributes,
                    dwcreationdisposition,
                    dwflagsandattributes,
                    htemplatefile,
                );
            }
            let file_type = unsafe { GetFileType(handle) };
            if file_type == FILE_TYPE_DISK || file_type == FILE_TYPE_PIPE {
                _ = crate::net::operator::OVERLAPPED_HANDLES.insert(handle as usize);
                return handle;
            }
            // Character devices (consoles) and unknown types cannot tolerate
            // the overlapped flag — a synchronous ReadFile/WriteFile on such
            // a handle fails with ERROR_INVALID_PARAMETER — so reopen them
            // without it.
            _ = unsafe { (*crate::common::constants::windows::CloseHandle)(handle) };
            self.inner.CreateFileW(
                lpfilename,
                dwdesiredaccess,
                dwsharemode,
                lpsecurityattributes,
                dwcreationdisposition,
                dwflagsandattributes,
                htemplatefile,
            )
        }
        #[cfg(not(feature = "iocp"))]
        {
            self.inner.CreateFileW(
                lpfilename,
                dwdesiredaccess,
                dwsharemode,
                lpsecurityattributes,
                dwcreationdisposition,
                dwflagsandattributes,
                htemplatefile,
            )
        }
    }
}

impl_raw!(RawCreateFileWSyscall, CreateFileWSyscall,
    CreateFileW(
        lpfilename: PCWSTR,
        dwdesiredaccess: c_uint,
        dwsharemode: FILE_SHARE_MODE,
        lpsecurityattributes: *const SECURITY_ATTRIBUTES,
        dwcreationdisposition: FILE_CREATION_DISPOSITION,
        dwflagsandattributes: FILE_FLAGS_AND_ATTRIBUTES,
        htemplatefile: HANDLE
    ) -> HANDLE
);
