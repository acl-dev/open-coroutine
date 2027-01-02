use crate::impl_display_by_debug;
use atomic_enum::atomic_enum;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// Recommended stack size for coroutines.
pub const DEFAULT_STACK_SIZE: usize = 128 * 1024;

/// C `ioctl(2)` request-number type on this target.
///
/// glibc, the BSDs and Apple libc declare the request as `c_ulong`; musl,
/// Android and several other Unix targets declare it as `c_int`.
#[cfg(all(
    unix,
    any(
        all(target_os = "linux", any(target_env = "gnu", target_env = "uclibc")),
        all(target_os = "l4re", target_env = "uclibc"),
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "haiku",
        target_os = "hurd",
        target_os = "redox",
    )
))]
pub type IoctlRequest = std::ffi::c_ulong;

/// C `ioctl(2)` request-number type on this target.
///
/// See the `c_ulong` alias above for the target split.
#[cfg(all(
    unix,
    not(any(
        all(target_os = "linux", any(target_env = "gnu", target_env = "uclibc")),
        all(target_os = "l4re", target_env = "uclibc"),
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "haiku",
        target_os = "hurd",
        target_os = "redox",
    ))
))]
pub type IoctlRequest = std::ffi::c_int;

#[cfg(unix)]
cfg_if::cfg_if! {
    if #[cfg(any(
        target_os = "android",
        target_os = "cygwin",
        target_os = "dragonfly",
        target_os = "emscripten",
        target_os = "freebsd",
        target_os = "haiku",
        target_os = "hurd",
        target_os = "illumos",
        target_os = "l4re",
        target_os = "linux",
        target_os = "netbsd",
        target_os = "nuttx",
        target_os = "openbsd",
        target_os = "redox",
        target_os = "solaris",
    ))] {
        /// `SOCK_NONBLOCK` for `socket`/`socketpair`/`accept4`.
        pub const SOCK_NONBLOCK: std::ffi::c_int = libc::SOCK_NONBLOCK;
    } else {
        /// `0` where libc does not define `SOCK_NONBLOCK` (e.g. Apple).
        pub const SOCK_NONBLOCK: std::ffi::c_int = 0;
    }
}

/// A user data used to indicate the timeout of `io_uring_enter`.
#[cfg(all(target_os = "linux", feature = "completion_io"))]
pub const IO_URING_TIMEOUT_USERDATA: u64 = u64::MAX - 1;

/// Coroutine global queue bean name.
pub const COROUTINE_GLOBAL_QUEUE_BEAN: &str = "coroutineGlobalQueueBean";

/// Task global queue bean name.
pub const TASK_GLOBAL_QUEUE_BEAN: &str = "taskGlobalQueueBean";

/// Monitor bean name.
pub const MONITOR_BEAN: &str = "monitorBean";

/// Config bean name.
pub const CONFIG_BEAN: &str = "configBean";

/// Key of the executing scheduler injected into a coroutine local.
pub const CURRENT_SCHEDULER_KEY: &str = "currentSchedulerKey";

/// Key of the executing coroutine pool injected into a coroutine local.
pub const CURRENT_COROUTINE_POOL_KEY: &str = "currentCoroutinePoolKey";

/// Key of the executing event loop injected into a coroutine local.
pub const CURRENT_EVENT_LOOP_KEY: &str = "currentEventLoopKey";

/// Key of the pool that submitted (owns) a coroutine, stored in its local.
pub const OWNER_CTX_KEY: &str = "ownerCtxKey";

/// Default time slice.
pub const SLICE: Duration = Duration::from_millis(10);

/// Preemption threshold: a coroutine that keeps `Running` longer than this is
/// treated as CPU-bound and gets a preempt signal.
///
/// Same value as [`SLICE`], but an independent meaning: the slice bounds a
/// scheduling turn, the threshold bounds how long a coroutine may run before
/// the monitor asks for a preemption.
pub const PREEMPT_THRESHOLD: Duration = Duration::from_millis(10);

/// Get the cpu count
#[must_use]
pub fn cpu_count() -> usize {
    static CPU_COUNT: LazyLock<usize> = LazyLock::new(|| {
        // Prefer the affinity-aware enumeration: `num_cpus::get` counts
        // online CPUs and ignores cgroup quotas / process affinity masks.
        #[cfg(feature = "io")]
        {
            if let Some(ids) = core_affinity::get_core_ids().filter(|ids| !ids.is_empty()) {
                return ids.len();
            }
        }
        num_cpus::get()
    });
    *CPU_COUNT
}

/// Core IDs this process may run on.
///
/// `core_affinity::get_core_ids` reflects the sched / process affinity mask,
/// so the list can be non-contiguous (e.g. cpuset `8-15` in a container) —
/// callers must index into this list, never assume ids `0..n`. Falls back to
/// synthetic `0..cpu_count()` ids where enumeration is unsupported;
/// `set_for_current` then fails and the caller only logs a warning.
#[cfg(feature = "io")]
#[must_use]
pub fn core_ids() -> Vec<core_affinity::CoreId> {
    core_affinity::get_core_ids()
        .filter(|ids| !ids.is_empty())
        .unwrap_or_else(|| {
            (0..cpu_count())
                .map(|id| core_affinity::CoreId { id })
                .collect()
        })
}

/// Enums used to describe pool state
#[atomic_enum]
#[repr(C)]
#[derive(Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum PoolState {
    /// The pool is running.
    Running,
    /// The pool is stopping.
    Stopping,
    /// The pool is stopped.
    Stopped,
}

impl_display_by_debug!(PoolState);

/// Enums used to describe syscall
#[allow(non_camel_case_types, missing_docs)]
#[repr(C)]
#[derive(Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum SyscallName {
    #[cfg(windows)]
    Sleep,
    sleep,
    usleep,
    nanosleep,
    poll,
    select,
    #[cfg(any(target_os = "linux", target_os = "android"))]
    ppoll,
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pselect,
    #[cfg(target_os = "linux")]
    accept4,
    #[cfg(target_os = "linux")]
    pipe2,
    #[cfg(target_os = "linux")]
    eventfd,
    #[cfg(target_os = "linux")]
    timerfd_create,
    #[cfg(target_os = "linux")]
    signalfd,
    #[cfg(target_os = "linux")]
    inotify_init,
    #[cfg(target_os = "linux")]
    inotify_init1,
    #[cfg(target_os = "linux")]
    epoll_create,
    #[cfg(target_os = "linux")]
    epoll_ctl,
    #[cfg(target_os = "linux")]
    epoll_create1,
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    close_range,
    #[cfg(target_os = "linux")]
    epoll_wait,
    #[cfg(target_os = "linux")]
    epoll_pwait,
    #[cfg(target_os = "linux")]
    io_uring_enter,
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "tvos",
        target_os = "watchos",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "openbsd",
        target_os = "netbsd"
    ))]
    kqueue,
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "tvos",
        target_os = "watchos",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "openbsd",
        target_os = "netbsd"
    ))]
    kevent,
    #[cfg(windows)]
    iocp,
    setsockopt,
    #[cfg(unix)]
    getsockopt,
    recv,
    #[cfg(windows)]
    WSARecv,
    recvfrom,
    read,
    pread,
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pread64,
    readv,
    preadv,
    recvmsg,
    connect,
    listen,
    accept,
    #[cfg(windows)]
    WSAAccept,
    shutdown,
    close,
    #[cfg(windows)]
    closesocket,
    socket,
    #[cfg(unix)]
    socketpair,
    #[cfg(unix)]
    pipe,
    #[cfg(unix)]
    fcntl,
    #[cfg(unix)]
    ioctl,
    #[cfg(unix)]
    dup,
    #[cfg(unix)]
    dup2,
    #[cfg(any(target_os = "linux", target_os = "android"))]
    dup3,
    #[cfg(windows)]
    WSASocketW,
    #[cfg(windows)]
    ioctlsocket,
    #[cfg(windows)]
    WSAIoctl,
    #[cfg(windows)]
    WSAEventSelect,
    #[cfg(windows)]
    WSADuplicateSocketW,
    send,
    #[cfg(windows)]
    WSASend,
    sendto,
    write,
    pwrite,
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pwrite64,
    writev,
    pwritev,
    sendmsg,
    fsync,
    renameat,
    #[cfg(target_os = "linux")]
    renameat2,
    mkdir,
    mkdirat,
    rmdir,
    lseek,
    openat,
    link,
    unlink,
    stat,
    lstat,
    fstat,
    fstatat,
    #[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "android"))]
    stat64,
    #[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "android"))]
    lstat64,
    #[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "android"))]
    fstat64,
    #[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "android"))]
    fstatat64,
    #[cfg(any(target_env = "gnu", target_env = "musl", target_os = "android"))]
    statx,
    mmap,
    #[cfg(unix)]
    sigemptyset,
    #[cfg(unix)]
    sigaddset,
    munmap,
    sigaction,
    pthread_sigmask,
    sigprocmask,
    pthread_kill,
    #[cfg(any(target_os = "linux", target_os = "android"))]
    gettid,
    #[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "android"))]
    tgkill,
    getpid,
    pthread_cond_wait,
    pthread_cond_timedwait,
    #[cfg(target_vendor = "apple")]
    pthread_cond_timedwait_relative_np,
    #[cfg(target_vendor = "apple")]
    dispatch_time,
    #[cfg(target_vendor = "apple")]
    dispatch_semaphore_create,
    #[cfg(target_vendor = "apple")]
    dispatch_semaphore_wait,
    #[cfg(target_vendor = "apple")]
    dispatch_semaphore_signal,
    #[cfg(target_vendor = "apple")]
    dispatch_release,
    pthread_mutex_trylock,
    pthread_mutex_lock,
    pthread_mutex_unlock,
    pthread_rwlock_rdlock,
    pthread_rwlock_wrlock,
    pthread_rwlock_tryrdlock,
    pthread_rwlock_trywrlock,
    pthread_rwlock_unlock,
    #[cfg(windows)]
    CreateFileW,
    #[cfg(windows)]
    ReadFile,
    #[cfg(windows)]
    WriteFile,
    #[cfg(windows)]
    CloseHandle,
    #[cfg(windows)]
    SetFilePointerEx,
    #[cfg(windows)]
    WaitOnAddress,
    #[cfg(windows)]
    WSAPoll,
    /// Raw `libc::syscall` entry point — registry key for the generic
    /// syscall interpose on Linux/Android, not a dispatchable syscall.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    syscall,
    /// `futex` has no libc symbol — it is reachable only through
    /// `syscall(SYS_futex, ...)`; nothing is ever registered under this
    /// name and its real entry is the generic `syscall` trampoline.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    futex,
    /// panic!
    #[cfg(unix)]
    abort,
    /// Itanium C++ ABI unwinder entry — the `panic = "unwind"` path on unix
    /// and `windows-gnu` (libgcc).
    #[cfg(any(unix, all(windows, target_env = "gnu")))]
    _Unwind_RaiseException,
    /// Frame-walk entry used by `std::backtrace` on unix (libgcc/libunwind).
    #[cfg(unix)]
    _Unwind_Backtrace,
    /// Current-frame instruction pointer, used by `std::backtrace` frame
    /// construction on targets with the direct libunwind accessor API.
    #[cfg(all(
        unix,
        not(any(
            all(target_os = "android", target_arch = "arm"),
            all(target_os = "freebsd", target_arch = "arm"),
            all(target_os = "linux", target_arch = "arm"),
            all(target_os = "horizon", target_arch = "arm"),
            all(target_os = "rtems", target_arch = "arm"),
            all(target_os = "vita", target_arch = "arm"),
            all(target_os = "nuttx", target_arch = "arm"),
        ))
    ))]
    _Unwind_GetIP,
    /// Current-frame stack pointer, used by `std::backtrace` frame construction
    /// on the direct libunwind accessor API (except Linux s390x).
    #[cfg(all(
        unix,
        not(any(
            all(target_os = "android", target_arch = "arm"),
            all(target_os = "freebsd", target_arch = "arm"),
            all(target_os = "linux", target_arch = "arm"),
            all(target_os = "horizon", target_arch = "arm"),
            all(target_os = "rtems", target_arch = "arm"),
            all(target_os = "vita", target_arch = "arm"),
            all(target_os = "nuttx", target_arch = "arm"),
        )),
        not(all(target_os = "linux", target_arch = "s390x"))
    ))]
    _Unwind_GetCFA,
    /// General-register accessor used for the stack pointer on Linux s390x
    /// because `_Unwind_GetCFA` there returns a biased value.
    #[cfg(all(unix, target_os = "linux", target_arch = "s390x"))]
    _Unwind_GetGR,
    /// Enclosing-function lookup used by `std::backtrace` symbol resolution on
    /// the direct libunwind accessor API.
    #[cfg(all(
        unix,
        not(any(
            all(target_os = "android", target_arch = "arm"),
            all(target_os = "freebsd", target_arch = "arm"),
            all(target_os = "linux", target_arch = "arm"),
            all(target_os = "horizon", target_arch = "arm"),
            all(target_os = "rtems", target_arch = "arm"),
            all(target_os = "vita", target_arch = "arm"),
            all(target_os = "nuttx", target_arch = "arm"),
        ))
    ))]
    _Unwind_FindEnclosingFunction,
    /// ARM register accessor backing the `std::backtrace` emulated
    /// `_Unwind_GetIP`/stack-pointer helpers on low-level ARM targets.
    #[cfg(all(
        unix,
        any(
            all(target_os = "android", target_arch = "arm"),
            all(target_os = "freebsd", target_arch = "arm"),
            all(target_os = "linux", target_arch = "arm"),
            all(target_os = "horizon", target_arch = "arm"),
            all(target_os = "rtems", target_arch = "arm"),
            all(target_os = "vita", target_arch = "arm"),
            all(target_os = "nuttx", target_arch = "arm"),
        )
    ))]
    _Unwind_VRS_Get,
    /// SEH raise entry — `panic = "unwind"` reaches it through
    /// `_CxxThrowException` on `windows-msvc`; on `windows-gnu` it covers
    /// any SEH exception raised through the Win32 API.
    #[cfg(windows)]
    RaiseException,
    /// Stack-context capture used by `std::backtrace` on Windows
    /// (kernel32 forwarder to ntdll).
    #[cfg(all(windows, any(target_arch = "x86_64", target_arch = "arm64ec")))]
    RtlCaptureContext,
    /// Runtime-function lookup used by `std::backtrace` frame walking.
    #[cfg(all(windows, any(target_arch = "x86_64", target_arch = "arm64ec")))]
    RtlLookupFunctionEntry,
    /// Virtual unwind step used by `std::backtrace` frame walking.
    #[cfg(all(windows, any(target_arch = "x86_64", target_arch = "arm64ec")))]
    RtlVirtualUnwind,
    MAX,
}

impl SyscallName {
    /// Get the `NIO` syscall.
    #[must_use]
    pub fn nio() -> Self {
        cfg_if::cfg_if! {
            if #[cfg(target_os = "linux")] {
                Self::epoll_wait
            } else if #[cfg(any(
                target_os = "macos",
                target_os = "ios",
                target_os = "tvos",
                target_os = "watchos",
                target_os = "freebsd",
                target_os = "dragonfly",
                target_os = "openbsd",
                target_os = "netbsd"
            ))] {
                Self::kevent
            } else if #[cfg(windows)] {
                Self::iocp
            } else {
                compile_error!("unsupported")
            }
        }
    }
}

impl_display_by_debug!(SyscallName);

impl From<SyscallName> for &str {
    fn from(val: SyscallName) -> Self {
        format!("{val}").leak()
    }
}

/// Enums used to describe syscall state
#[repr(C)]
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum SyscallState {
    ///执行中
    Executing,
    ///被挂起到指定时间后继续执行，参数为 monotonic 时间戳（ns）
    Suspend(u64),
    ///到指定时间戳后回来，期间系统调用可能没执行完毕
    ///对于sleep系列，这个状态表示正常完成
    Timeout,
    ///系统调用回调成功
    Callback,
}

impl_display_by_debug!(SyscallState);

/// Enums used to describe coroutine state
#[repr(C)]
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum CoroutineState<Y, R> {
    ///The coroutine is ready to run.
    Ready,
    ///The coroutine is running.
    Running,
    ///The coroutine resumes execution after the specified time has been suspended(with a given value).
    ///
    /// The timestamp is monotonic ns.
    Suspend(Y, u64),
    ///The coroutine enters the syscall.
    Syscall(Y, SyscallName, SyscallState),
    /// The coroutine canceled.
    Canceled,
    /// The coroutine completed with a return value.
    Complete(R),
    /// The coroutine completed with an error message.
    Error(&'static str),
}

impl_display_by_debug!(CoroutineState<Y, R>);

/// Original (unhooked) syscall entry points, keyed by [`SyscallName`].
///
/// `open-coroutine-hook` registers each trampoline (`minhook` on Windows,
/// `dlsym(RTLD_NEXT)` on unix) here; the per-syscall statics in `unix` and
/// `windows` resolve through it so callers never re-enter the detour.
///
/// This must stay const-initialized and lock-free: registration runs inside
/// the hook's per-syscall `LazyLock` initializers, and lookups run inside the
/// `unix`/`windows` statics' initializers — both can be reached while a
/// hooked symbol is mid-resolution. A lazily-initialized map whose
/// constructor calls back into hooked symbols self-deadlocks (e.g.
/// `DashMap::new` calls `available_parallelism`, which reads cgroup files
/// via `read()` on Linux, re-entering the `read` hook's `LazyLock` init on the
/// same thread). The flat array is indexed by the `SyscallName` discriminant;
/// `MAX` is one past the last variant on every target, so it bounds the length.
static REAL_SYSCALLS: [AtomicUsize; SyscallName::MAX as usize] =
    [const { AtomicUsize::new(0) }; SyscallName::MAX as usize];

/// Looks up the original entry point registered for `name`.
pub(crate) fn real_syscall_ptr(name: SyscallName) -> Option<usize> {
    let index = name as usize;
    if index >= REAL_SYSCALLS.len() {
        return None;
    }
    let ptr = REAL_SYSCALLS[index].load(Ordering::Acquire);
    (ptr != 0).then_some(ptr)
}

/// Registers the original entry point for `name`.
///
/// Called by `open-coroutine-hook` for every hook it installs.
#[doc(hidden)]
pub fn register_real_syscall(name: SyscallName, ptr: usize) {
    let index = name as usize;
    if index < REAL_SYSCALLS.len() {
        REAL_SYSCALLS[index].store(ptr, Ordering::Release);
    }
}

/// Resolved original entry points for syscalls interposed by
/// `open-coroutine-hook` on unix. Each item is a `LazyLock` fn pointer resolved
/// once — the hook registry first, then `dlsym(RTLD_NEXT)`, then the plain
/// `libc::` symbol when no hook is installed.
#[cfg(unix)]
pub mod unix;

/// Resolved original entry points for APIs patched by `open-coroutine-hook`
/// on Windows. Each item is a `LazyLock` fn pointer resolved once — the minhook
/// trampoline registered by the hook first, then the direct `windows_sys`
/// import when no hook is installed.
#[cfg(windows)]
pub mod windows;
