use std::ffi::{c_int, c_longlong, c_uint, c_void};
use std::io::Error;
use windows_sys::Win32::Foundation::{HANDLE, TRUE};
use windows_sys::Win32::Networking::WinSock::{
    FD_SET, IPPROTO, LPCONDITIONPROC, LPWSAOVERLAPPED_COMPLETION_ROUTINE, SEND_RECV_FLAGS,
    SOCKADDR, SOCKET, TIMEVAL, WINSOCK_SHUTDOWN_HOW, WINSOCK_SOCKET_TYPE, WSABUF, WSAPOLLFD,
    WSAPROTOCOL_INFOW,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_CREATION_DISPOSITION, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_MODE,
    SET_FILE_POINTER_MOVE_METHOD,
};
use windows_sys::Win32::System::IO::OVERLAPPED;
use windows_sys::Win32::System::SystemServices::{DLL_PROCESS_ATTACH, DLL_PROCESS_DETACH};
use windows_sys::core::{BOOL, PCSTR, PCWSTR, PSTR};

// check https://www.rustwiki.org.cn/en/reference/introduction.html for help information
#[allow(unused_macros)]
macro_rules! impl_hook {
    ( $module_name: expr, $field_name: ident, $syscall: ident($($arg: ident: $arg_type: ty),* $(,)?) -> $result: ty ) => {
        static $field_name: once_cell::sync::OnceCell<extern "system" fn($($arg_type),*) -> $result> =
            once_cell::sync::OnceCell::new();
        _ = $field_name.get_or_init(|| unsafe {
            let syscall: &str = open_coroutine_core::common::constants::SyscallName::$syscall.into();
            let ptr = minhook::MinHook::create_hook_api($module_name, syscall, $syscall as _)
                .unwrap_or_else(|_| panic!("hook {syscall} failed !"));
            assert!(!ptr.is_null(), "syscall \"{syscall}\" not found !");
            std::mem::transmute(ptr)
        });
        // Publish the trampoline so the Raw layer and internal callers (e.g.
        // the IOCP operator) reach the real syscall without re-entering
        // this detour.
        open_coroutine_core::common::constants::register_real_syscall(
            open_coroutine_core::common::constants::SyscallName::$syscall,
            (*$field_name.get().expect("hook init failed")) as usize,
        );
        #[allow(non_snake_case, suspicious_runtime_symbol_definitions)]
        extern "system" fn $syscall($($arg: $arg_type),*) -> $result {
            let fn_ptr = $field_name.get().unwrap_or_else(|| {
                panic!(
                    "hook {} failed !",
                    open_coroutine_core::common::constants::SyscallName::$syscall
                )
            });
            // Framework code under a re-entrancy guard must reach the real
            // syscall: a log record performs I/O whose symbols may themselves
            // be interposed (e.g. WriteFile), and re-entering the coroutine
            // dispatch there would emit another log record and recurse.
            if !open_coroutine_core::common::reentrancy::is_guarded()
                && ($crate::hook()
                    || open_coroutine_core::scheduler::SchedulableCoroutine::current().is_some()
                    || cfg!(feature = "ci"))
            {
                return open_coroutine_core::syscall::$syscall($($arg),*);
            }
            (fn_ptr)($($arg),*)
        }
    }
}

#[unsafe(no_mangle)]
#[allow(non_snake_case, clippy::missing_safety_doc)]
pub unsafe extern "system" fn DllMain(
    _module: *mut c_void,
    call_reason: u32,
    _reserved: *mut c_void,
) -> BOOL {
    // Preferably a thread should be created here instead, since as few
    // operations as possible should be performed within `DllMain`.
    if call_reason == DLL_PROCESS_ATTACH {
        // Called when the DLL is attached to the process.
        BOOL::from(unsafe { attach() }.is_ok())
    } else if call_reason == DLL_PROCESS_DETACH {
        // Called when the DLL is detached to the process.
        BOOL::from(unsafe { minhook::MinHook::disable_all_hooks() }.is_ok())
    } else {
        TRUE
    }
}

#[allow(clippy::too_many_lines)]
unsafe fn attach() -> std::io::Result<()> {
    // The following are supported syscall
    impl_hook!("kernel32.dll", SLEEP, Sleep(dw_milliseconds: u32) -> ());
    impl_hook!(
        "kernel32.dll",
        CREATEFILEW,
        CreateFileW(
            lpfilename: PCWSTR,
            dwdesiredaccess: c_uint,
            dwsharemode: FILE_SHARE_MODE,
            lpsecurityattributes: *const SECURITY_ATTRIBUTES,
            dwcreationdisposition: FILE_CREATION_DISPOSITION,
            dwflagsandattributes: FILE_FLAGS_AND_ATTRIBUTES,
            htemplatefile: HANDLE,
        ) -> HANDLE
    );
    // CloseHandle is hooked for IOCP handle-table cleanup only — it has no
    // async semantics, so the detour calls the real entry point directly and
    // never enters the syscall dispatch chain. Dispatch would be actively
    // harmful here: CloseHandle runs during thread/TLS teardown where the
    // coroutine TLS is already destroyed and `SchedulableCoroutine::current()`
    // would panic across the FFI boundary (observed as STATUS_STACK_BUFFER_OVERRUN
    // at process exit). See BUGS.md.
    _ = CLOSEHANDLE.get_or_init(|| unsafe {
        let ptr = minhook::MinHook::create_hook_api(
            "kernel32.dll",
            "CloseHandle",
            close_handle_detour as _,
        )
        .unwrap_or_else(|_| panic!("hook CloseHandle failed !"));
        assert!(!ptr.is_null(), "syscall \"CloseHandle\" not found !");
        open_coroutine_core::common::constants::register_real_syscall(
            open_coroutine_core::common::constants::SyscallName::CloseHandle,
            ptr as usize,
        );
        std::mem::transmute(ptr)
    });
    impl_hook!(
        "kernel32.dll",
        READFILE,
        ReadFile(
            hfile: HANDLE,
            lpbuffer: *mut u8,
            nnumberofbytestoread: u32,
            lpnumberofbytesread: *mut u32,
            lpoverlapped: *mut OVERLAPPED,
        ) -> BOOL
    );
    impl_hook!(
        "kernel32.dll",
        WRITEFILE,
        WriteFile(
            hfile: HANDLE,
            lpbuffer: *const u8,
            nnumberofbytestowrite: u32,
            lpnumberofbyteswritten: *mut u32,
            lpoverlapped: *mut OVERLAPPED,
        ) -> BOOL
    );
    impl_hook!(
        "kernel32.dll",
        SETFILEPOINTEREX,
        SetFilePointerEx(
            hfile: HANDLE,
            lidistancetomove: c_longlong,
            lpnewfilepointer: *mut c_longlong,
            dwmovemethod: SET_FILE_POINTER_MOVE_METHOD,
        ) -> BOOL
    );
    impl_hook!(
        "ws2_32.dll",
        ACCEPT,
        accept(fd: SOCKET, address: *mut SOCKADDR, address_len: *mut c_int) -> SOCKET
    );
    impl_hook!(
        "ws2_32.dll",
        WSAACCEPT,
        WSAAccept(
            fd: SOCKET,
            address: *mut SOCKADDR,
            address_len: *mut c_int,
            lpfncondition: LPCONDITIONPROC,
            dwcallbackdata: usize,
        ) -> SOCKET
    );
    impl_hook!(
        "ws2_32.dll",
        CONNECT,
        connect(fd: SOCKET, address: *const SOCKADDR, len: c_int) -> c_int
    );
    impl_hook!("ws2_32.dll", CLOSESOCKET, closesocket(s: SOCKET) -> c_int);
    impl_hook!(
        "ws2_32.dll",
        IOCTLSOCKET,
        ioctlsocket(fd: SOCKET, cmd: c_int, argp: *mut c_uint) -> c_int
    );
    impl_hook!(
        "ws2_32.dll",
        LISTEN,
        listen(fd: SOCKET, backlog: c_int) -> c_int
    );
    impl_hook!(
        "ws2_32.dll",
        RECV,
        recv(fd: SOCKET, buf: PSTR, len: c_int, flags: SEND_RECV_FLAGS) -> c_int
    );
    impl_hook!(
        "ws2_32.dll",
        SEND,
        send(fd: SOCKET, buf: PCSTR, len: c_int, flags: SEND_RECV_FLAGS) -> c_int
    );
    impl_hook!(
        "ws2_32.dll",
        SHUTDOWN,
        shutdown(fd: SOCKET, how: WINSOCK_SHUTDOWN_HOW) -> c_int
    );
    impl_hook!(
        "ws2_32.dll",
        SOCKET,
        socket(domain: c_int, ty: WINSOCK_SOCKET_TYPE, protocol: IPPROTO) -> SOCKET
    );
    impl_hook!(
        "ws2_32.dll",
        SETSOCKOPT,
        setsockopt(
            socket: SOCKET,
            level: c_int,
            name: c_int,
            value: PSTR,
            option_len: c_int,
        ) -> c_int
    );
    impl_hook!(
        "ws2_32.dll",
        WSARECV,
        WSARecv(
            fd: SOCKET,
            buf: *const WSABUF,
            dwbuffercount: c_uint,
            lpnumberofbytesrecvd: *mut c_uint,
            lpflags: *mut c_uint,
            lpoverlapped: *mut OVERLAPPED,
            lpcompletionroutine: LPWSAOVERLAPPED_COMPLETION_ROUTINE,
        ) -> c_int
    );
    impl_hook!(
        "ws2_32.dll",
        WSASEND,
        WSASend(
            fd: SOCKET,
            buf: *const WSABUF,
            dwbuffercount: c_uint,
            lpnumberofbytessent: *mut c_uint,
            dwflags: c_uint,
            lpoverlapped: *mut OVERLAPPED,
            lpcompletionroutine: LPWSAOVERLAPPED_COMPLETION_ROUTINE,
        ) -> c_int
    );
    impl_hook!(
        "ws2_32.dll",
        WSASOCKETW,
        WSASocketW(
            domain: c_int,
            ty: WINSOCK_SOCKET_TYPE,
            protocol: IPPROTO,
            lpprotocolinfo: *const WSAPROTOCOL_INFOW,
            g: c_uint,
            dw_flags: c_uint,
        ) -> SOCKET
    );
    impl_hook!(
        "ws2_32.dll",
        SELECT,
        select(
            nfds: c_int,
            readfds: *mut FD_SET,
            writefds: *mut FD_SET,
            errorfds: *mut FD_SET,
            timeout: *mut TIMEVAL,
        ) -> c_int
    );
    impl_hook!(
        "ws2_32.dll",
        WSAPOLL,
        WSAPoll(fds: *mut WSAPOLLFD, nfds: c_uint, timeout: c_int) -> c_int
    );
    // NOTE: unhook WaitOnAddress due to stack overflow or bug
    // impl_hook!("api-ms-win-core-synch-l1-2-0.dll", WAITONADDRESS, WaitOnAddress(address: *const c_void, compareaddress: *const c_void, addresssize: usize, dwmilliseconds: c_uint) -> BOOL);

    // Enable the hook
    unsafe { minhook::MinHook::enable_all_hooks() }
        .map_err(|_| Error::other("init all hooks failed !"))
}

static CLOSEHANDLE: once_cell::sync::OnceCell<extern "system" fn(HANDLE) -> BOOL> =
    once_cell::sync::OnceCell::new();

#[allow(non_snake_case)]
extern "system" fn close_handle_detour(hobject: HANDLE) -> BOOL {
    let fn_ptr = CLOSEHANDLE
        .get()
        .unwrap_or_else(|| panic!("hook CloseHandle failed !"));
    let ret = fn_ptr(hobject);
    if ret != 0 {
        // A recycled HANDLE value must not be mistaken for an overlapped
        // file later; only `Lazy` statics are touched so this stays safe
        // during TLS teardown.
        #[cfg(feature = "iocp")]
        open_coroutine_core::net::forget_overlapped_handle(hobject as usize);
    }
    ret
}
