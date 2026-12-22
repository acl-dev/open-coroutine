//! Original (unhooked) entry points for APIs patched by `open-coroutine-hook`
//! on Windows. Each item resolves once per process: the minhook trampoline
//! registered in the parent module's `REAL_SYSCALLS` registry first, then the
//! direct `windows_sys` import — correct whether or not a hook is installed.
//!
//! Signatures mirror the real `windows_sys` declarations so the fallback
//! coerces.

#![allow(non_upper_case_globals)]

use std::ffi::c_void;
use std::sync::LazyLock;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Networking::WinSock::{
    FD_SET, LPCONDITIONPROC, LPWSAOVERLAPPED_COMPLETION_ROUTINE, QOS, SEND_RECV_FLAGS, SOCKADDR,
    SOCKET, TIMEVAL, WINSOCK_SHUTDOWN_HOW, WINSOCK_SOCKET_TYPE, WSABUF, WSAPOLLFD,
    WSAPROTOCOL_INFOA, WSAPROTOCOL_INFOW,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_CREATION_DISPOSITION, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_MODE,
    SET_FILE_POINTER_MOVE_METHOD,
};
use windows_sys::Win32::System::IO::OVERLAPPED;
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
    WSASocketA(
        af: i32,
        ty: i32,
        protocol: i32,
        lpprotocolinfo: *const WSAPROTOCOL_INFOA,
        g: u32,
        dw_flags: u32,
    ) -> SOCKET
);
impl_real_syscall!(
    windows_sys::Win32::Networking::WinSock,
    WSAJoinLeaf(
        s: SOCKET,
        name: *const SOCKADDR,
        namelen: i32,
        lpcallerdata: *const WSABUF,
        lpcalleedata: *mut WSABUF,
        lpsqos: *const QOS,
        lpgqos: *const QOS,
        dwflags: u32,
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
