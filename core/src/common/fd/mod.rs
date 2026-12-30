//! Cross-platform description of OS file descriptors / handles and their cached metadata.
//!
//! The hook DLL embeds its own copy of `open-coroutine-core`, so each core
//! instance owns its own tables; hooked dispatch and its metadata helpers run
//! in the same DLL instance.

use dashmap::{DashMap, DashSet};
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

/// Cached sockets.
static SOCKETS: LazyLock<DashSet<SystemFd>> = LazyLock::new(Default::default);

/// Cached non-blocking state of sockets.
static NON_BLOCKING: LazyLock<DashSet<SystemFd>> = LazyLock::new(Default::default);

/// Cached send timeout in nanoseconds (`u64::MAX` when unset).
static SEND_TIME_LIMIT: LazyLock<DashMap<SystemFd, u64>> = LazyLock::new(Default::default);

/// Cached receive timeout in nanoseconds (`u64::MAX` when unset).
static RECV_TIME_LIMIT: LazyLock<DashMap<SystemFd, u64>> = LazyLock::new(Default::default);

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

// Socket/non-blocking state is cached only: readers never issue a probing
// syscall on a miss. The syscall layer records creation/mutation through
// `set_is_socket`, `set_non_blocking`/`set_blocking`, `set_*_time_limit`, and
// invalidates every table on close via `remove_fd`. Timeout queries fall back
// to `getsockopt` on a cache miss. `dup*`/`fcntl(F_DUPFD)` are not hooked yet,
// so duplicated descriptors must be recorded explicitly if they reach dispatch.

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
    let system_fd = fd.into();
    if NON_BLOCKING.contains(&system_fd) {
        return;
    }
    assert!(
        platform::set_non_blocking_flag(system_fd, true),
        "set_non_blocking failed !"
    );
    _ = NON_BLOCKING.insert(system_fd);
}

/// Disable non-blocking mode on `fd`.
///
/// # Panics
/// if set fails.
pub fn set_blocking(fd: impl Into<SystemFd>) {
    let system_fd = fd.into();
    if !NON_BLOCKING.contains(&system_fd) {
        return;
    }
    assert!(
        platform::set_non_blocking_flag(system_fd, false),
        "set_blocking failed !"
    );
    _ = NON_BLOCKING.remove(&system_fd);
}

/// Whether `fd` is in blocking mode.
#[must_use]
pub fn is_blocking(fd: impl Into<SystemFd>) -> bool {
    !is_non_blocking(fd)
}

/// Whether `fd` is in non-blocking mode.
#[must_use]
pub fn is_non_blocking(fd: impl Into<SystemFd>) -> bool {
    NON_BLOCKING.contains(&fd.into())
}

/// Whether `fd` refers to a socket.
#[must_use]
pub fn is_socket(fd: impl Into<SystemFd>) -> bool {
    SOCKETS.contains(&fd.into())
}

/// Mark the `fd` refers to a socket.
#[must_use]
pub fn set_is_socket(fd: impl Into<SystemFd>) -> bool {
    SOCKETS.insert(fd.into())
}

/// Record the non-blocking state observed after a successful `FIONBIO`.
pub fn set_is_non_blocking(fd: impl Into<SystemFd>, non_blocking: bool) {
    let fd = fd.into();
    if non_blocking {
        _ = NON_BLOCKING.insert(fd);
    } else {
        _ = NON_BLOCKING.remove(&fd);
    }
}

/// Send timeout for `fd` in nanoseconds (`u64::MAX` when unset or not a socket).
#[must_use]
pub fn get_send_time_limit(fd: impl Into<SystemFd>) -> u64 {
    cached_time_limit(&SEND_TIME_LIMIT, fd.into(), platform::query_send_time_limit)
}

/// Receive timeout for `fd` in nanoseconds (`u64::MAX` when unset or not a socket).
#[must_use]
pub fn get_recv_time_limit(fd: impl Into<SystemFd>) -> u64 {
    cached_time_limit(&RECV_TIME_LIMIT, fd.into(), platform::query_recv_time_limit)
}

/// Record an updated send timeout after a successful `setsockopt`.
pub fn set_send_time_limit(fd: impl Into<SystemFd>, time_limit: u64) {
    _ = SEND_TIME_LIMIT.insert(fd.into(), time_limit);
}

/// Record an updated receive timeout after a successful `setsockopt`.
pub fn set_recv_time_limit(fd: impl Into<SystemFd>, time_limit: u64) {
    _ = RECV_TIME_LIMIT.insert(fd.into(), time_limit);
}

/// Copy cached metadata from `old` to a newly duplicated descriptor/handle.
pub fn duplicate_fd(old: impl Into<SystemFd>, new: impl Into<SystemFd>) {
    let old = old.into();
    let new = new.into();
    let is_socket = SOCKETS.contains(&old);
    let non_blocking = NON_BLOCKING.contains(&old);
    // Read via a temporary so the DashMap shard guard is released before
    // inserting (old and new may hash to the same shard).
    let send_limit = SEND_TIME_LIMIT.get(&old).map(|v| *v.value());
    let recv_limit = RECV_TIME_LIMIT.get(&old).map(|v| *v.value());
    if is_socket {
        _ = SOCKETS.insert(new);
    }
    if non_blocking {
        _ = NON_BLOCKING.insert(new);
    }
    if let Some(limit) = send_limit {
        _ = SEND_TIME_LIMIT.insert(new, limit);
    }
    if let Some(limit) = recv_limit {
        _ = RECV_TIME_LIMIT.insert(new, limit);
    }
}

/// Drop all cached metadata for a closed descriptor/handle before its value
/// can be recycled by the OS.
pub fn remove_fd(fd: impl Into<SystemFd>) {
    let fd = fd.into();
    _ = SOCKETS.remove(&fd);
    _ = NON_BLOCKING.remove(&fd);
    _ = SEND_TIME_LIMIT.remove(&fd);
    _ = RECV_TIME_LIMIT.remove(&fd);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::ffi::c_int;

    #[cfg(unix)]
    #[test]
    fn system_fd_conversions() {
        let fd = SystemFd::new(42);
        assert_eq!(fd.raw(), 42);
        assert_eq!(c_int::from(fd), 42);
        assert_eq!(SystemFd::from(42), fd);
    }

    #[allow(trivial_numeric_casts)]
    #[cfg(windows)]
    #[test]
    fn system_fd_conversions() {
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::Networking::WinSock::SOCKET;

        let handle = 0x1234_usize as HANDLE;
        let fd = SystemFd::new(handle);
        assert_eq!(fd.raw(), handle);
        assert_eq!(HANDLE::from(fd), handle);
        assert_eq!(SystemFd::from(handle), fd);
        assert_eq!(fd.as_socket(), 0x1234 as SOCKET);
        assert_eq!(SystemFd::from(0x1234 as SOCKET), fd);
    }

    #[test]
    fn socket_and_timeout_cache() {
        #[cfg(unix)]
        let raw = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
        #[cfg(windows)]
        let raw = 0x1234_usize as windows_sys::Win32::Foundation::HANDLE;
        #[cfg(unix)]
        assert!(raw >= 0);
        let fd = SystemFd::from(raw);

        assert!(!is_socket(fd));
        assert!(set_is_socket(fd));
        assert!(!set_is_socket(fd));
        assert!(is_socket(fd));

        // Repeated setsockopt must overwrite, not panic on an existing entry.
        set_send_time_limit(fd, 1_000);
        set_send_time_limit(fd, 2_000);
        set_recv_time_limit(fd, 3_000);
        set_recv_time_limit(fd, 4_000);
        assert_eq!(get_send_time_limit(fd), 2_000);
        assert_eq!(get_recv_time_limit(fd), 4_000);

        remove_fd(fd);
        assert!(!is_socket(fd));
        assert_eq!(get_send_time_limit(fd), u64::MAX);
        assert_eq!(get_recv_time_limit(fd), u64::MAX);
        #[cfg(unix)]
        assert_eq!(unsafe { libc::close(raw) }, 0);
    }

    #[cfg(unix)]
    #[test]
    fn non_blocking_cache_first() {
        let raw = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
        assert!(raw >= 0);
        let fd = SystemFd::new(raw);

        assert!(!is_non_blocking(fd));
        set_non_blocking(fd);
        assert!(is_non_blocking(fd));
        // Cache hit short-circuits the platform syscall; still idempotent.
        set_non_blocking(fd);
        assert!(is_non_blocking(fd));

        set_blocking(fd);
        assert!(!is_non_blocking(fd));
        assert!(is_blocking(fd));

        _ = NON_BLOCKING.insert(fd);
        remove_fd(fd);
        assert!(!is_non_blocking(fd));
        assert_eq!(unsafe { libc::close(raw) }, 0);
    }

    #[test]
    fn duplicate_fd_copies_metadata() {
        #[cfg(unix)]
        let (old_raw, new_raw) = {
            let old = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
            let new = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
            assert!(old >= 0 && new >= 0);
            (old, new)
        };
        #[cfg(windows)]
        let (old_raw, new_raw) = (
            0x1235_usize as windows_sys::Win32::Foundation::HANDLE,
            0x1236_usize as windows_sys::Win32::Foundation::HANDLE,
        );
        let old = SystemFd::from(old_raw);
        let new = SystemFd::from(new_raw);

        _ = set_is_socket(old);
        set_is_non_blocking(old, true);
        set_send_time_limit(old, 1_000);
        duplicate_fd(old, new);
        assert!(is_socket(new));
        assert!(is_non_blocking(new));
        assert_eq!(get_send_time_limit(new), 1_000);

        remove_fd(new);
        assert!(!is_socket(new));
        assert!(!is_non_blocking(new));
        assert_eq!(get_send_time_limit(new), u64::MAX);
        assert!(is_socket(old));
        remove_fd(old);
        #[cfg(unix)]
        {
            assert_eq!(unsafe { libc::close(old_raw) }, 0);
            assert_eq!(unsafe { libc::close(new_raw) }, 0);
        }
    }
}
