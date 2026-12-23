use super::Fd;
use dashmap::DashSet;
use std::ffi::c_int;
use std::sync::LazyLock;
use windows_sys::Win32::Networking::WinSock::{
    SO_RCVTIMEO, SO_SNDTIMEO, SO_TYPE, SOL_SOCKET, WSAENOTSOCK, getsockopt,
};

static NON_BLOCKING: LazyLock<DashSet<Fd>> = LazyLock::new(Default::default);

/// SOCKET values positively identified as sockets: recorded by the hook
/// detours on every socket-creating API (`socket`/`WSASocketW`/`WSASocketA`/
/// `WSAJoinLeaf`/`accept`/`WSAAccept`) and by the `getsockopt` probe fallback
/// in [`is_socket`]. Entries are dropped by [`super::remove_fd`] on
/// `closesocket` — Windows recycles socket values, so a stale entry would
/// misclassify the next tenant.
///
/// The hook DLL embeds its own copy of core: the detour writes this table in
/// the DLL's instance and the DLL's dispatch reads the same instance. The
/// exe-side copy stays empty and resolves every lookup through the probe.
static SOCKETS: LazyLock<DashSet<Fd>> = LazyLock::new(Default::default);

/// Record `fd` as a socket. Called by the hook detours after a successful
/// socket-creating call, and internally by [`is_socket`]'s probe fallback.
#[doc(hidden)]
pub fn mark_socket(fd: Fd) {
    _ = SOCKETS.insert(fd);
}

pub(super) fn remove_socket(fd: Fd) {
    _ = SOCKETS.remove(&fd);
}

pub(super) fn set_non_blocking_flag(fd: Fd, on: bool) -> bool {
    let non_blocking = is_non_blocking(fd);
    if non_blocking == on {
        return true;
    }
    let mut argp = on.into();
    // `ioctlsocket` is hooked: go through the registered original entry point
    // so we do not re-enter the detour while already inside the syscall layer.
    let result = unsafe {
        (*crate::common::constants::windows::ioctlsocket)(
            fd,
            windows_sys::Win32::Networking::WinSock::FIONBIO,
            &raw mut argp,
        ) == 0
    };
    if result {
        set_non_blocking_cache(fd, on);
    }
    result
}

pub(super) fn is_non_blocking(fd: Fd) -> bool {
    NON_BLOCKING.contains(&fd)
}

pub(super) fn is_socket(fd: Fd) -> bool {
    if SOCKETS.contains(&fd) {
        return true;
    }
    let mut ty = 0;
    let mut len = c_int::try_from(size_of_val(&ty)).expect("overflow");
    let is_socket = unsafe {
        getsockopt(
            fd,
            SOL_SOCKET,
            SO_TYPE,
            std::ptr::from_mut(&mut ty).cast(),
            &raw mut len,
        ) == 0
    };
    // Only positive results are cached: SOCKET values are recycled, so a
    // cached negative could go stale if the value is reused by a socket
    // created through an untracked path.
    if is_socket {
        mark_socket(fd);
    }
    is_socket
}

fn query_time_limit(fd: Fd, option: c_int) -> Option<u64> {
    let mut ms = 0;
    let mut len = c_int::try_from(size_of_val(&ms)).expect("overflow");
    if unsafe {
        getsockopt(
            fd,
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

pub(super) fn query_send_time_limit(fd: Fd) -> Option<u64> {
    query_time_limit(fd, SO_SNDTIMEO)
}

pub(super) fn query_recv_time_limit(fd: Fd) -> Option<u64> {
    query_time_limit(fd, SO_RCVTIMEO)
}

pub(super) fn set_non_blocking_cache(fd: Fd, non_blocking: bool) {
    if non_blocking {
        _ = NON_BLOCKING.insert(fd);
    } else {
        _ = NON_BLOCKING.remove(&fd);
    }
}

pub(super) fn remove_non_blocking_cache(fd: Fd) {
    _ = NON_BLOCKING.remove(&fd);
}
