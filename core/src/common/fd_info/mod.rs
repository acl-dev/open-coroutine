//! Cross-platform fd/socket metadata helpers.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
use unix as platform;
#[cfg(windows)]
use windows as platform;

/// Record a successfully created socket for [`is_socket`]. Called by the
/// hook detours; see the `SOCKETS` table in `fd_info::windows`.
#[cfg(windows)]
pub use windows::mark_socket;

use dashmap::DashMap;
use std::sync::LazyLock;

/// Native file-descriptor/socket handle type.
#[cfg(unix)]
pub(crate) type Fd = std::ffi::c_int;
/// Native file-descriptor/socket handle type.
#[cfg(windows)]
pub(crate) type Fd = windows_sys::Win32::Networking::WinSock::SOCKET;

static SEND_TIME_LIMIT: LazyLock<DashMap<Fd, u64>> = LazyLock::new(Default::default);

static RECV_TIME_LIMIT: LazyLock<DashMap<Fd, u64>> = LazyLock::new(Default::default);

/// Enable non-blocking mode on `fd`.
///
/// # Panics
/// if setting fails.
pub(crate) fn set_non_blocking(fd: Fd) {
    assert!(
        platform::set_non_blocking_flag(fd, true),
        "set_non_blocking failed !"
    );
}

/// Disable non-blocking mode on `fd`.
///
/// # Panics
/// if setting fails.
pub(crate) fn set_blocking(fd: Fd) {
    assert!(
        platform::set_non_blocking_flag(fd, false),
        "set_blocking failed !"
    );
}

/// Whether `fd` is in blocking mode.
#[must_use]
pub(crate) fn is_blocking(fd: Fd) -> bool {
    !is_non_blocking(fd)
}

/// Whether `fd` is in non-blocking mode.
#[must_use]
pub(crate) fn is_non_blocking(fd: Fd) -> bool {
    platform::is_non_blocking(fd)
}

/// Whether `fd` refers to a socket.
#[must_use]
pub(crate) fn is_socket(fd: Fd) -> bool {
    platform::is_socket(fd)
}

fn cached_time_limit(
    cache: &'static LazyLock<DashMap<Fd, u64>>,
    fd: Fd,
    query: fn(Fd) -> Option<u64>,
) -> u64 {
    if let Some(value) = cache.get(&fd) {
        return *value.value();
    }
    let Some(time_limit) = query(fd) else {
        return u64::MAX;
    };
    *cache.entry(fd).or_insert(time_limit)
}

/// Send timeout for `fd` in nanoseconds (`u64::MAX` when unset or not a
/// socket).
#[must_use]
pub(crate) fn send_time_limit(fd: Fd) -> u64 {
    cached_time_limit(&SEND_TIME_LIMIT, fd, platform::query_send_time_limit)
}

/// Receive timeout for `fd` in nanoseconds (`u64::MAX` when unset or not a
/// socket).
#[must_use]
pub(crate) fn recv_time_limit(fd: Fd) -> u64 {
    cached_time_limit(&RECV_TIME_LIMIT, fd, platform::query_recv_time_limit)
}

/// Record an updated send timeout for `fd` after a successful `setsockopt`.
pub(crate) fn set_send_time_limit(fd: Fd, time_limit: u64) {
    assert!(SEND_TIME_LIMIT.insert(fd, time_limit).is_none());
}

/// Record an updated receive timeout for `fd` after a successful `setsockopt`.
pub(crate) fn set_recv_time_limit(fd: Fd, time_limit: u64) {
    assert!(RECV_TIME_LIMIT.insert(fd, time_limit).is_none());
}

/// Convert a Unix `timeval` to a nanosecond timeout (`u64::MAX` means unset).
#[cfg(unix)]
pub(crate) fn get_time_limit(tv: &libc::timeval) -> u64 {
    platform::get_time_limit(tv)
}

/// Update the cached non-blocking state for `fd` after a successful `ioctlsocket`.
#[cfg(windows)]
pub(crate) fn set_non_blocking_cache(fd: Fd, non_blocking: bool) {
    platform::set_non_blocking_cache(fd, non_blocking);
}

/// Drop all cached metadata for a closed socket handle.
#[cfg(windows)]
pub(crate) fn remove_fd(fd: Fd) {
    platform::remove_non_blocking_cache(fd);
    platform::remove_socket(fd);
    _ = SEND_TIME_LIMIT.remove(&fd);
    _ = RECV_TIME_LIMIT.remove(&fd);
}
