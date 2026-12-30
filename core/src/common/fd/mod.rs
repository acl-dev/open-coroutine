//! Cross-platform description of OS file descriptors / handles and their cached metadata.
//!
//! The hook DLL embeds its own copy of `open-coroutine-core`, so each core
//! instance owns its own tables; hooked dispatch and its metadata helpers run
//! in the same DLL instance.

use dashmap::DashMap;
#[cfg(windows)]
use dashmap::DashSet;
use std::sync::LazyLock;

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
use unix as platform;
#[cfg(windows)]
use windows as platform;

#[cfg(unix)]
pub(crate) use unix::get_time_limit;

/// Native handle describing an OS file descriptor or socket.
#[repr(transparent)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SystemFd {
    #[cfg(unix)]
    raw: std::ffi::c_int,
    #[cfg(windows)]
    raw: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(unix)]
impl SystemFd {
    /// Wrap a raw Unix file descriptor.
    #[must_use]
    pub const fn new(raw: std::ffi::c_int) -> Self {
        Self { raw }
    }

    /// Expose the raw Unix file descriptor.
    #[must_use]
    pub const fn raw(self) -> std::ffi::c_int {
        self.raw
    }
}

#[cfg(unix)]
impl From<std::ffi::c_int> for SystemFd {
    fn from(raw: std::ffi::c_int) -> Self {
        Self::new(raw)
    }
}

#[cfg(unix)]
impl From<SystemFd> for std::ffi::c_int {
    fn from(fd: SystemFd) -> Self {
        fd.raw()
    }
}

#[cfg(windows)]
impl SystemFd {
    /// Wrap a raw Windows handle.
    #[must_use]
    pub const fn new(raw: windows_sys::Win32::Foundation::HANDLE) -> Self {
        Self { raw }
    }

    /// Expose the raw Windows handle.
    #[must_use]
    pub const fn raw(self) -> windows_sys::Win32::Foundation::HANDLE {
        self.raw
    }

    /// Reinterpret the handle as a `WinSock` `SOCKET`.
    #[must_use]
    pub fn as_socket(self) -> windows_sys::Win32::Networking::WinSock::SOCKET {
        self.raw as windows_sys::Win32::Networking::WinSock::SOCKET
    }
}

#[cfg(windows)]
impl From<windows_sys::Win32::Foundation::HANDLE> for SystemFd {
    fn from(raw: windows_sys::Win32::Foundation::HANDLE) -> Self {
        Self::new(raw)
    }
}

#[cfg(windows)]
impl From<windows_sys::Win32::Networking::WinSock::SOCKET> for SystemFd {
    fn from(socket: windows_sys::Win32::Networking::WinSock::SOCKET) -> Self {
        Self::new(socket as windows_sys::Win32::Foundation::HANDLE)
    }
}

#[cfg(windows)]
impl From<SystemFd> for windows_sys::Win32::Foundation::HANDLE {
    fn from(fd: SystemFd) -> Self {
        fd.raw()
    }
}

// The raw handle is an opaque process-wide token: `SystemFd` never owns or
// dereferences it, and the metadata tables only key/compare/hash it — the
// same usage as the `SOCKET` (usize) keys that previously backed those tables.
#[cfg(windows)]
unsafe impl Send for SystemFd {}
#[cfg(windows)]
unsafe impl Sync for SystemFd {}

#[cfg(windows)]
static NON_BLOCKING: LazyLock<DashSet<SystemFd>> = LazyLock::new(Default::default);

static SEND_TIME_LIMIT: LazyLock<DashMap<SystemFd, u64>> = LazyLock::new(Default::default);

static RECV_TIME_LIMIT: LazyLock<DashMap<SystemFd, u64>> = LazyLock::new(Default::default);

fn cached_time_limit(
    cache: &'static LazyLock<DashMap<SystemFd, u64>>,
    fd: SystemFd,
    query: fn(SystemFd) -> Option<u64>,
) -> u64 {
    cache.get(&fd).map_or_else(
        || {
            let Some(time_limit) = query(fd) else {
                // not a socket
                return u64::MAX;
            };
            *cache.entry(fd).or_insert(time_limit)
        },
        |v| *v.value(),
    )
}

/// Enable non-blocking mode on `fd`.
///
/// # Panics
/// if set fails.
pub fn set_non_blocking(fd: impl Into<SystemFd>) {
    assert!(
        platform::set_non_blocking_flag(fd.into(), true),
        "set_non_blocking failed !"
    );
}

/// Disable non-blocking mode on `fd`.
///
/// # Panics
/// if set fails.
pub fn set_blocking(fd: impl Into<SystemFd>) {
    assert!(
        platform::set_non_blocking_flag(fd.into(), false),
        "set_blocking failed !"
    );
}

/// Whether `fd` is in blocking mode.
#[must_use]
pub fn is_blocking(fd: impl Into<SystemFd>) -> bool {
    !is_non_blocking(fd)
}

/// Whether `fd` is in non-blocking mode.
#[must_use]
pub fn is_non_blocking(fd: impl Into<SystemFd>) -> bool {
    platform::is_non_blocking(fd.into())
}

/// Whether `fd` refers to a socket.
#[must_use]
pub fn is_socket(fd: impl Into<SystemFd>) -> bool {
    platform::is_socket(fd.into())
}

/// Send timeout for `fd` in nanoseconds (`u64::MAX` when unset or not a socket).
#[must_use]
pub fn send_time_limit(fd: impl Into<SystemFd>) -> u64 {
    cached_time_limit(&SEND_TIME_LIMIT, fd.into(), platform::query_send_time_limit)
}

/// Receive timeout for `fd` in nanoseconds (`u64::MAX` when unset or not a socket).
#[must_use]
pub fn recv_time_limit(fd: impl Into<SystemFd>) -> u64 {
    cached_time_limit(&RECV_TIME_LIMIT, fd.into(), platform::query_recv_time_limit)
}

/// Record an updated send timeout after a successful `setsockopt`.
pub(crate) fn set_send_time_limit(fd: impl Into<SystemFd>, time_limit: u64) {
    assert!(SEND_TIME_LIMIT.insert(fd.into(), time_limit).is_none());
}

/// Record an updated receive timeout after a successful `setsockopt`.
pub(crate) fn set_recv_time_limit(fd: impl Into<SystemFd>, time_limit: u64) {
    assert!(RECV_TIME_LIMIT.insert(fd.into(), time_limit).is_none());
}

/// Update the cached non-blocking state after a successful `ioctlsocket`.
#[cfg(windows)]
pub(crate) fn set_non_blocking_cache(fd: impl Into<SystemFd>, non_blocking: bool) {
    let fd = fd.into();
    if non_blocking {
        _ = NON_BLOCKING.insert(fd);
    } else {
        _ = NON_BLOCKING.remove(&fd);
    }
}

/// Drop all cached metadata for a closed socket handle.
#[cfg(windows)]
pub(crate) fn remove_fd(fd: impl Into<SystemFd>) {
    let fd = fd.into();
    _ = NON_BLOCKING.remove(&fd);
    _ = SEND_TIME_LIMIT.remove(&fd);
    _ = RECV_TIME_LIMIT.remove(&fd);
}
