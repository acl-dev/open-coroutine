//! Original (unhooked) entry points for APIs patched by `open-coroutine-hook`
//! on Windows. Each item resolves once per process: the minhook trampoline
//! registered in the parent module's `REAL_SYSCALLS` registry first, then the
//! direct `windows_sys` import — correct whether or not a hook is installed.
//!
//! Signatures mirror the real `windows_sys` declarations so the fallback
//! coerces.

#![allow(non_upper_case_globals)]

#[cfg(target_env = "gnu")]
use std::ffi::c_int;
use std::ffi::c_void;
use std::sync::LazyLock;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Networking::WinSock::{
    FD_SET, LPCONDITIONPROC, LPWSAOVERLAPPED_COMPLETION_ROUTINE, SEND_RECV_FLAGS, SOCKADDR, SOCKET,
    TIMEVAL, WINSOCK_SHUTDOWN_HOW, WINSOCK_SOCKET_TYPE, WSABUF, WSAEVENT, WSAPOLLFD,
    WSAPROTOCOL_INFOW,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_CREATION_DISPOSITION, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_MODE,
    SET_FILE_POINTER_MOVE_METHOD,
};
#[cfg(any(target_arch = "x86_64", target_arch = "arm64ec"))]
use windows_sys::Win32::System::Diagnostics::Debug::{
    CONTEXT, IMAGE_RUNTIME_FUNCTION_ENTRY, KNONVOLATILE_CONTEXT_POINTERS,
    RTL_VIRTUAL_UNWIND_HANDLER_TYPE, UNWIND_HISTORY_TABLE,
};
use windows_sys::Win32::System::IO::OVERLAPPED;
#[cfg(any(target_arch = "x86_64", target_arch = "arm64ec"))]
use windows_sys::Win32::System::Kernel::EXCEPTION_ROUTINE;
use windows_sys::core::{BOOL, PCSTR, PCWSTR, PSTR};

macro_rules! impl_real_syscall {
    ($($mod_name:ident)::+, $name:ident($($arg:ident : $arg_type:ty),* $(,)?) -> $result:ty) => {
        #[doc = concat!("Original `", stringify!($($mod_name)::*), "::", stringify!($name), "` entry point.")]
        pub static $name: LazyLock<unsafe extern "system" fn($($arg_type),*) -> $result> =
            LazyLock::new(|| {
                match $crate::common::constants::real_syscall_ptr(
                    $crate::common::constants::SyscallName::$name,
                ) {
                    Some(ptr) => unsafe {
                        std::mem::transmute::<
                            usize,
                            unsafe extern "system" fn($($arg_type),*) -> $result,
                        >(ptr)
                    },
                    None => $($mod_name)::*::$name,
                }
            });
    };
}

impl_real_syscall!(
    windows_sys::Win32::System::Threading,
    Sleep(dw_milliseconds: u32) -> ()
);
impl_real_syscall!(
    windows_sys::Win32::Storage::FileSystem,
    CreateFileW(
        lpfilename: PCWSTR,
        dwdesiredaccess: u32,
        dwsharemode: FILE_SHARE_MODE,
        lpsecurityattributes: *const SECURITY_ATTRIBUTES,
        dwcreationdisposition: FILE_CREATION_DISPOSITION,
        dwflagsandattributes: FILE_FLAGS_AND_ATTRIBUTES,
        htemplatefile: HANDLE,
    ) -> HANDLE
);
impl_real_syscall!(
    windows_sys::Win32::Storage::FileSystem,
    SetFilePointerEx(
        hfile: HANDLE,
        lidistancetomove: i64,
        lpnewfilepointer: *mut i64,
        dwmovemethod: SET_FILE_POINTER_MOVE_METHOD,
    ) -> BOOL
);
impl_real_syscall!(
    windows_sys::Win32::Storage::FileSystem,
    WriteFile(
        hfile: HANDLE,
        lpbuffer: *const u8,
        nnumberofbytestowrite: u32,
        lpnumberofbyteswritten: *mut u32,
        lpoverlapped: *mut OVERLAPPED,
    ) -> BOOL
);
impl_real_syscall!(
    windows_sys::Win32::Storage::FileSystem,
    ReadFile(
        hfile: HANDLE,
        lpbuffer: *mut u8,
        nnumberofbytestoread: u32,
        lpnumberofbytesread: *mut u32,
        lpoverlapped: *mut OVERLAPPED,
    ) -> BOOL
);
impl_real_syscall!(
    windows_sys::Win32::Foundation,
    CloseHandle(hobject: HANDLE) -> BOOL
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    accept(fd: SOCKET, address: *mut SOCKADDR, address_len: *mut i32) -> SOCKET
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    WSAAccept(
        fd: SOCKET,
        address: *mut SOCKADDR,
        address_len: *mut i32,
        lpfncondition: LPCONDITIONPROC,
        dwcallbackdata: usize,
    ) -> SOCKET
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    closesocket(s: SOCKET) -> i32
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    connect(fd: SOCKET, address: *const SOCKADDR, len: i32) -> i32
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    ioctlsocket(fd: SOCKET, cmd: i32, argp: *mut u32) -> i32
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    WSAIoctl(
        s: SOCKET,
        dwiocontrolcode: u32,
        lpvinbuffer: *const c_void,
        cbinbuffer: u32,
        lpvoutbuffer: *mut c_void,
        cboutbuffer: u32,
        lpcbbytesreturned: *mut u32,
        lpoverlapped: *mut OVERLAPPED,
        lpcompletionroutine: LPWSAOVERLAPPED_COMPLETION_ROUTINE,
    ) -> i32
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    WSAEventSelect(s: SOCKET, heventobject: WSAEVENT, lnetworkevents: i32) -> i32
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    WSADuplicateSocketW(s: SOCKET, dwprocessid: u32, lpprotocolinfo: *mut WSAPROTOCOL_INFOW) -> i32
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    listen(fd: SOCKET, backlog: i32) -> i32
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    recv(fd: SOCKET, buf: PSTR, len: i32, flags: SEND_RECV_FLAGS) -> i32
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    send(fd: SOCKET, buf: PCSTR, len: i32, flags: SEND_RECV_FLAGS) -> i32
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    shutdown(fd: SOCKET, how: WINSOCK_SHUTDOWN_HOW) -> i32
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    socket(domain: i32, ty: WINSOCK_SOCKET_TYPE, protocol: i32) -> SOCKET
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    setsockopt(socket: SOCKET, level: i32, name: i32, value: PCSTR, option_len: i32) -> i32
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    WSARecv(
        fd: SOCKET,
        buf: *const WSABUF,
        dwbuffercount: u32,
        lpnumberofbytesrecvd: *mut u32,
        lpflags: *mut u32,
        lpoverlapped: *mut OVERLAPPED,
        lpcompletionroutine: LPWSAOVERLAPPED_COMPLETION_ROUTINE,
    ) -> i32
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    WSASend(
        fd: SOCKET,
        buf: *const WSABUF,
        dwbuffercount: u32,
        lpnumberofbytessent: *mut u32,
        dwflags: u32,
        lpoverlapped: *mut OVERLAPPED,
        lpcompletionroutine: LPWSAOVERLAPPED_COMPLETION_ROUTINE,
    ) -> i32
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    WSASocketW(
        domain: i32,
        ty: i32,
        protocol: i32,
        lpprotocolinfo: *const WSAPROTOCOL_INFOW,
        g: u32,
        dw_flags: u32,
    ) -> SOCKET
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    select(
        nfds: i32,
        readfds: *mut FD_SET,
        writefds: *mut FD_SET,
        errorfds: *mut FD_SET,
        timeout: *const TIMEVAL,
    ) -> i32
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    WSAPoll(fds: *mut WSAPOLLFD, nfds: u32, timeout: i32) -> i32
);
impl_real_syscall!(
    windows_sys::Win32::System::Threading,
    WaitOnAddress(
        address: *const c_void,
        compareaddress: *const c_void,
        addresssize: usize,
        dwmilliseconds: u32,
    ) -> BOOL
);
impl_real_syscall!(
    windows_sys::Win32::System::Diagnostics::Debug,
    RaiseException(
        dwexceptioncode: u32,
        dwexceptionflags: u32,
        nnumberofarguments: u32,
        lparguments: *const usize,
    ) -> ()
);
// `std::backtrace` frame walking on Windows: kernel32 forwarders to the
// ntdll unwind implementation. Signatures mirror the x86_64/arm64ec
// `windows_sys` declarations (aarch64 uses different entry types).
#[cfg(any(target_arch = "x86_64", target_arch = "arm64ec"))]
impl_real_syscall!(
    windows_sys::Win32::System::Diagnostics::Debug,
    RtlCaptureContext(contextrecord: *mut CONTEXT) -> ()
);
#[cfg(any(target_arch = "x86_64", target_arch = "arm64ec"))]
impl_real_syscall!(
    windows_sys::Win32::System::Diagnostics::Debug,
    RtlLookupFunctionEntry(
        controlpc: u64,
        imagebase: *mut u64,
        historytable: *mut UNWIND_HISTORY_TABLE,
    ) -> *mut IMAGE_RUNTIME_FUNCTION_ENTRY
);
#[cfg(any(target_arch = "x86_64", target_arch = "arm64ec"))]
impl_real_syscall!(
    windows_sys::Win32::System::Diagnostics::Debug,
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

#[cfg(target_env = "gnu")]
unsafe extern "C-unwind" {
    /// Direct link to libgcc's `_Unwind_RaiseException`, used only as the
    /// last-resort fallback when neither the hook registry nor
    /// `GetProcAddress` resolves it. `#[link_name]` avoids colliding with
    /// the static of the same name below.
    #[link_name = "_Unwind_RaiseException"]
    fn unwind_raise_exception(exception: *mut c_void) -> c_int;
}

/// Original `_Unwind_RaiseException` entry point on `windows-gnu` — the
/// Itanium C++ ABI unwinder behind `panic = "unwind"` (libgcc). The hosting
/// DLL name varies by toolchain (`libgcc_s_{seh,dw2,sjlj}-1.dll`), so
/// resolution is registry → `GetProcAddress` over the known module names →
/// the direct link, which the hook cdylib satisfies through its own libgcc
/// import.
#[cfg(target_env = "gnu")]
#[allow(clippy::used_underscore_items)]
pub static _Unwind_RaiseException: LazyLock<unsafe extern "C-unwind" fn(*mut c_void) -> c_int> =
    LazyLock::new(|| {
        let ptr = super::real_syscall_ptr(super::SyscallName::_Unwind_RaiseException).or_else(
            || unsafe {
                [
                    "libgcc_s_seh-1.dll",
                    "libgcc_s_dw2-1.dll",
                    "libgcc_s_sjlj-1.dll",
                ]
                .into_iter()
                .find_map(|module| {
                    let wide: Vec<u16> = module.encode_utf16().chain([0]).collect();
                    let module =
                        windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(wide.as_ptr());
                    if module.is_null() {
                        return None;
                    }
                    windows_sys::Win32::System::LibraryLoader::GetProcAddress(
                        module,
                        b"_Unwind_RaiseException\0".as_ptr(),
                    )
                    .map(|f| f as usize)
                })
            },
        );
        match ptr {
            Some(ptr) => unsafe {
                std::mem::transmute::<usize, unsafe extern "C-unwind" fn(*mut c_void) -> c_int>(ptr)
            },
            None => unwind_raise_exception,
        }
    });
