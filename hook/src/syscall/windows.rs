use std::ffi::{c_int, c_longlong, c_uint, c_void};
use std::io::Error;
use windows_sys::Win32::Foundation::{HANDLE, TRUE};
use windows_sys::Win32::Networking::WinSock::{
    FD_SET, IPPROTO, LPCONDITIONPROC, LPWSAOVERLAPPED_COMPLETION_ROUTINE, SEND_RECV_FLAGS,
    SOCKADDR, SOCKET, TIMEVAL, WINSOCK_SHUTDOWN_HOW, WINSOCK_SOCKET_TYPE, WSABUF, WSAEVENT,
    WSAPOLLFD, WSAPROTOCOL_INFOW,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_CREATION_DISPOSITION, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_MODE,
    SET_FILE_POINTER_MOVE_METHOD,
};
use windows_sys::Win32::System::IO::OVERLAPPED;
#[cfg(target_env = "gnu")]
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::SystemServices::{DLL_PROCESS_ATTACH, DLL_PROCESS_DETACH};
use windows_sys::core::{BOOL, PCSTR, PCWSTR, PSTR};

// check https://www.rustwiki.org.cn/en/reference/introduction.html for help information
#[allow(unused_macros)]
macro_rules! impl_hook {
    ( $module_name: expr, $field_name: ident, $syscall: ident($($arg: ident: $arg_type: ty),* $(,)?) -> $result: ty ) => {
        static $field_name: std::sync::OnceLock<extern "system" fn($($arg_type),*) -> $result> =
            std::sync::OnceLock::new();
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
            // The trampoline is resolved eagerly in `attach`; the dispatch
            // chain (and its facade gate) decides whether this call is
            // dispatched or bypassed to the real entry point.
            open_coroutine_core::syscall::$syscall($($arg),*)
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
        WSAIOCTL,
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
        ) -> c_int
    );
    impl_hook!(
        "ws2_32.dll",
        WSAEVENTSELECT,
        WSAEventSelect(s: SOCKET, heventobject: WSAEVENT, lnetworkevents: c_int) -> c_int
    );
    impl_hook!(
        "ws2_32.dll",
        WSADUPLICATESOCKETW,
        WSADuplicateSocketW(
            s: SOCKET,
            dwprocessid: u32,
            lpprotocolinfo: *mut WSAPROTOCOL_INFOW,
        ) -> c_int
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
    impl_hook!(
        "api-ms-win-core-synch-l1-2-0.dll",
        WAITONADDRESS,
        WaitOnAddress(
            address: *const c_void,
            compareaddress: *const c_void,
            addresssize: usize,
            dwmilliseconds: c_uint,
        ) -> BOOL
    );
    // SEH raise entry: `panic = "unwind"` reaches it through
    // `_CxxThrowException` on msvc; on gnu it covers Win32-raised SEH
    // exceptions (Rust panics there go through `_Unwind_RaiseException`,
    // hooked separately below).
    impl_hook!(
        "kernel32.dll",
        RAISEEXCEPTION,
        RaiseException(
            dwexceptioncode: u32,
            dwexceptionflags: u32,
            nnumberofarguments: u32,
            lparguments: *const usize,
        ) -> ()
    );
    // `std::backtrace` frame walking on Windows (x86_64/arm64ec only —
    // aarch64 uses different entry types).
    #[cfg(any(target_arch = "x86_64", target_arch = "arm64ec"))]
    impl_hook!(
        "kernel32.dll",
        RTLCAPTURECONTEXT,
        RtlCaptureContext(
            contextrecord: *mut windows_sys::Win32::System::Diagnostics::Debug::CONTEXT,
        ) -> ()
    );
    #[cfg(any(target_arch = "x86_64", target_arch = "arm64ec"))]
    impl_hook!(
        "kernel32.dll",
        RTLLOOKUPFUNCTIONENTRY,
        RtlLookupFunctionEntry(
            controlpc: u64,
            imagebase: *mut u64,
            historytable: *mut windows_sys::Win32::System::Diagnostics::Debug::UNWIND_HISTORY_TABLE,
        ) -> *mut windows_sys::Win32::System::Diagnostics::Debug::IMAGE_RUNTIME_FUNCTION_ENTRY
    );
    #[cfg(any(target_arch = "x86_64", target_arch = "arm64ec"))]
    impl_hook!(
        "kernel32.dll",
        RTLVIRTUALUNWIND,
        RtlVirtualUnwind(
            handlertype: windows_sys::Win32::System::Diagnostics::Debug::RTL_VIRTUAL_UNWIND_HANDLER_TYPE,
            imagebase: u64,
            controlpc: u64,
            functionentry: *const windows_sys::Win32::System::Diagnostics::Debug::IMAGE_RUNTIME_FUNCTION_ENTRY,
            contextrecord: *mut windows_sys::Win32::System::Diagnostics::Debug::CONTEXT,
            handlerdata: *mut *mut c_void,
            establisherframe: *mut u64,
            contextpointers: *mut windows_sys::Win32::System::Diagnostics::Debug::KNONVOLATILE_CONTEXT_POINTERS,
        ) -> windows_sys::Win32::System::Kernel::EXCEPTION_ROUTINE
    );
    #[cfg(target_env = "gnu")]
    hook_unwind_raise_exception();

    // Enable the hook
    unsafe { minhook::MinHook::enable_all_hooks() }
        .map_err(|_| Error::other("init all hooks failed !"))
}

/// `_Unwind_RaiseException` lives in the mingw libgcc DLL whose file name
/// varies by toolchain (`libgcc_s_{seh,dw2,sjlj}-1.dll`), so the module is
/// probed by name. When libgcc is linked statically there is no module to
/// patch and the hook is skipped — the facade still runs, just unhooked.
#[cfg(target_env = "gnu")]
fn hook_unwind_raise_exception() {
    let target = [
        "libgcc_s_seh-1.dll",
        "libgcc_s_dw2-1.dll",
        "libgcc_s_sjlj-1.dll",
    ]
    .into_iter()
    .find_map(|module| {
        let wide: Vec<u16> = module.encode_utf16().chain([0]).collect();
        // SAFETY: `wide` is NUL-terminated and outlives the call.
        let module = unsafe { GetModuleHandleW(wide.as_ptr()) };
        if module.is_null() {
            return None;
        }
        // SAFETY: `module` is a valid loaded-module handle.
        unsafe { GetProcAddress(module, b"_Unwind_RaiseException\0".as_ptr()) }.map(|f| f as usize)
    });
    let Some(target) = target else {
        return;
    };
    #[allow(non_snake_case, clippy::used_underscore_items)]
    extern "C-unwind" fn _Unwind_RaiseException(exception: *mut c_void) -> c_int {
        open_coroutine_core::syscall::_Unwind_RaiseException(exception)
    }
    // SAFETY: `target` is the libgcc entry point and the detour matches its
    // `extern "C" fn(*mut c_void) -> c_int` signature.
    if let Ok(original) =
        // SAFETY: see above.
        unsafe {
            minhook::MinHook::create_hook(
                target as *mut c_void,
                _Unwind_RaiseException as *mut c_void,
            )
        }
    {
        open_coroutine_core::common::constants::register_real_syscall(
            open_coroutine_core::common::constants::SyscallName::_Unwind_RaiseException,
            original as usize,
        );
    }
}
