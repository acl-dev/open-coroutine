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
#[allow(unused_imports)] // consumed by the `syscall` feature's setsockopt handler
pub(crate) use unix::get_time_limit;
#[cfg(unix)]
pub use unix::{FdCaps, FdKind};

/// Cached sockets (Windows keeps the socket-only cache; Unix uses the
/// unified fd-kind table).
#[cfg(windows)]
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

#[cfg(windows)]
impl From<SystemFd> for windows_sys::Win32::Networking::WinSock::SOCKET {
    fn from(fd: SystemFd) -> Self {
        fd.as_socket()
    }
}

// The raw handle is an opaque process-wide token: `SystemFd` never owns or
// dereferences it, and the metadata tables only key/compare/hash it — the
// same usage as the `SOCKET` (usize) keys that previously backed those tables.
#[cfg(windows)]
unsafe impl Send for SystemFd {}
#[cfg(windows)]
unsafe impl Sync for SystemFd {}

// Unix routing metadata lives in the direct-indexed kind/flags table in
// `unix.rs`: creation hooks write it eagerly, and an unclassified fd is
// classified once by `fstat` on first lookup (`fd_kind`/`is_socket`/...).
// Windows keeps the cache-only socket set below. Non-blocking state and
// timeouts stay in the cross-platform caches: the syscall layer records them
// through `set_non_blocking`/`set_blocking`/`set_*_time_limit`, `dup*` and
// `fcntl(F_DUPFD*)` copy metadata through `duplicate_fd`, and `remove_fd`
// invalidates everything on close. Timeout queries fall back to `getsockopt`
// on a cache miss, so `duplicate_fd` does not copy them — the kernel value is
// shared by duplicated descriptors and re-read on the first miss; socket
// creation flags, `fcntl(F_GETFL/F_SETFL)` and `ioctl(FIONBIO)` record the
// resulting non-blocking state.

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

/// Return the routing kind of `fd`, classifying it on first use.
#[cfg(unix)]
#[must_use]
pub fn fd_kind(fd: impl Into<SystemFd>) -> FdKind {
    platform::fd_kind(fd.into())
}

/// Return the capability and in-flight flags of `fd`, classifying it on first
/// use.
#[cfg(unix)]
#[must_use]
pub fn fd_caps(fd: impl Into<SystemFd>) -> FdCaps {
    platform::fd_caps(fd.into())
}

/// Whether `fd` has all capability bits in `cap` set.
#[cfg(unix)]
#[must_use]
pub fn fd_has_cap(fd: impl Into<SystemFd>, cap: FdCaps) -> bool {
    platform::fd_has_cap(fd.into(), cap)
}

/// Set capability bits on `fd`. Classification runs first if `fd` is not yet
/// classified; invalid fds are ignored.
#[cfg(unix)]
pub fn set_fd_cap(fd: impl Into<SystemFd>, cap: FdCaps) {
    platform::set_fd_cap(fd.into(), cap);
}

/// Atomically test-and-set capability bits on `fd`.
///
/// Returns `true` when none of the bits in `cap` were set and they are now
/// set, `false` when any bit was already set or `fd` is invalid/unclassified.
#[cfg(unix)]
#[must_use]
pub fn try_set_fd_cap(fd: impl Into<SystemFd>, cap: FdCaps) -> bool {
    platform::try_set_fd_cap(fd.into(), cap)
}

/// Clear capability bits on `fd`. Invalid fds are ignored.
#[cfg(unix)]
pub fn clear_fd_cap(fd: impl Into<SystemFd>, cap: FdCaps) {
    platform::clear_fd_cap(fd.into(), cap);
}

/// Record `kind` and `caps` for `fd`, overwriting any previous state.
///
/// Used by creation hooks that know their product kind and by runtime-owned
/// (`Internal`) fd tagging. Returns `false` when `fd` is outside the table or
/// the table chunk cannot be allocated.
#[cfg(unix)]
pub fn set_fd_kind(fd: impl Into<SystemFd>, kind: FdKind, caps: FdCaps) -> bool {
    platform::set_fd_state(fd.into(), kind, caps)
}

/// Whether `fd` refers to a socket.
#[must_use]
pub fn is_socket(fd: impl Into<SystemFd>) -> bool {
    let fd = fd.into();
    #[cfg(unix)]
    {
        platform::fd_kind(fd) == FdKind::Socket
    }
    #[cfg(windows)]
    {
        SOCKETS.contains(&fd)
    }
}

/// Mark `fd` as a socket.
#[must_use]
pub fn set_is_socket(fd: impl Into<SystemFd>) -> bool {
    let fd = fd.into();
    #[cfg(unix)]
    {
        platform::set_fd_state(fd, FdKind::Socket, FdCaps::EVENTABLE)
    }
    #[cfg(windows)]
    {
        SOCKETS.insert(fd)
    }
}

/// Record the non-blocking state observed after a successful creation flag,
/// `fcntl(F_GETFL/F_SETFL)` or `ioctl(FIONBIO)`.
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
    #[cfg(unix)]
    platform::duplicate_fd_slot(old, new);
    #[cfg(windows)]
    {
        if SOCKETS.contains(&old) {
            _ = SOCKETS.insert(new);
        }
    }
    let non_blocking = NON_BLOCKING.contains(&old);
    if non_blocking {
        _ = NON_BLOCKING.insert(new);
    }
}

/// Drop all cached metadata for a closed descriptor/handle before its value
/// can be recycled by the OS.
pub fn remove_fd(fd: impl Into<SystemFd>) {
    let fd = fd.into();
    #[cfg(unix)]
    platform::clear_fd_slot(fd);
    #[cfg(windows)]
    {
        _ = SOCKETS.remove(&fd);
    }
    _ = NON_BLOCKING.remove(&fd);
    _ = SEND_TIME_LIMIT.remove(&fd);
    _ = RECV_TIME_LIMIT.remove(&fd);
}

/// Drop all cached metadata for the inclusive descriptor range
/// `first..=last` after a successful `close_range`.
#[cfg(unix)]
pub fn remove_fd_range(first: u32, last: u32) {
    let first_usize = usize::try_from(first).unwrap_or(usize::MAX);
    let last_usize = usize::try_from(last).unwrap_or(usize::MAX);
    if first_usize > last_usize {
        return;
    }
    platform::clear_fd_range(first_usize, last_usize);
    let in_range = |fd: SystemFd| {
        let raw = fd.raw();
        raw >= 0 && u32::try_from(raw).is_ok_and(|fd| first <= fd && fd <= last)
    };
    NON_BLOCKING.retain(|fd| !in_range(*fd));
    SEND_TIME_LIMIT.retain(|fd, _| !in_range(*fd));
    RECV_TIME_LIMIT.retain(|fd, _| !in_range(*fd));
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::ffi::c_int;
    use std::os::fd::IntoRawFd;

    fn open_file() -> c_int {
        std::fs::File::open(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
            .expect("open test file")
            .into_raw_fd()
    }

    fn close_raw(fd: c_int) {
        // Mirror the hooked close ordering: drop metadata before releasing
        // the fd number so a concurrent thread can't reuse and repopulate the
        // slot before we clear it.
        remove_fd(fd);
        _ = unsafe { libc::close(fd) };
    }

    fn make_pipe() -> [c_int; 2] {
        let mut fds = [-1; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        fds
    }

    fn make_socketpair() -> [c_int; 2] {
        let mut fds = [-1; 2];
        assert_eq!(
            unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, fds.as_mut_ptr()) },
            0
        );
        fds
    }

    fn expected_file_eventable() -> bool {
        #[cfg(all(target_os = "linux", feature = "completion_io"))]
        {
            crate::io::operator::support_io_uring()
        }
        #[cfg(not(all(target_os = "linux", feature = "completion_io")))]
        {
            false
        }
    }

    #[test]
    fn classify_fd_kinds_and_eventable() {
        let file = open_file();
        assert_eq!(fd_kind(file), FdKind::File);
        assert_eq!(
            fd_has_cap(file, FdCaps::EVENTABLE),
            expected_file_eventable()
        );
        close_raw(file);

        let pipe_fds = make_pipe();
        assert_eq!(fd_kind(pipe_fds[0]), FdKind::Pipe);
        assert!(fd_has_cap(pipe_fds[0], FdCaps::EVENTABLE));
        assert_eq!(fd_kind(pipe_fds[1]), FdKind::Pipe);
        assert!(fd_has_cap(pipe_fds[1], FdCaps::EVENTABLE));
        close_raw(pipe_fds[0]);
        close_raw(pipe_fds[1]);

        let null = std::fs::File::open("/dev/null")
            .expect("open /dev/null")
            .into_raw_fd();
        assert_eq!(fd_kind(null), FdKind::Char);
        assert!(fd_has_cap(null, FdCaps::EVENTABLE));
        close_raw(null);

        let sv = make_socketpair();
        assert!(is_socket(sv[0]));
        assert_eq!(fd_kind(sv[0]), FdKind::Socket);
        assert!(fd_has_cap(sv[0], FdCaps::EVENTABLE));
        assert!(is_socket(sv[1]));
        assert_eq!(fd_kind(sv[1]), FdKind::Socket);
        close_raw(sv[0]);
        close_raw(sv[1]);
    }

    #[test]
    fn invalid_fds_are_other_and_not_cached() {
        for fd in [-1, c_int::MAX] {
            assert_eq!(fd_kind(fd), FdKind::Other);
            assert_eq!(fd_caps(fd), FdCaps::empty());
            assert!(!fd_has_cap(fd, FdCaps::EVENTABLE));
            assert!(!is_socket(fd));
        }
    }

    #[test]
    fn flags_duplicate_and_invalidation() {
        let fds = make_pipe();
        let a = fds[0];
        let b = fds[1];
        assert_eq!(fd_kind(a), FdKind::Pipe);
        set_fd_cap(a, FdCaps::URING);
        set_fd_cap(a, FdCaps::NOT_URING);
        assert!(fd_has_cap(a, FdCaps::URING));
        assert!(fd_has_cap(a, FdCaps::NOT_URING));
        assert!(fd_has_cap(a, FdCaps::EVENTABLE));
        assert!(!fd_has_cap(b, FdCaps::URING));
        clear_fd_cap(a, FdCaps::NOT_URING);
        assert!(!fd_has_cap(a, FdCaps::NOT_URING));
        assert!(fd_has_cap(a, FdCaps::URING));
        assert!(!try_set_fd_cap(a, FdCaps::URING));
        clear_fd_cap(a, FdCaps::URING);
        assert!(try_set_fd_cap(a, FdCaps::URING));
        assert!(fd_has_cap(a, FdCaps::URING));

        let duped = unsafe { libc::dup(a) };
        assert!(duped >= 0);
        duplicate_fd(a, duped);
        assert_eq!(fd_kind(duped), FdKind::Pipe);
        assert!(fd_has_cap(duped, FdCaps::URING));
        assert!(!fd_has_cap(duped, FdCaps::NOT_URING));
        close_raw(duped);

        remove_fd(a);
        assert_eq!(fd_kind(a), FdKind::Pipe);
        assert!(!fd_has_cap(a, FdCaps::URING));
        assert!(fd_has_cap(a, FdCaps::EVENTABLE));

        close_raw(a);
        close_raw(b);
    }

    #[test]
    fn clear_fd_cap_classifies_before_clearing() {
        let fds = make_pipe();
        let fd = fds[0];
        clear_fd_cap(fd, FdCaps::EVENTABLE);
        assert_eq!(fd_kind(fd), FdKind::Pipe);
        assert!(!fd_has_cap(fd, FdCaps::EVENTABLE));
        clear_fd_cap(-1, FdCaps::EVENTABLE);
        close_raw(fd);
        close_raw(fds[1]);
    }

    #[test]
    fn set_fd_kind_records_internal() {
        let fds = make_pipe();
        let fd = fds[0];
        assert!(set_fd_kind(fd, FdKind::Internal, FdCaps::EVENTABLE));
        assert_eq!(fd_kind(fd), FdKind::Internal);
        assert!(!is_socket(fd));
        assert!(fd_has_cap(fd, FdCaps::EVENTABLE));
        close_raw(fd);
        close_raw(fds[1]);
    }

    #[test]
    fn close_then_reuse_reclassifies_without_stale_flags() {
        let fds = make_pipe();
        let fd = fds[0];
        assert_eq!(fd_kind(fd), FdKind::Pipe);
        set_fd_cap(fd, FdCaps::NOT_URING);
        assert!(fd_has_cap(fd, FdCaps::NOT_URING));
        #[cfg(feature = "syscall")]
        {
            assert_eq!(crate::syscall::close(fd), 0);
        }
        #[cfg(not(feature = "syscall"))]
        {
            close_raw(fd);
        }
        let file = open_file();
        assert_eq!(file, fd);
        assert_eq!(fd_kind(fd), FdKind::File);
        assert!(!fd_has_cap(fd, FdCaps::NOT_URING));
        close_raw(file);
        close_raw(fds[1]);
    }

    #[test]
    fn fd_table_churn_is_thread_safe() {
        let mut handles = Vec::new();
        for _ in 0..4 {
            handles.push(std::thread::spawn(|| {
                for _ in 0..100 {
                    let fds = make_pipe();
                    assert_eq!(fd_kind(fds[0]), FdKind::Pipe);
                    assert!(fd_has_cap(fds[0], FdCaps::EVENTABLE));
                    set_fd_cap(fds[0], FdCaps::URING);
                    assert!(fd_has_cap(fds[0], FdCaps::URING));
                    close_raw(fds[0]);
                    close_raw(fds[1]);
                }
            }));
        }
        for handle in handles {
            handle.join().expect("fd churn thread panicked");
        }
    }

    #[cfg(feature = "syscall")]
    mod syscall_hooks {
        use super::*;

        #[test]
        fn pipe_and_socketpair_creation_hooks() {
            let mut fds = [-1; 2];
            assert_eq!(crate::syscall::pipe(fds.as_mut_ptr()), 0);
            for fd in fds {
                assert_eq!(fd_kind(fd), FdKind::Pipe);
                assert!(fd_has_cap(fd, FdCaps::EVENTABLE));
            }
            assert_eq!(crate::syscall::close(fds[0]), 0);
            assert_eq!(crate::syscall::close(fds[1]), 0);
            assert_eq!(fd_kind(fds[0]), FdKind::Other);

            let mut sv = [-1; 2];
            assert_eq!(
                crate::syscall::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, sv.as_mut_ptr()),
                0
            );
            for fd in sv {
                assert_eq!(fd_kind(fd), FdKind::Socket);
                assert!(fd_has_cap(fd, FdCaps::EVENTABLE));
            }
            assert_eq!(crate::syscall::close(sv[0]), 0);
            assert_eq!(crate::syscall::close(sv[1]), 0);
        }

        #[test]
        fn dup_and_dup2_copy_or_reset_slots() {
            let mut fds = [-1; 2];
            assert_eq!(crate::syscall::pipe(fds.as_mut_ptr()), 0);
            let a = fds[0];
            let b = fds[1];
            assert_eq!(fd_kind(a), FdKind::Pipe);
            set_fd_cap(a, FdCaps::URING);
            set_fd_cap(b, FdCaps::NOT_URING);

            let duped = crate::syscall::dup(a);
            assert!(duped >= 0);
            assert_eq!(fd_kind(duped), FdKind::Pipe);
            assert!(fd_has_cap(duped, FdCaps::URING));
            assert!(!fd_has_cap(duped, FdCaps::NOT_URING));

            assert_eq!(crate::syscall::dup2(a, b), b);
            assert_eq!(fd_kind(b), FdKind::Pipe);
            assert!(fd_has_cap(b, FdCaps::URING));
            assert!(!fd_has_cap(b, FdCaps::NOT_URING));

            assert_eq!(crate::syscall::close(a), 0);
            assert_eq!(crate::syscall::close(b), 0);
            assert_eq!(crate::syscall::close(duped), 0);
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn linux_creation_hooks_classify_other_kinds() {
            let mut fds = [-1; 2];
            assert_eq!(crate::syscall::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC), 0);
            for fd in fds {
                assert_eq!(fd_kind(fd), FdKind::Pipe);
                assert!(fd_has_cap(fd, FdCaps::EVENTABLE));
                assert_eq!(crate::syscall::close(fd), 0);
            }

            let efd = crate::syscall::eventfd(0, libc::EFD_CLOEXEC);
            assert!(efd >= 0);
            assert_eq!(fd_kind(efd), FdKind::Other);
            assert!(fd_has_cap(efd, FdCaps::EVENTABLE));
            assert_eq!(crate::syscall::close(efd), 0);

            let tfd = crate::syscall::timerfd_create(libc::CLOCK_MONOTONIC, libc::TFD_CLOEXEC);
            assert!(tfd >= 0);
            assert_eq!(fd_kind(tfd), FdKind::Other);
            assert!(fd_has_cap(tfd, FdCaps::EVENTABLE));
            assert_eq!(crate::syscall::close(tfd), 0);

            let mut mask: libc::sigset_t = unsafe { std::mem::zeroed() };
            assert_eq!(unsafe { libc::sigemptyset(&raw mut mask) }, 0);
            let sfd = crate::syscall::signalfd(-1, &raw const mask, libc::SFD_CLOEXEC);
            assert!(sfd >= 0);
            assert_eq!(fd_kind(sfd), FdKind::Other);
            assert!(fd_has_cap(sfd, FdCaps::EVENTABLE));
            assert_eq!(crate::syscall::close(sfd), 0);

            let ifd = crate::syscall::inotify_init1(libc::IN_CLOEXEC);
            assert!(ifd >= 0);
            assert_eq!(fd_kind(ifd), FdKind::Other);
            assert!(fd_has_cap(ifd, FdCaps::EVENTABLE));
            assert_eq!(crate::syscall::close(ifd), 0);

            let epfd = crate::syscall::epoll_create1(libc::EPOLL_CLOEXEC);
            assert!(epfd >= 0);
            assert_eq!(fd_kind(epfd), FdKind::Other);
            assert!(!fd_has_cap(epfd, FdCaps::EVENTABLE));
            assert_eq!(crate::syscall::close(epfd), 0);
        }

        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        #[test]
        fn close_range_clears_range_metadata() {
            let mut fds = [-1; 2];
            assert_eq!(crate::syscall::pipe(fds.as_mut_ptr()), 0);
            let a = fds[0];
            let b = fds[1];
            assert_eq!(fd_kind(a), FdKind::Pipe);
            set_fd_cap(a, FdCaps::NOT_URING);
            set_fd_cap(b, FdCaps::URING);
            set_is_non_blocking(a, true);

            // CLOEXEC mode keeps the fds open and must leave metadata intact.
            assert_eq!(
                crate::syscall::close_range(
                    u32::try_from(a).expect("fd overflow"),
                    u32::try_from(b).expect("fd overflow"),
                    1 << 2,
                ),
                0
            );
            assert!(fd_has_cap(a, FdCaps::NOT_URING));
            assert!(fd_has_cap(b, FdCaps::URING));
            assert!(is_non_blocking(a));

            assert_eq!(
                crate::syscall::close_range(
                    u32::try_from(a).expect("fd overflow"),
                    u32::try_from(b).expect("fd overflow"),
                    0,
                ),
                0
            );
            assert!(!is_non_blocking(a));
            assert_eq!(fd_kind(a), FdKind::Other);
            assert!(!fd_has_cap(a, FdCaps::NOT_URING));
            assert!(!fd_has_cap(b, FdCaps::URING));
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn raw_syscall_created_fds_classify_lazily() {
            let efd = unsafe { libc::syscall(libc::SYS_eventfd2, 0u32, 0) };
            let efd = c_int::try_from(efd).expect("eventfd2 result overflow");
            assert!(efd >= 0);
            assert_eq!(fd_kind(efd), FdKind::Other);
            assert!(fd_has_cap(efd, FdCaps::EVENTABLE));
            close_raw(efd);

            let epfd = unsafe { libc::syscall(libc::SYS_epoll_create1, 0) };
            let epfd = c_int::try_from(epfd).expect("epoll_create1 result overflow");
            assert!(epfd >= 0);
            assert_eq!(fd_kind(epfd), FdKind::Other);
            assert!(!fd_has_cap(epfd, FdCaps::EVENTABLE));
            close_raw(epfd);
        }
    }
}
