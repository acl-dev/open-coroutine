use crate::common::constants::{SyscallName, windows};
use crate::common::{get_timeout_time, now};
use crate::impl_display_by_debug;
use dashmap::DashSet;
use once_cell::sync::{Lazy, OnceCell};
use std::ffi::{c_int, c_longlong, c_uint, c_void};
use std::io::{Error, ErrorKind};
use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    ERROR_INVALID_PARAMETER, ERROR_IO_PENDING, FALSE, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
    RtlNtStatusToDosError,
};
use windows_sys::Win32::Networking::WinSock::{
    AF_INET, AF_INET6, AcceptEx, IN_ADDR, IN6_ADDR, INVALID_SOCKET, LPCONDITIONPROC,
    LPWSAOVERLAPPED_COMPLETION_ROUTINE, SEND_RECV_FLAGS, SIO_GET_EXTENSION_FUNCTION_POINTER,
    SO_ERROR, SO_PROTOCOL_INFO, SO_TYPE, SO_UPDATE_ACCEPT_CONTEXT, SO_UPDATE_CONNECT_CONTEXT,
    SOCK_STREAM, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6, SOCKET, SOCKET_ERROR, SOL_SOCKET,
    WSA_FLAG_OVERLAPPED, WSA_IO_PENDING, WSABUF, WSAEINPROGRESS, WSAEINVAL, WSAENETDOWN,
    WSAGetLastError, WSAID_CONNECTEX, WSAIoctl, WSAPROTOCOL_INFOW, bind, getsockopt,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_CURRENT, SetFileCompletionNotificationModes};
use windows_sys::Win32::System::IO::{
    CreateIoCompletionPort, GetQueuedCompletionStatusEx, OVERLAPPED, OVERLAPPED_ENTRY,
};
use windows_sys::Win32::System::WindowsProgramming::FILE_SKIP_SET_EVENT_ON_HANDLE;
use windows_sys::core::{PCSTR, PSTR};

#[cfg(test)]
mod tests;

/// The overlapped struct we actually used for IOCP.
#[repr(C)]
#[derive(educe::Educe)]
#[educe(Debug)]
pub(crate) struct Overlapped {
    /// The base [`OVERLAPPED`].
    #[educe(Debug(ignore))]
    base: OVERLAPPED,
    from_fd: SOCKET,
    pub token: u64,
    syscall_name: SyscallName,
    socket: SOCKET,
    pub result: c_longlong,
    /// Owned `WSABUF` storage for single-buffer `recv`/`send` operations.
    /// Must stay alive until the IOCP completion is dequeued.
    #[educe(Debug(ignore))]
    wsabuf: WSABUF,
    /// Owned `lpflags` storage for `recv`/`send` operations.
    #[educe(Debug(ignore))]
    flags: c_uint,
    /// Owned buffer for `AcceptEx` local/remote address output.
    /// Sized for IPv6 (`2 * (sizeof(SOCKADDR_IN6) + 16)`).
    /// Must stay alive until the IOCP completion is dequeued.
    #[educe(Debug(ignore))]
    accept_buf: [u8; 128],
    /// Owned storage for the `lpNumberOfBytesRead`/`lpNumberOfBytesWritten`
    /// out-parameter of file operations. Must stay alive until the IOCP
    /// completion is dequeued.
    #[educe(Debug(ignore))]
    transferred: u32,
}

impl Default for Overlapped {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

impl_display_by_debug!(Overlapped);

/// Sockets that support overlapped I/O: created through `socket`/`WSASocketW`
/// with `WSA_FLAG_OVERLAPPED`, or accepted via `AcceptEx`. Overlapped
/// operations submitted for any other socket are rejected so the caller can
/// fall back to the NIO path.
pub(crate) static OVERLAPPED_SOCKETS: Lazy<DashSet<SOCKET>> = Lazy::new(DashSet::new);

/// Sockets already associated with an open-coroutine IOCP port. A socket can
/// only be bound to one completion port; this distinguishes "already bound to
/// us" (duplicate bind, safe to proceed) from "bound elsewhere" such as the
/// mio selector's port (completions would be delivered where we never look).
pub(crate) static BOUND_SOCKETS: Lazy<DashSet<SOCKET>> = Lazy::new(DashSet::new);

/// File/device handles opened with `FILE_FLAG_OVERLAPPED` by the hooked
/// `CreateFileW`, stored as `usize` because raw `HANDLE` pointers are not
/// `Sync`. Synchronous-style `ReadFile`/`WriteFile` calls on these handles
/// must be submitted as overlapped operations because the real API rejects a
/// NULL `lpOverlapped` on overlapped handles.
pub(crate) static OVERLAPPED_HANDLES: Lazy<DashSet<usize>> = Lazy::new(DashSet::new);

#[repr(C)]
#[derive(Debug)]
pub(crate) struct Operator<'o> {
    cpu: usize,
    iocp: HANDLE,
    entering: AtomicBool,
    phantom_data: PhantomData<&'o Overlapped>,
}

impl<'o> Operator<'o> {
    pub(crate) fn new(cpu: usize) -> std::io::Result<Self> {
        let iocp =
            unsafe { CreateIoCompletionPort(INVALID_HANDLE_VALUE, std::ptr::null_mut(), 0, 0) };
        if iocp.is_null() {
            return Err(Error::last_os_error());
        }
        Ok(Self {
            cpu,
            iocp,
            entering: AtomicBool::new(false),
            phantom_data: PhantomData,
        })
    }

    /// Associates a new `HANDLE` to this I/O completion port.
    ///
    /// This function will associate the given handle to this port with the
    /// given `token` to be returned in status messages whenever it receives a
    /// notification.
    ///
    /// Any object which is convertible to a `HANDLE` via the `AsRawHandle`
    /// trait can be provided to this function, such as `std::fs::File` and
    /// friends.
    fn add_handle(&self, handle: HANDLE) -> std::io::Result<()> {
        unsafe {
            let ret = CreateIoCompletionPort(handle, self.iocp, self.cpu, 0);
            if ret.is_null() {
                let err = WSAGetLastError();
                if ERROR_INVALID_PARAMETER == TryInto::<u32>::try_into(err).expect("overflow") {
                    // duplicate bind: only safe when the socket is already
                    // bound to one of our IOCP ports.
                    if BOUND_SOCKETS.contains(&(handle as SOCKET)) {
                        return Ok(());
                    }
                    return Err(Error::new(
                        ErrorKind::WouldBlock,
                        "socket is bound to another completion port",
                    ));
                }
                return Err(Error::last_os_error());
            }
            debug_assert_eq!(ret, self.iocp);
            _ = BOUND_SOCKETS.insert(handle as SOCKET);
            if SetFileCompletionNotificationModes(
                handle,
                u8::try_from(FILE_SKIP_SET_EVENT_ON_HANDLE).expect("overflow"),
            ) == 0
            {
                return Err(Error::last_os_error());
            }
        }
        Ok(())
    }

    pub(crate) fn select(
        &self,
        timeout: Option<Duration>,
        want: usize,
    ) -> std::io::Result<(usize, Vec<Overlapped>, Option<Duration>)> {
        if self
            .entering
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return Ok((0, Vec::new(), timeout));
        }
        let result = self.do_select(timeout, want);
        self.entering.store(false, Ordering::Release);
        result
    }

    #[allow(clippy::cast_ptr_alignment)]
    fn do_select(
        &self,
        timeout: Option<Duration>,
        want: usize,
    ) -> std::io::Result<(usize, Vec<Overlapped>, Option<Duration>)> {
        let start_time = Instant::now();
        let timeout_time = timeout.map_or(u64::MAX, get_timeout_time);
        let mut cq = Vec::new();
        loop {
            let left_ns = timeout_time.saturating_sub(now());
            if left_ns == 0 {
                break;
            }
            let mut entries: Vec<OVERLAPPED_ENTRY> = Vec::with_capacity(1024);
            let uninit = entries.spare_capacity_mut();
            let mut recv_count = 0;
            unsafe {
                let ret = GetQueuedCompletionStatusEx(
                    self.iocp,
                    uninit.as_mut_ptr().cast(),
                    uninit.len().try_into().expect("overflow"),
                    &raw mut recv_count,
                    left_ns
                        .saturating_div(1_000_000)
                        .try_into()
                        .unwrap_or(u32::MAX),
                    0,
                );
                if FALSE == ret {
                    let e = Error::last_os_error();
                    if ErrorKind::TimedOut == e.kind() {
                        continue;
                    }
                    return Err(e);
                }
                entries.set_len(recv_count as _);
                for entry in entries {
                    let mut cqe = Box::from_raw(entry.lpOverlapped.cast::<Overlapped>());
                    // resolve completed read/write tasks
                    cqe.result = match cqe.syscall_name {
                        SyscallName::accept | SyscallName::WSAAccept => {
                            if (*windows::setsockopt)(
                                cqe.socket,
                                SOL_SOCKET,
                                SO_UPDATE_ACCEPT_CONTEXT,
                                std::ptr::from_ref(&cqe.from_fd).cast(),
                                c_int::try_from(size_of::<SOCKET>()).expect("overflow"),
                            ) == 0
                            {
                                cqe.socket.try_into().expect("result overflow")
                            } else {
                                -c_longlong::from(WSAENETDOWN)
                            }
                        }
                        SyscallName::recv
                        | SyscallName::WSARecv
                        | SyscallName::send
                        | SyscallName::WSASend => entry.dwNumberOfBytesTransferred.into(),
                        SyscallName::connect => {
                            // ConnectEx reports success/failure only through
                            // the socket error slot; SO_ERROR also resets it.
                            let mut err = 0;
                            let mut optlen = c_int::try_from(size_of_val(&err)).expect("overflow");
                            if getsockopt(
                                cqe.from_fd,
                                SOL_SOCKET,
                                SO_ERROR,
                                std::ptr::from_mut(&mut err).cast(),
                                &raw mut optlen,
                            ) != 0
                            {
                                -c_longlong::from(WSAGetLastError())
                            } else if err == 0 {
                                // Update the socket context so regular Winsock
                                // calls on the connected socket behave normally.
                                _ = (*windows::setsockopt)(
                                    cqe.from_fd,
                                    SOL_SOCKET,
                                    SO_UPDATE_CONNECT_CONTEXT,
                                    std::ptr::null(),
                                    0,
                                );
                                0
                            } else {
                                -c_longlong::from(err)
                            }
                        }
                        SyscallName::ReadFile | SyscallName::WriteFile => {
                            Self::file_cqe_result(&cqe, entry.dwNumberOfBytesTransferred)
                        }
                        // `error!` expands to nothing without the `log` feature,
                        // leaving `other` unused in that configuration.
                        #[allow(unused_variables)]
                        other => {
                            crate::error!("unsupported IOCP syscall {} completed", other);
                            -c_longlong::from(WSAEINVAL)
                        }
                    };
                    cq.push(*cqe);
                }
            }
            if cq.len() >= want {
                break;
            }
        }
        let cost = Instant::now().saturating_duration_since(start_time);
        Ok((cq.len(), cq, timeout.map(|t| t.saturating_sub(cost))))
    }

    /// Resolve a completed file operation: failures arrive as an NTSTATUS in
    /// `OVERLAPPED.Internal`, successes as the transferred byte count.
    /// Overlapped file I/O does not move the file position, so it is advanced
    /// here to match the synchronous semantics callers expect; the call fails
    /// silently on unpositioned handles such as pipes.
    fn file_cqe_result(cqe: &Overlapped, transferred: u32) -> c_longlong {
        let status = u32::try_from(cqe.base.Internal & 0xFFFF_FFFF)
            .expect("masked NTSTATUS")
            .cast_signed();
        // A synchronous ReadFile at EOF returns TRUE with zero bytes; the
        // overlapped completion reports the same condition as
        // STATUS_END_OF_FILE, which must not surface as an error.
        if status != 0 && status != windows_sys::Win32::Foundation::STATUS_END_OF_FILE {
            return -c_longlong::from(unsafe { RtlNtStatusToDosError(status) });
        }
        let bytes = c_longlong::from(transferred);
        if bytes > 0 {
            unsafe {
                _ = (*windows::SetFilePointerEx)(
                    cqe.from_fd as HANDLE,
                    bytes,
                    std::ptr::null_mut(),
                    FILE_CURRENT,
                );
            }
        }
        bytes
    }

    pub(crate) fn async_cancel(_user_data: u64) -> std::io::Result<()> {
        Err(Error::new(
            ErrorKind::Unsupported,
            "IOCP async_cancel is not implemented",
        ))
    }

    pub(crate) fn accept(
        &self,
        user_data: u64,
        fd: SOCKET,
        _address: *mut SOCKADDR,
        _address_len: *mut c_int,
    ) -> std::io::Result<()> {
        self.acceptex(user_data, fd, SyscallName::accept)
    }

    pub(crate) fn WSAAccept(
        &self,
        user_data: u64,
        fd: SOCKET,
        _address: *mut SOCKADDR,
        _address_len: *mut c_int,
        lpfncondition: LPCONDITIONPROC,
        _dwcallbackdata: usize,
    ) -> std::io::Result<()> {
        if lpfncondition.is_some() {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "the WSAAccept in Operator should be called without lpfncondition!",
            ));
        }
        self.acceptex(user_data, fd, SyscallName::WSAAccept)
    }

    fn acceptex(
        &self,
        user_data: u64,
        fd: SOCKET,
        syscall_name: SyscallName,
    ) -> std::io::Result<()> {
        unsafe {
            let mut sock_info: WSAPROTOCOL_INFOW = std::mem::zeroed();
            let mut sock_info_len = size_of::<WSAPROTOCOL_INFOW>()
                .try_into()
                .expect("sock_info_len overflow");
            if getsockopt(
                fd,
                SOL_SOCKET,
                SO_PROTOCOL_INFO,
                std::ptr::from_mut(&mut sock_info).cast(),
                &raw mut sock_info_len,
            ) != 0
            {
                return Err(Error::other("get socket info failed"));
            }
            self.add_handle(fd as HANDLE)?;
            let socket = (*windows::WSASocketW)(
                sock_info.iAddressFamily,
                sock_info.iSocketType,
                sock_info.iProtocol,
                &raw const sock_info,
                0,
                WSA_FLAG_OVERLAPPED,
            );
            if INVALID_SOCKET == socket {
                return Err(Error::other(format!("add {syscall_name} operation failed")));
            }
            // AcceptEx requires each address buffer to hold at least
            // sizeof(SOCKADDR_IN6) + 16 bytes; the output buffer must fit both
            // the local and remote addresses.
            let addr_len: u32 = (size_of::<SOCKADDR_IN6>() + 16)
                .try_into()
                .expect("addr_len overflow");
            let overlapped = Self::new_overlapped(user_data, fd, syscall_name);
            overlapped.socket = socket;
            overlapped.result = -c_longlong::from(WSAENETDOWN);
            _ = OVERLAPPED_SOCKETS.insert(socket);
            let ret = AcceptEx(
                fd,
                socket,
                overlapped.accept_buf.as_mut_ptr().cast(),
                0,
                addr_len,
                addr_len,
                std::ptr::null_mut(),
                std::ptr::from_mut(overlapped).cast(),
            );
            if ret == FALSE {
                let errno = WSAGetLastError();
                if WSA_IO_PENDING != errno {
                    // Reclaim the leaked overlapped and close the pending
                    // socket before reporting the error.
                    Self::reclaim(std::ptr::from_mut(overlapped));
                    // `closesocket` is hooked: use the registered original.
                    _ = (*windows::closesocket)(socket);
                    _ = OVERLAPPED_SOCKETS.remove(&socket);
                    return Err(Error::other(format!(
                        "add {syscall_name} operation failed with {errno}"
                    )));
                }
            }
            // `ret != FALSE` means the accept completed synchronously; a
            // completion packet is still queued to the IOCP either way.
        }
        Ok(())
    }

    fn new_overlapped(user_data: u64, fd: SOCKET, syscall_name: SyscallName) -> &'o mut Overlapped {
        let overlapped: &'o mut Overlapped = Box::leak(Box::default());
        overlapped.from_fd = fd;
        overlapped.token = user_data;
        overlapped.syscall_name = syscall_name;
        overlapped.result = -c_longlong::from(WSAEINPROGRESS);
        overlapped
    }

    /// Reclaim an [`Overlapped`] that was leaked by [`Self::new_overlapped`]
    /// but whose operation failed before being queued to the IOCP.
    unsafe fn reclaim(overlapped: *mut Overlapped) {
        unsafe { drop(Box::from_raw(overlapped)) };
    }

    pub(crate) fn recv(
        &self,
        user_data: u64,
        fd: SOCKET,
        buf: PSTR,
        len: c_int,
        flags: SEND_RECV_FLAGS,
    ) -> std::io::Result<()> {
        if !OVERLAPPED_SOCKETS.contains(&fd) {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "socket does not support overlapped I/O",
            ));
        }
        self.add_handle(fd as HANDLE)?;
        unsafe {
            let overlapped = Self::new_overlapped(user_data, fd, SyscallName::recv);
            overlapped.wsabuf = WSABUF {
                len: len.try_into().expect("len overflow"),
                buf: buf.cast(),
            };
            overlapped.flags = c_uint::try_from(flags).expect("overflow");
            // The WSABUF and lpflags live inside `overlapped`, which stays
            // alive until the IOCP completion is dequeued.
            if (*windows::WSARecv)(
                fd,
                std::ptr::from_ref(&overlapped.wsabuf),
                1,
                std::ptr::null_mut(),
                std::ptr::from_mut(&mut overlapped.flags),
                std::ptr::from_mut(overlapped).cast(),
                None,
            ) == SOCKET_ERROR
            {
                let errno = WSAGetLastError();
                if WSA_IO_PENDING != errno {
                    Self::reclaim(std::ptr::from_mut(overlapped));
                    return Err(Error::other(format!(
                        "add recv operation failed with {errno}"
                    )));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn WSARecv(
        &self,
        user_data: u64,
        fd: SOCKET,
        buf: *const WSABUF,
        dwbuffercount: c_uint,
        lpnumberofbytesrecvd: *mut c_uint,
        lpflags: *mut c_uint,
        lpoverlapped: *mut OVERLAPPED,
        lpcompletionroutine: LPWSAOVERLAPPED_COMPLETION_ROUTINE,
    ) -> std::io::Result<()> {
        if !lpoverlapped.is_null() {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "the WSARecv in Operator should be called without lpoverlapped!",
            ));
        }
        self.wsarecv(
            user_data,
            fd,
            buf,
            dwbuffercount,
            lpnumberofbytesrecvd,
            lpflags,
            lpcompletionroutine,
            SyscallName::WSARecv,
        )
    }

    fn wsarecv(
        &self,
        user_data: u64,
        fd: SOCKET,
        buf: *const WSABUF,
        dwbuffercount: c_uint,
        lpnumberofbytesrecvd: *mut c_uint,
        lpflags: *mut c_uint,
        lpcompletionroutine: LPWSAOVERLAPPED_COMPLETION_ROUTINE,
        syscall_name: SyscallName,
    ) -> std::io::Result<()> {
        if !OVERLAPPED_SOCKETS.contains(&fd) {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "socket does not support overlapped I/O",
            ));
        }
        self.add_handle(fd as HANDLE)?;
        unsafe {
            let overlapped = Self::new_overlapped(user_data, fd, syscall_name);
            // `buf`, `lpnumberofbytesrecvd` and `lpflags` are caller-owned and
            // must outlive the operation, matching the WSARecv contract.
            if (*windows::WSARecv)(
                fd,
                buf,
                dwbuffercount,
                lpnumberofbytesrecvd,
                lpflags,
                std::ptr::from_mut(overlapped).cast(),
                lpcompletionroutine,
            ) == SOCKET_ERROR
            {
                let errno = WSAGetLastError();
                if WSA_IO_PENDING != errno {
                    Self::reclaim(std::ptr::from_mut(overlapped));
                    return Err(Error::other(format!(
                        "add {syscall_name} operation failed with {errno}"
                    )));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn send(
        &self,
        user_data: u64,
        fd: SOCKET,
        buf: PCSTR,
        len: c_int,
        flags: SEND_RECV_FLAGS,
    ) -> std::io::Result<()> {
        if !OVERLAPPED_SOCKETS.contains(&fd) {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "socket does not support overlapped I/O",
            ));
        }
        self.add_handle(fd as HANDLE)?;
        unsafe {
            let overlapped = Self::new_overlapped(user_data, fd, SyscallName::send);
            overlapped.wsabuf = WSABUF {
                len: len.try_into().expect("len overflow"),
                buf: buf.cast_mut(),
            };
            overlapped.flags = c_uint::try_from(flags).expect("overflow");
            // The WSABUF and dwflags live inside `overlapped`, which stays
            // alive until the IOCP completion is dequeued.
            if (*windows::WSASend)(
                fd,
                std::ptr::from_ref(&overlapped.wsabuf),
                1,
                std::ptr::null_mut(),
                overlapped.flags,
                std::ptr::from_mut(overlapped).cast(),
                None,
            ) == SOCKET_ERROR
            {
                let errno = WSAGetLastError();
                if WSA_IO_PENDING != errno {
                    Self::reclaim(std::ptr::from_mut(overlapped));
                    return Err(Error::other(format!(
                        "add send operation failed with {errno}"
                    )));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn WSASend(
        &self,
        user_data: u64,
        fd: SOCKET,
        buf: *const WSABUF,
        dwbuffercount: c_uint,
        lpnumberofbytesrecvd: *mut c_uint,
        dwflags: c_uint,
        lpoverlapped: *mut OVERLAPPED,
        lpcompletionroutine: LPWSAOVERLAPPED_COMPLETION_ROUTINE,
    ) -> std::io::Result<()> {
        if !lpoverlapped.is_null() {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "the WSASend in Operator should be called without lpoverlapped!",
            ));
        }
        self.wsasend(
            user_data,
            fd,
            buf,
            dwbuffercount,
            lpnumberofbytesrecvd,
            dwflags,
            lpcompletionroutine,
            SyscallName::WSASend,
        )
    }

    fn wsasend(
        &self,
        user_data: u64,
        fd: SOCKET,
        buf: *const WSABUF,
        dwbuffercount: c_uint,
        lpnumberofbytesrecvd: *mut c_uint,
        dwflags: c_uint,
        lpcompletionroutine: LPWSAOVERLAPPED_COMPLETION_ROUTINE,
        syscall_name: SyscallName,
    ) -> std::io::Result<()> {
        if !OVERLAPPED_SOCKETS.contains(&fd) {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "socket does not support overlapped I/O",
            ));
        }
        self.add_handle(fd as HANDLE)?;
        unsafe {
            let overlapped = Self::new_overlapped(user_data, fd, syscall_name);
            // `buf` and `lpnumberofbytesrecvd` are caller-owned and must
            // outlive the operation, matching the WSASend contract.
            if (*windows::WSASend)(
                fd,
                buf,
                dwbuffercount,
                lpnumberofbytesrecvd,
                dwflags,
                std::ptr::from_mut(overlapped).cast(),
                lpcompletionroutine,
            ) == SOCKET_ERROR
            {
                let errno = WSAGetLastError();
                if WSA_IO_PENDING != errno {
                    Self::reclaim(std::ptr::from_mut(overlapped));
                    return Err(Error::other(format!(
                        "add {syscall_name} operation failed with {errno}"
                    )));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn connect(
        &self,
        user_data: u64,
        fd: SOCKET,
        address: *const SOCKADDR,
        len: c_int,
    ) -> std::io::Result<()> {
        if !OVERLAPPED_SOCKETS.contains(&fd) {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "socket does not support overlapped I/O",
            ));
        }
        unsafe {
            // ConnectEx is TCP-only; other protocols stay on the NIO path.
            let mut sock_type = 0;
            let mut optlen = c_int::try_from(size_of_val(&sock_type)).expect("overflow");
            if getsockopt(
                fd,
                SOL_SOCKET,
                SO_TYPE,
                std::ptr::from_mut(&mut sock_type).cast(),
                &raw mut optlen,
            ) != 0
                || sock_type != SOCK_STREAM
            {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "ConnectEx only supports TCP sockets",
                ));
            }
        }
        self.add_handle(fd as HANDLE)?;
        // ConnectEx requires a bound socket. Bind the wildcard address unless
        // the caller already bound one — in that case this call fails
        // harmlessly and ConnectEx keeps using the existing bind.
        unsafe {
            let family = (*address).sa_family;
            if AF_INET == family {
                let addr = SOCKADDR_IN {
                    sin_family: AF_INET,
                    sin_addr: IN_ADDR::default(),
                    ..SOCKADDR_IN::default()
                };
                _ = bind(
                    fd,
                    std::ptr::from_ref(&addr).cast(),
                    c_int::try_from(size_of::<SOCKADDR_IN>()).expect("overflow"),
                );
            } else if AF_INET6 == family {
                let addr = SOCKADDR_IN6 {
                    sin6_family: AF_INET6,
                    sin6_addr: IN6_ADDR::default(),
                    ..SOCKADDR_IN6::default()
                };
                _ = bind(
                    fd,
                    std::ptr::from_ref(&addr).cast(),
                    c_int::try_from(size_of::<SOCKADDR_IN6>()).expect("overflow"),
                );
            }
        }
        let Some(connectex) = connectex(fd) else {
            return Err(Error::other("ConnectEx is not available"));
        };
        unsafe {
            let overlapped = Self::new_overlapped(user_data, fd, SyscallName::connect);
            if connectex(
                fd,
                address,
                len,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::from_mut(overlapped).cast(),
            ) == FALSE
            {
                let errno = WSAGetLastError();
                if WSA_IO_PENDING != errno {
                    Self::reclaim(std::ptr::from_mut(overlapped));
                    return Err(Error::other(format!(
                        "add connect operation failed with {errno}"
                    )));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn ReadFile(
        &self,
        user_data: u64,
        hfile: HANDLE,
        buf: *mut u8,
        len: u32,
    ) -> std::io::Result<()> {
        self.file_op(user_data, hfile, buf, len, SyscallName::ReadFile, false)
    }

    pub(crate) fn WriteFile(
        &self,
        user_data: u64,
        hfile: HANDLE,
        buf: *const u8,
        len: u32,
    ) -> std::io::Result<()> {
        self.file_op(
            user_data,
            hfile,
            buf.cast_mut(),
            len,
            SyscallName::WriteFile,
            true,
        )
    }

    /// Submit a synchronous-style `ReadFile`/`WriteFile` as an overlapped
    /// operation. The real file position is resolved up front because
    /// overlapped operations take an explicit offset and do not move it;
    /// `do_select` advances the position once the completion arrives.
    fn file_op(
        &self,
        user_data: u64,
        hfile: HANDLE,
        buf: *mut u8,
        len: u32,
        syscall_name: SyscallName,
        write: bool,
    ) -> std::io::Result<()> {
        if !OVERLAPPED_HANDLES.contains(&(hfile as usize)) {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "handle does not support overlapped I/O",
            ));
        }
        self.add_handle(hfile)?;
        unsafe {
            // Unpositioned handles (pipes, devices) reject SetFilePointerEx;
            // their overlapped offset fields are ignored anyway.
            let mut pos = 0i64;
            let seekable =
                (*windows::SetFilePointerEx)(hfile, 0, std::ptr::from_mut(&mut pos), FILE_CURRENT)
                    != 0;
            let overlapped = Self::new_overlapped(user_data, hfile as SOCKET, syscall_name);
            if seekable {
                overlapped.base.Anonymous.Anonymous.Offset =
                    u32::try_from(pos & 0xFFFF_FFFF).expect("masked offset");
                overlapped.base.Anonymous.Anonymous.OffsetHigh =
                    u32::try_from((pos >> 32) & 0xFFFF_FFFF).expect("masked offset");
            }
            // `buf` and `overlapped.transferred` must outlive the operation:
            // the former is caller-owned per the ReadFile/WriteFile contract,
            // the latter lives inside `overlapped` until the completion is
            // dequeued.
            let ret = if write {
                (*windows::WriteFile)(
                    hfile,
                    buf.cast_const(),
                    len,
                    std::ptr::from_mut(&mut overlapped.transferred),
                    std::ptr::from_mut(overlapped).cast(),
                )
            } else {
                (*windows::ReadFile)(
                    hfile,
                    buf,
                    len,
                    std::ptr::from_mut(&mut overlapped.transferred),
                    std::ptr::from_mut(overlapped).cast(),
                )
            };
            if ret == 0 {
                let errno = GetLastError();
                if ERROR_IO_PENDING != errno {
                    crate::error!("file_op submit failed: {syscall_name} errno={errno}");
                    Self::reclaim(std::ptr::from_mut(overlapped));
                    return Err(Error::from_raw_os_error(errno.cast_signed()));
                }
            }
            // A synchronous completion (`ret != 0`) still queues an IOCP
            // packet because the handle is port-associated and was not opened
            // with FILE_SKIP_COMPLETION_PORT_ON_SUCCESS; queueing one
            // ourselves would deliver the same `Overlapped` twice and
            // double-free it on dequeue.
        }
        Ok(())
    }
}

type ConnectExFn = unsafe extern "system" fn(
    SOCKET,
    *const SOCKADDR,
    c_int,
    *mut c_void,
    u32,
    *mut u32,
    *mut OVERLAPPED,
) -> i32;

/// `ConnectEx` is a provider extension resolved once via
/// `SIO_GET_EXTENSION_FUNCTION_POINTER`; the pointer is system-wide, so the
/// first socket to ask caches it for everyone.
fn connectex(fd: SOCKET) -> Option<ConnectExFn> {
    static CONNECTEX: OnceCell<Option<ConnectExFn>> = OnceCell::new();
    *CONNECTEX.get_or_init(|| unsafe {
        let mut ptr: *mut c_void = std::ptr::null_mut();
        let mut returned = 0u32;
        if WSAIoctl(
            fd,
            SIO_GET_EXTENSION_FUNCTION_POINTER,
            std::ptr::from_ref(&WSAID_CONNECTEX).cast(),
            u32::try_from(size_of::<windows_sys::core::GUID>()).expect("overflow"),
            std::ptr::from_mut(&mut ptr).cast(),
            u32::try_from(size_of::<*mut c_void>()).expect("overflow"),
            &raw mut returned,
            std::ptr::null_mut(),
            None,
        ) == 0
            && usize::try_from(returned).unwrap_or(0) >= size_of::<*mut c_void>()
            && !ptr.is_null()
        {
            Some(std::mem::transmute::<*mut c_void, ConnectExFn>(ptr))
        } else {
            None
        }
    })
}
