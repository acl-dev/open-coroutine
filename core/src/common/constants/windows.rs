//! Original (unhooked) entry points for APIs patched by `open-coroutine-hook`
//! on Windows. Each item resolves once per process: the minhook trampoline
//! registered in the parent module's `REAL_SYSCALLS` registry first, then the
//! direct `windows_sys` import — correct whether or not a hook is installed.
//!
//! Signatures mirror the real `windows_sys` declarations so the fallback
//! coerces.

#![allow(non_upper_case_globals)]

use once_cell::sync::Lazy;
use std::ffi::c_void;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Networking::WinSock::{
    FD_SET, LPCONDITIONPROC, LPWSAOVERLAPPED_COMPLETION_ROUTINE, SEND_RECV_FLAGS, SOCKADDR, SOCKET,
    TIMEVAL, WINSOCK_SHUTDOWN_HOW, WINSOCK_SOCKET_TYPE, WSABUF, WSAPOLLFD, WSAPROTOCOL_INFOW,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_CREATION_DISPOSITION, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_MODE,
    SET_FILE_POINTER_MOVE_METHOD,
};
use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, PVECTORED_EXCEPTION_HANDLER};
use windows_sys::Win32::System::IO::{OVERLAPPED, OVERLAPPED_ENTRY};
use windows_sys::Win32::System::SystemInformation::SYSTEM_INFO;
use windows_sys::core::{BOOL, PCSTR, PCWSTR, PSTR};

macro_rules! impl_real_syscall {
    ($($mod_name:ident)::+, $name:ident($($arg:ident : $arg_type:ty),* $(,)?) -> $result:ty) => {
        #[doc = concat!("Original `", stringify!($($mod_name)::*), "::", stringify!($name), "` entry point.")]
        pub static $name: Lazy<unsafe extern "system" fn($($arg_type),*) -> $result> =
            Lazy::new(|| {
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
    windows_sys::Win32::Networking::WinSock,
    AcceptEx(
        slistensocket: SOCKET,
        sacceptsocket: SOCKET,
        lpoutputbuffer: *mut c_void,
        dwreceivedatalength: u32,
        dwlocaladdresslength: u32,
        dwremoteaddresslength: u32,
        lpdwbytesreceived: *mut u32,
        lpoverlapped: *mut OVERLAPPED,
    ) -> BOOL
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    WSAGetLastError() -> i32
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    getpeername(s: SOCKET, name: *mut SOCKADDR, namelen: *mut i32) -> i32
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    getsockopt(s: SOCKET, level: i32, optname: i32, optval: PSTR, optlen: *mut i32) -> i32
);
impl_real_syscall!(
    windows_sys::Win32::System::IO,
    CreateIoCompletionPort(
        filehandle: HANDLE,
        existingcompletionport: HANDLE,
        completionkey: usize,
        numberofconcurrentthreads: u32,
    ) -> HANDLE
);
impl_real_syscall!(
    windows_sys::Win32::System::IO,
    GetQueuedCompletionStatusEx(
        completionport: HANDLE,
        lpcompletionportentries: *mut OVERLAPPED_ENTRY,
        ulcount: u32,
        ulnumentriesremoved: *mut u32,
        dwmilliseconds: u32,
        falertable: BOOL,
    ) -> BOOL
);
impl_real_syscall!(
    windows_sys::Win32::Storage::FileSystem,
    SetFileCompletionNotificationModes(filehandle: HANDLE, flags: u8) -> BOOL
);
impl_real_syscall!(
    windows_sys::Win32::Foundation,
    SetLastError(dwerrcode: u32) -> ()
);
impl_real_syscall!(
    windows_sys::Win32::System::Threading,
    OpenThread(dwdesiredaccess: u32, binherithandle: BOOL, dwthreadid: u32) -> HANDLE
);
impl_real_syscall!(
    windows_sys::Win32::System::Threading,
    SuspendThread(hthread: HANDLE) -> u32
);
impl_real_syscall!(
    windows_sys::Win32::System::Threading,
    ResumeThread(hthread: HANDLE) -> u32
);
impl_real_syscall!(
    windows_sys::Win32::System::Diagnostics::Debug,
    GetThreadContext(hthread: HANDLE, lpcontext: *mut CONTEXT) -> BOOL
);
impl_real_syscall!(
    windows_sys::Win32::System::Diagnostics::Debug,
    SetThreadContext(hthread: HANDLE, lpcontext: *const CONTEXT) -> BOOL
);
impl_real_syscall!(
    windows_sys::Win32::System::Diagnostics::Debug,
    AddVectoredExceptionHandler(first: u32, handler: PVECTORED_EXCEPTION_HANDLER) -> *mut c_void
);
impl_real_syscall!(
    windows_sys::Win32::System::SystemInformation,
    GetSystemInfo(lpsysteminfo: *mut SYSTEM_INFO) -> ()
);
impl_real_syscall!(
    windows_sys::Win32::System::Threading,
    GetCurrentThreadId() -> u32
);
impl_real_syscall!(
    windows_sys::Win32::System::Threading,
    GetCurrentThread() -> HANDLE
);
