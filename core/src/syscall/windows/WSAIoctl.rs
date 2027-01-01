use std::ffi::{c_int, c_void};
use windows_sys::Win32::Networking::WinSock::{LPWSAOVERLAPPED_COMPLETION_ROUTINE, SOCKET};
use windows_sys::Win32::System::IO::OVERLAPPED;

impl_unpreemptive_syscall!(
    WSAIoctlSyscall,
    WSAIoctlSyscallFacade -> NioWSAIoctlSyscall -> RawWSAIoctlSyscall
    impl_facade!(WSAIoctlSyscallFacade),
    NioWSAIoctlSyscall,
    impl_raw!(RawWSAIoctlSyscall),
    WSAIoctl(
        s: SOCKET,
        dwiocontrolcode: u32,
        lpvinbuffer: *const c_void,
        cbinbuffer: u32,
        lpvoutbuffer: *mut c_void,
        cboutbuffer: u32,
        lpcbbytesreturned: *mut u32,
        lpoverlapped: *mut OVERLAPPED,
        lpcompletionroutine: LPWSAOVERLAPPED_COMPLETION_ROUTINE
    ) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioWSAIoctlSyscall<I: WSAIoctlSyscall> {
    inner: I,
}

impl<I: WSAIoctlSyscall> WSAIoctlSyscall for NioWSAIoctlSyscall<I> {
    fn WSAIoctl(
        &self,
        s: SOCKET,
        dwiocontrolcode: u32,
        lpvinbuffer: *const c_void,
        cbinbuffer: u32,
        lpvoutbuffer: *mut c_void,
        cboutbuffer: u32,
        lpcbbytesreturned: *mut u32,
        lpoverlapped: *mut OVERLAPPED,
        lpcompletionroutine: LPWSAOVERLAPPED_COMPLETION_ROUTINE,
    ) -> c_int {
        let r = self.inner.WSAIoctl(
            s,
            dwiocontrolcode,
            lpvinbuffer,
            cbinbuffer,
            lpvoutbuffer,
            cboutbuffer,
            lpcbbytesreturned,
            lpoverlapped,
            lpcompletionroutine,
        );
        #[allow(clippy::cast_sign_loss)]
        let fionbio = windows_sys::Win32::Networking::WinSock::FIONBIO as u32;
        if r == 0
            && dwiocontrolcode == fionbio
            && !lpvinbuffer.is_null()
            && cbinbuffer >= u32::try_from(size_of::<u32>()).expect("overflow")
        {
            let on = unsafe { *lpvinbuffer.cast::<u32>() } != 0;
            crate::common::fd::set_is_non_blocking(s, on);
        }
        r
    }
}
