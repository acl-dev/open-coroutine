use super::SystemFd;
use std::ffi::c_int;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{LazyLock, OnceLock};

const KIND_MASK: u8 = 0b0000_0111;
const FLAGS_MASK: u8 = 0b0011_1000;
const EVENTABLE_BIT: u8 = 1 << 3;
const URING_BIT: u8 = 1 << 4;
const NOT_URING_BIT: u8 = 1 << 5;

/// Intrinsic routing kind of a Unix file descriptor.
///
/// Kind is a routing class, not a full POSIX file-type taxonomy. See
/// `rfc/0002-fd-kind.md` for the full contract.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FdKind {
    /// Not classified yet (or invalidated by close).
    Empty = 0,
    /// Network socket: existing NIO/completion socket path.
    Socket = 1,
    /// Seekable file-like object: regular file, directory, or block device.
    File = 2,
    /// Pipe or FIFO.
    Pipe = 3,
    /// Character device (tty, `/dev/null`, ...).
    Char = 4,
    /// Determined-other: eventfd/timerfd/signalfd/anon inode/epoll fd.
    Other = 5,
    /// Runtime-owned fd (loop waker, sync primitives); never accelerated.
    Internal = 6,
}

impl FdKind {
    const fn decode(byte: u8) -> Self {
        match byte & KIND_MASK {
            0 => Self::Empty,
            1 => Self::Socket,
            2 => Self::File,
            3 => Self::Pipe,
            4 => Self::Char,
            6 => Self::Internal,
            // Everything else (5 = `Other`, 7 = reserved) falls back to `Other`.
            _ => Self::Other,
        }
    }

    /// Raw low-bit representation of the kind.
    #[must_use]
    pub const fn bits(self) -> u8 {
        self as u8
    }
}

/// Capability and in-flight flags stored alongside [`FdKind`].
#[repr(transparent)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FdCaps(u8);

impl FdCaps {
    /// The current poller/engine accepts this fd.
    pub const EVENTABLE: Self = Self(EVENTABLE_BIT);
    /// An `io_uring` operation is in flight for this fd.
    pub const URING: Self = Self(URING_BIT);
    /// `io_uring` is not available (unsupported) for this fd; sticky Raw fallback.
    pub const NOT_URING: Self = Self(NOT_URING_BIT);

    /// No flags set.
    #[must_use]
    pub const fn empty() -> Self {
        Self(0)
    }

    /// Raw bit representation of the flags.
    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }

    const fn from_byte(byte: u8) -> Self {
        Self(byte & FLAGS_MASK)
    }

    /// Whether all flags in `other` are set in `self`.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }
}

// Invalidation coverage: `close`, `dup`/`dup2`/`dup3`,
// `fcntl(F_DUPFD*)`, and (on Linux glibc) `close_range` keep this table in
// sync. `closefrom` (BSD) and `pidfd_getfd` are declared unsupported under OC
// — their rare paths may leave a stale slot until the fd is closed through a
// hooked entry point (RFC 0002 §3.4).
const CHUNK_BITS: usize = 12;
const CHUNK_SIZE: usize = 1 << CHUNK_BITS;
const MAX_SLOTS: usize = 4 * 1024 * 1024;
const CHUNK_COUNT: usize = MAX_SLOTS / CHUNK_SIZE;

// Direct-indexed grow-on-demand table: chunked so lookups stay lock-free and
// growth never reallocates a live chunk referenced by another thread.
static FD_TABLE: [OnceLock<Box<[AtomicU8]>>; CHUNK_COUNT] =
    [const { OnceLock::new() }; CHUNK_COUNT];

fn slot(fd: c_int, allocate: bool) -> Option<&'static AtomicU8> {
    let index = usize::try_from(fd).ok()?;
    if index >= MAX_SLOTS {
        return None;
    }
    let chunk_index = index >> CHUNK_BITS;
    let chunk = if allocate {
        FD_TABLE[chunk_index].get_or_init(|| {
            (0..CHUNK_SIZE)
                .map(|_| AtomicU8::new(0))
                .collect::<Box<[_]>>()
        })
    } else {
        FD_TABLE[chunk_index].get()?
    };
    Some(&chunk[index & (CHUNK_SIZE - 1)])
}

#[cfg(all(target_os = "linux", feature = "completion_io"))]
fn io_uring_backend() -> bool {
    crate::io::operator::support_io_uring()
}

#[cfg(not(all(target_os = "linux", feature = "completion_io")))]
fn io_uring_backend() -> bool {
    false
}

#[cfg(target_os = "linux")]
static PROBE_EPOLL: LazyLock<Option<c_int>> = LazyLock::new(|| {
    let epfd = unsafe { (*crate::common::constants::unix::epoll_create1)(libc::EPOLL_CLOEXEC) };
    (epfd >= 0).then_some(epfd)
});

// Nested epoll is allowed by the kernel (`epoll_ctl(ADD, other_epfd)` succeeds),
// but RFC 0002 classifies `epoll` fds as `Other` without `EVENTABLE` — they are
// dispatchers, not IO sources. Probe non-destructively: `DEL` on a non-epoll
// epfd fails with `EINVAL`, while on an epoll fd it fails with `ENOENT` because
// the probe poller is not registered there.
#[cfg(target_os = "linux")]
fn is_epoll_fd(fd: c_int) -> bool {
    let Some(epfd) = *PROBE_EPOLL else {
        return false;
    };
    let mut event = libc::epoll_event { events: 0, u64: 0 };
    let result = unsafe {
        (*crate::common::constants::unix::epoll_ctl)(fd, libc::EPOLL_CTL_DEL, epfd, &raw mut event)
    };
    result == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT)
}

#[cfg(not(target_os = "linux"))]
fn is_epoll_fd(_fd: c_int) -> bool {
    false
}

#[cfg(target_os = "linux")]
fn probe_eventable(fd: c_int) -> bool {
    let Some(epfd) = *PROBE_EPOLL else {
        return false;
    };
    let mut event = libc::epoll_event {
        events: libc::EPOLLIN as u32,
        u64: 0,
    };
    let added = unsafe {
        (*crate::common::constants::unix::epoll_ctl)(epfd, libc::EPOLL_CTL_ADD, fd, &raw mut event)
    };
    if added != 0 {
        return false;
    }
    let _ = unsafe {
        (*crate::common::constants::unix::epoll_ctl)(
            epfd,
            libc::EPOLL_CTL_DEL,
            fd,
            std::ptr::null_mut(),
        )
    };
    true
}

#[cfg(any(
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "openbsd",
    target_os = "netbsd"
))]
static PROBE_KQUEUE: LazyLock<Option<c_int>> = LazyLock::new(|| {
    let kq = unsafe { (*crate::common::constants::unix::kqueue)() };
    if kq >= 0 {
        _ = unsafe {
            (*crate::common::constants::unix::fcntl)(kq, libc::F_SETFD, libc::FD_CLOEXEC)
        };
    }
    (kq >= 0).then_some(kq)
});

#[cfg(any(
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "openbsd",
    target_os = "netbsd"
))]
fn probe_eventable(fd: c_int) -> bool {
    let Some(kq) = *PROBE_KQUEUE else {
        return false;
    };
    let Ok(ident) = libc::uintptr_t::try_from(fd) else {
        return false;
    };
    let mut event: libc::kevent = unsafe { std::mem::zeroed() };
    event.ident = ident;
    event.filter = libc::EVFILT_READ;
    event.flags = libc::EV_ADD;
    let added = unsafe {
        (*crate::common::constants::unix::kevent)(
            kq,
            &raw const event,
            1,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        )
    };
    if added < 0 {
        return false;
    }
    event.flags = libc::EV_DELETE;
    let _ = unsafe {
        (*crate::common::constants::unix::kevent)(
            kq,
            &raw const event,
            1,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        )
    };
    true
}

#[cfg(not(any(
    target_os = "linux",
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "openbsd",
    target_os = "netbsd"
)))]
fn probe_eventable(_fd: c_int) -> bool {
    false
}

fn classify(fd: SystemFd) -> Option<(FdKind, FdCaps)> {
    let mut stat = unsafe { std::mem::zeroed::<libc::stat>() };
    let result = unsafe { (*crate::common::constants::unix::fstat)(fd.raw(), &raw mut stat) };
    if result != 0 {
        return None;
    }
    let kind = match stat.st_mode & libc::S_IFMT {
        libc::S_IFSOCK => FdKind::Socket,
        libc::S_IFREG | libc::S_IFDIR | libc::S_IFBLK => FdKind::File,
        libc::S_IFIFO => FdKind::Pipe,
        libc::S_IFCHR => FdKind::Char,
        _ => FdKind::Other,
    };
    let caps = match kind {
        FdKind::Socket | FdKind::Pipe | FdKind::Char => FdCaps::EVENTABLE,
        FdKind::File if io_uring_backend() => FdCaps::EVENTABLE,
        FdKind::Other if !is_epoll_fd(fd.raw()) && probe_eventable(fd.raw()) => FdCaps::EVENTABLE,
        _ => FdCaps::empty(),
    };
    Some((kind, caps))
}

fn load_or_classify(fd: SystemFd) -> (FdKind, FdCaps) {
    if let Some(slot) = slot(fd.raw(), false) {
        let byte = slot.load(Ordering::Acquire);
        let kind = FdKind::decode(byte);
        if kind != FdKind::Empty {
            return (kind, FdCaps::from_byte(byte));
        }
    }
    let Some((kind, caps)) = classify(fd) else {
        // EBADF/out-of-range lookup: do not cache; the fd may be reused.
        return (FdKind::Other, FdCaps::empty());
    };
    let value = kind.bits() | caps.bits();
    if let Some(slot) = slot(fd.raw(), true) {
        let mut current = slot.load(Ordering::Acquire);
        loop {
            let current_kind = FdKind::decode(current);
            if current_kind != FdKind::Empty {
                return (current_kind, FdCaps::from_byte(current));
            }
            match slot.compare_exchange_weak(current, value, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => return (kind, caps),
                Err(actual) => current = actual,
            }
        }
    }
    (kind, caps)
}

fn ensure_slot(fd: SystemFd) -> Option<&'static AtomicU8> {
    let _ = load_or_classify(fd);
    slot(fd.raw(), false)
        .filter(|slot| FdKind::decode(slot.load(Ordering::Acquire)) != FdKind::Empty)
}

pub(super) fn fd_kind(fd: SystemFd) -> FdKind {
    load_or_classify(fd).0
}

pub(super) fn fd_caps(fd: SystemFd) -> FdCaps {
    load_or_classify(fd).1
}

pub(super) fn fd_has_cap(fd: SystemFd, cap: FdCaps) -> bool {
    load_or_classify(fd).1.contains(cap)
}

pub(super) fn set_fd_cap(fd: SystemFd, cap: FdCaps) {
    if let Some(slot) = ensure_slot(fd) {
        let _ = slot.fetch_or(cap.bits(), Ordering::AcqRel);
    }
}

pub(super) fn try_set_fd_cap(fd: SystemFd, cap: FdCaps) -> bool {
    let bits = cap.bits();
    let Some(slot) = ensure_slot(fd) else {
        return false;
    };
    let mut current = slot.load(Ordering::Acquire);
    loop {
        if current & bits != 0 {
            return false;
        }
        match slot.compare_exchange_weak(
            current,
            current | bits,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return true,
            Err(actual) => current = actual,
        }
    }
}

pub(super) fn clear_fd_cap(fd: SystemFd, cap: FdCaps) {
    if let Some(slot) = ensure_slot(fd) {
        let _ = slot.fetch_and(!cap.bits(), Ordering::AcqRel);
    }
}

pub(super) fn set_fd_state(fd: SystemFd, kind: FdKind, caps: FdCaps) -> bool {
    if let Some(slot) = slot(fd.raw(), true) {
        slot.store(kind.bits() | caps.bits(), Ordering::Release);
        return true;
    }
    false
}

pub(super) fn duplicate_fd_slot(old: SystemFd, new: SystemFd) {
    let value = slot(old.raw(), false).map_or(0, |slot| slot.load(Ordering::Acquire));
    if value == 0 {
        clear_fd_slot(new);
        return;
    }
    if let Some(slot) = slot(new.raw(), true) {
        slot.store(value, Ordering::Release);
    }
}

pub(super) fn clear_fd_slot(fd: SystemFd) {
    if let Some(slot) = slot(fd.raw(), false) {
        slot.store(0, Ordering::Release);
    }
}

pub(super) fn clear_fd_range(first: usize, last_inclusive: usize) {
    if first > last_inclusive || first >= MAX_SLOTS {
        return;
    }
    let last = last_inclusive.min(MAX_SLOTS - 1);
    let first_chunk = first >> CHUNK_BITS;
    let last_chunk = last >> CHUNK_BITS;
    for (chunk_index, table_chunk) in FD_TABLE
        .iter()
        .enumerate()
        .take(last_chunk + 1)
        .skip(first_chunk)
    {
        let Some(chunk) = table_chunk.get() else {
            continue;
        };
        let start = if chunk_index == first_chunk {
            first & (CHUNK_SIZE - 1)
        } else {
            0
        };
        let end = if chunk_index == last_chunk {
            last & (CHUNK_SIZE - 1)
        } else {
            CHUNK_SIZE - 1
        };
        for index in start..=end {
            chunk[index].store(0, Ordering::Release);
        }
    }
}

pub(super) fn set_non_blocking_flag(fd: SystemFd, on: bool) -> bool {
    let fd = fd.raw();
    let flags = unsafe { (*crate::common::constants::unix::fcntl)(fd, libc::F_GETFL) };
    if flags < 0 {
        return false;
    }
    unsafe {
        (*crate::common::constants::unix::fcntl)(
            fd,
            libc::F_SETFL,
            if on {
                flags | libc::O_NONBLOCK
            } else {
                flags & !libc::O_NONBLOCK
            },
        ) == 0
    }
}

fn query_time_limit(fd: SystemFd, option: c_int) -> Option<u64> {
    unsafe {
        let mut tv: libc::timeval = std::mem::zeroed();
        let mut len = libc::socklen_t::try_from(size_of::<libc::timeval>()).expect("overflow");
        if (*crate::common::constants::unix::getsockopt)(
            fd.raw(),
            libc::SOL_SOCKET,
            option,
            std::ptr::from_mut(&mut tv).cast(),
            &raw mut len,
        ) == -1
        {
            let error = std::io::Error::last_os_error();
            if Some(libc::ENOTSOCK) == error.raw_os_error() {
                // not a socket
                return None;
            }
            panic!("getsockopt failed: {error}");
        }
        Some(get_time_limit(&tv))
    }
}

pub(super) fn query_send_time_limit(fd: SystemFd) -> Option<u64> {
    query_time_limit(fd, libc::SO_SNDTIMEO)
}

pub(super) fn query_recv_time_limit(fd: SystemFd) -> Option<u64> {
    query_time_limit(fd, libc::SO_RCVTIMEO)
}

pub(crate) fn get_time_limit(tv: &libc::timeval) -> u64 {
    let mut time_limit = u64::try_from(tv.tv_sec)
        .expect("overflow")
        .saturating_mul(1_000_000_000)
        .saturating_add(
            u64::try_from(tv.tv_usec)
                .expect("overflow")
                .saturating_mul(1_000),
        );
    if 0 == time_limit {
        // 取消超时
        time_limit = u64::MAX;
    }
    time_limit
}
