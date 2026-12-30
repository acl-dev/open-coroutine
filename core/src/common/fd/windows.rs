use super::SystemFd;
use std::ffi::c_int;
use windows_sys::Win32::Networking::WinSock::{
    FIONBIO, SO_RCVTIMEO, SO_SNDTIMEO, SOL_SOCKET, WSAENOTSOCK, getsockopt,
};

pub(super) fn set_non_blocking_flag(fd: SystemFd, on: bool) -> bool {
    let mut argp = on.into();
    // `ioctlsocket` is hooked: go through the registered original entry point
    // so we do not re-enter the detour while already inside the syscall layer.
    // Cache bookkeeping lives in `super::set_non_blocking` / `set_blocking`.
    unsafe {
        (*crate::common::constants::windows::ioctlsocket)(fd.as_socket(), FIONBIO, &raw mut argp)
            == 0
    }
}

fn query_time_limit(fd: SystemFd, option: c_int) -> Option<u64> {
    let mut ms = 0;
    let mut len = c_int::try_from(size_of_val(&ms)).expect("overflow");
    if unsafe {
        getsockopt(
            fd.as_socket(),
            SOL_SOCKET,
            option,
            std::ptr::from_mut(&mut ms).cast(),
            &raw mut len,
        )
    } == -1
    {
        let error = std::io::Error::last_os_error();
        if Some(WSAENOTSOCK) == error.raw_os_error() {
            // not a socket
            return None;
        }
        panic!("getsockopt failed: {error}");
    }
    let mut time_limit = u64::try_from(ms)
        .expect("overflow")
        .saturating_mul(1_000_000);
    if 0 == time_limit {
        // 取消超时
        time_limit = u64::MAX;
    }
    Some(time_limit)
}

pub(super) fn query_send_time_limit(fd: SystemFd) -> Option<u64> {
    query_time_limit(fd, SO_SNDTIMEO)
}

pub(super) fn query_recv_time_limit(fd: SystemFd) -> Option<u64> {
    query_time_limit(fd, SO_RCVTIMEO)
}
