use libc::{
    fd_set, iovec, mode_t, msghdr, nfds_t, off_t, pollfd, pthread_cond_t, pthread_mutex_t,
    pthread_rwlock_t, size_t, sockaddr, socklen_t, ssize_t, timespec, timeval,
};
use std::ffi::{c_char, c_int, c_uint, c_void};

// check https://www.rustwiki.org.cn/en/reference/introduction.html for help information
#[allow(unused_macros)]
macro_rules! impl_hook {
    // C-variadic entry points (e.g. `syscall`): the `...` is matched literally.
    // The detour keeps libc's `fn(.., ...)` prototype and forwards the
    // caller's `va_list` to the core entry as a named `VaList` parameter —
    // the only supported way to pass C variadic arguments through.
    ( $field_name: ident, $syscall: ident($($arg: ident : $arg_type: ty),+ , ...) -> $result: ty ) => {
        #[allow(suspicious_runtime_symbol_definitions, clippy::missing_safety_doc)]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $syscall(
            $($arg: $arg_type,)*
            args: ...
        ) -> $result {
            static $field_name: std::sync::LazyLock<
                unsafe extern "C" fn($($arg_type),*, ...) -> $result,
            > = std::sync::LazyLock::new(|| unsafe {
                let syscall: &str = open_coroutine_core::common::constants::SyscallName::$syscall.into();
                let symbol = std::ffi::CString::new(String::from(syscall))
                    .unwrap_or_else(|_| panic!("can not transfer \"{syscall}\" to CString"));
                let ptr = libc::dlsym(libc::RTLD_NEXT, symbol.as_ptr());
                assert!(!ptr.is_null(), "syscall \"{syscall}\" not found !");
                // Publish the real entry point so the Raw layer and internal
                // callers reach it without re-entering this interposed symbol.
                open_coroutine_core::common::constants::register_real_syscall(
                    open_coroutine_core::common::constants::SyscallName::$syscall,
                    ptr as usize,
                );
                std::mem::transmute(ptr)
            });
            // Resolve and register the real entry point, then hand off to the
            // dispatch chain unconditionally — the facade layer decides
            // whether this call is dispatched or bypassed.
            let _ = std::sync::LazyLock::force(&$field_name);
            // SAFETY: `args` is the caller's `va_list`; the core entry accepts
            // it as a named `VaList` parameter, preserving every argument.
            open_coroutine_core::syscall::$syscall($($arg, )* args)
        }
    };
    ( $field_name: ident, $syscall: ident($($arg: ident : $arg_type: ty),* $(,)?) -> $result: ty ) => {
        #[allow(suspicious_runtime_symbol_definitions, non_snake_case)]
        #[unsafe(no_mangle)]
        pub extern "C" fn $syscall(
            $($arg: $arg_type),*
        ) -> $result {
            static $field_name: std::sync::LazyLock<
                extern "C" fn($($arg_type, )*) -> $result,
            > = std::sync::LazyLock::new(|| unsafe {
                let syscall: &str = open_coroutine_core::common::constants::SyscallName::$syscall.into();
                let symbol = std::ffi::CString::new(String::from(syscall))
                    .unwrap_or_else(|_| panic!("can not transfer \"{syscall}\" to CString"));
                let ptr = libc::dlsym(libc::RTLD_NEXT, symbol.as_ptr());
                assert!(!ptr.is_null(), "syscall \"{syscall}\" not found !");
                // Publish the real entry point so the Raw layer and internal
                // callers reach it without re-entering this interposed symbol.
                open_coroutine_core::common::constants::register_real_syscall(
                    open_coroutine_core::common::constants::SyscallName::$syscall,
                    ptr as usize,
                );
                std::mem::transmute(ptr)
            });
            // Resolve and register the real entry point, then hand off to the
            // dispatch chain unconditionally — the facade layer decides
            // whether this call is dispatched or bypassed.
            let _ = std::sync::LazyLock::force(&$field_name);
            open_coroutine_core::syscall::$syscall($($arg, )*)
        }
    }
}

// Unwinder entry points are C-unwind: a callback panic may unwind through
// `_Unwind_Backtrace`. They are not libc symbols, so resolution is
// `dlsym(RTLD_NEXT)` and the core Raw fallback handles direct linking.
#[allow(unused_macros)]
macro_rules! impl_unwind_hook {
    ( $field_name: ident, $syscall: ident($($arg: ident : $arg_type: ty),* $(,)?) -> $result: ty ) => {
        #[allow(
            suspicious_runtime_symbol_definitions,
            non_snake_case,
            clippy::used_underscore_items
        )]
        #[unsafe(no_mangle)]
        pub extern "C-unwind" fn $syscall($($arg: $arg_type),*) -> $result {
            static $field_name: std::sync::LazyLock<
                unsafe extern "C-unwind" fn($($arg_type),*) -> $result,
            > = std::sync::LazyLock::new(|| unsafe {
                let syscall: &str = open_coroutine_core::common::constants::SyscallName::$syscall.into();
                let symbol = std::ffi::CString::new(String::from(syscall))
                    .unwrap_or_else(|_| panic!("can not transfer \"{syscall}\" to CString"));
                let ptr = libc::dlsym(libc::RTLD_NEXT, symbol.as_ptr());
                assert!(!ptr.is_null(), "syscall \"{syscall}\" not found !");
                // Publish the real entry point so the Raw layer and internal
                // callers reach it without re-entering this interposed symbol.
                open_coroutine_core::common::constants::register_real_syscall(
                    open_coroutine_core::common::constants::SyscallName::$syscall,
                    ptr as usize,
                );
                std::mem::transmute(ptr)
            });
            // Resolve and register the real entry point, then hand off to the
            // dispatch chain unconditionally — the facade layer decides
            // whether this call is dispatched or bypassed.
            let _ = std::sync::LazyLock::force(&$field_name);
            open_coroutine_core::syscall::$syscall($($arg, )*)
        }
    }
}

// The following are supported syscall
impl_hook!(SLEEP, sleep(secs: c_uint) -> c_uint);
impl_hook!(USLEEP, usleep(microseconds: c_uint) -> c_int);
impl_hook!(
    NANOSLEEP,
    nanosleep(rqtp: *const timespec, rmtp: *mut timespec) -> c_int
);
impl_hook!(
    SELECT,
    select(
        nfds: c_int,
        readfds: *mut fd_set,
        writefds: *mut fd_set,
        errorfds: *mut fd_set,
        timeout: *mut timeval,
    ) -> c_int
);
impl_hook!(
    SOCKET,
    socket(domain: c_int, type_: c_int, protocol: c_int) -> c_int
);
impl_hook!(
    SETSOCKOPT,
    setsockopt(
        socket: c_int,
        level: c_int,
        name: c_int,
        value: *const c_void,
        option_len: socklen_t,
    ) -> c_int
);
impl_hook!(CLOSE, close(fd: c_int) -> c_int);
impl_hook!(FCNTL, fcntl(fd: c_int, cmd: c_int, ...) -> c_int);
impl_hook!(DUP, dup(fd: c_int) -> c_int);
impl_hook!(DUP2, dup2(oldfd: c_int, newfd: c_int) -> c_int);
#[cfg(any(target_os = "linux", target_os = "android"))]
impl_hook!(
    DUP3,
    dup3(oldfd: c_int, newfd: c_int, flags: c_int) -> c_int
);
impl_hook!(
    SOCKETPAIR,
    socketpair(domain: c_int, ty: c_int, protocol: c_int, sv: *mut c_int) -> c_int
);
impl_hook!(
    CONNECT,
    connect(fd: c_int, address: *const sockaddr, len: socklen_t) -> c_int
);
impl_hook!(LISTEN, listen(fd: c_int, backlog: c_int) -> c_int);
impl_hook!(
    ACCEPT,
    accept(fd: c_int, address: *mut sockaddr, address_len: *mut socklen_t) -> c_int
);
#[cfg(any(
    target_os = "linux",
    target_os = "l4re",
    target_os = "android",
    target_os = "emscripten"
))]
impl_hook!(
    ACCEPT4,
    accept4(fd: c_int, addr: *mut sockaddr, len: *mut socklen_t, flg: c_int) -> c_int
);
impl_hook!(SHUTDOWN, shutdown(fd: c_int, how: c_int) -> c_int);
impl_hook!(
    RECV,
    recv(fd: c_int, buf: *mut c_void, len: size_t, flags: c_int) -> ssize_t
);
impl_hook!(
    RECVFROM,
    recvfrom(
        fd: c_int,
        buf: *mut c_void,
        len: size_t,
        flags: c_int,
        addr: *mut sockaddr,
        addrlen: *mut socklen_t,
    ) -> ssize_t
);
// todo 理论上可以去掉这个，核心还是operator层提交之前没有检查
#[cfg(not(all(target_os = "linux", feature = "completion_io")))]
impl_hook!(
    READ,
    read(fd: c_int, buf: *mut c_void, count: size_t) -> ssize_t
);
impl_hook!(
    PREAD,
    pread(fd: c_int, buf: *mut c_void, count: size_t, offset: off_t) -> ssize_t
);
// Rust std calls `pread64`/`pwrite64` (not `pread`/`pwrite`) for
// `FileExt::read_at`/`write_at` on Linux — verified via `nm -D` on the test
// binaries. They get their own dispatch because `off64_t` stays 64-bit even
// on 32-bit targets where `off_t` is 32-bit.
#[cfg(any(target_os = "linux", target_os = "android"))]
impl_hook!(
    PREAD64,
    pread64(fd: c_int, buf: *mut c_void, count: size_t, offset: libc::off64_t) -> ssize_t
);
impl_hook!(
    READV,
    readv(fd: c_int, iov: *const iovec, iovcnt: c_int) -> ssize_t
);
impl_hook!(
    PREADV,
    preadv(fd: c_int, iov: *const iovec, iovcnt: c_int, offset: off_t) -> ssize_t
);
impl_hook!(
    RECVMSG,
    recvmsg(fd: c_int, msg: *mut msghdr, flags: c_int) -> ssize_t
);
impl_hook!(
    SEND,
    send(fd: c_int, buf: *const c_void, len: size_t, flags: c_int) -> ssize_t
);
impl_hook!(
    SENDTO,
    sendto(
        fd: c_int,
        buf: *const c_void,
        len: size_t,
        flags: c_int,
        addr: *const sockaddr,
        addrlen: socklen_t,
    ) -> ssize_t
);
impl_hook!(
    WRITE,
    write(fd: c_int, buf: *const c_void, count: size_t) -> ssize_t
);
impl_hook!(
    PWRITE,
    pwrite(fd: c_int, buf: *const c_void, count: size_t, offset: off_t) -> ssize_t
);
#[cfg(any(target_os = "linux", target_os = "android"))]
impl_hook!(
    PWRITE64,
    pwrite64(fd: c_int, buf: *const c_void, count: size_t, offset: libc::off64_t) -> ssize_t
);
impl_hook!(
    WRITEV,
    writev(fd: c_int, iov: *const iovec, iovcnt: c_int) -> ssize_t
);
impl_hook!(
    PWRITEV,
    pwritev(fd: c_int, iov: *const iovec, iovcnt: c_int, offset: off_t) -> ssize_t
);
impl_hook!(
    SENDMSG,
    sendmsg(fd: c_int, msg: *const msghdr, flags: c_int) -> ssize_t
);
impl_hook!(
    PTHREAD_COND_WAIT,
    pthread_cond_wait(cond: *mut pthread_cond_t, lock: *mut pthread_mutex_t) -> c_int
);
impl_hook!(
    PTHREAD_COND_TIMEDWAIT,
    pthread_cond_timedwait(
        cond: *mut pthread_cond_t,
        lock: *mut pthread_mutex_t,
        abstime: *const timespec,
    ) -> c_int
);
#[cfg(target_vendor = "apple")]
impl_hook!(
    PTHREAD_COND_TIMEDWAIT_RELATIVE_NP,
    pthread_cond_timedwait_relative_np(
        cond: *mut pthread_cond_t,
        lock: *mut pthread_mutex_t,
        reltime: *const timespec,
    ) -> c_int
);
impl_hook!(
    PTHREAD_MUTEX_TRYLOCK,
    pthread_mutex_trylock(lock: *mut pthread_mutex_t) -> c_int
);
impl_hook!(MKDIR, mkdir(path: *const c_char, mode: mode_t) -> c_int);
impl_hook!(RMDIR, rmdir(path: *const c_char) -> c_int);
impl_hook!(
    LSEEK,
    lseek(fd: c_int, offset: off_t, whence: c_int) -> off_t
);
impl_hook!(LINK, link(src: *const c_char, dst: *const c_char) -> c_int);
impl_hook!(UNLINK, unlink(src: *const c_char) -> c_int);
impl_hook!(FSYNC, fsync(fd: c_int) -> c_int);
impl_hook!(
    MKDIRAT,
    mkdirat(dirfd: c_int, pathname: *const c_char, mode: mode_t) -> c_int
);
impl_hook!(
    RENAMEAT,
    renameat(
        olddirfd: c_int,
        oldpath: *const c_char,
        newdirfd: c_int,
        newpath: *const c_char,
    ) -> c_int
);
#[cfg(target_os = "linux")]
impl_hook!(
    RENAMEAT2,
    renameat2(
        olddirfd: c_int,
        oldpath: *const c_char,
        newdirfd: c_int,
        newpath: *const c_char,
        flags: c_uint,
    ) -> c_int
);
impl_hook!(
    POLL,
    poll(fds: *mut pollfd, nfds: nfds_t, timeout: c_int) -> c_int
);
#[cfg(any(target_os = "linux", target_os = "android"))]
impl_hook!(
    PPOLL,
    ppoll(
        fds: *mut pollfd,
        nfds: nfds_t,
        timeout: *const timespec,
        sigmask: *const libc::sigset_t,
    ) -> c_int
);
#[cfg(any(target_os = "linux", target_os = "android"))]
impl_hook!(
    PSELECT,
    pselect(
        nfds: c_int,
        readfds: *mut fd_set,
        writefds: *mut fd_set,
        errorfds: *mut fd_set,
        timeout: *const timespec,
        sigmask: *const libc::sigset_t,
    ) -> c_int
);
#[cfg(target_os = "linux")]
impl_hook!(
    EPOLL_WAIT,
    epoll_wait(
        epfd: c_int,
        events: *mut libc::epoll_event,
        maxevents: c_int,
        timeout: c_int,
    ) -> c_int
);
#[cfg(target_os = "linux")]
impl_hook!(
    EPOLL_PWAIT,
    epoll_pwait(
        epfd: c_int,
        events: *mut libc::epoll_event,
        maxevents: c_int,
        timeout: c_int,
        sigmask: *const libc::sigset_t,
    ) -> c_int
);
impl_hook!(
    PTHREAD_MUTEX_LOCK,
    pthread_mutex_lock(lock: *mut pthread_mutex_t) -> c_int
);
impl_hook!(
    PTHREAD_MUTEX_UNLOCK,
    pthread_mutex_unlock(lock: *mut pthread_mutex_t) -> c_int
);
impl_hook!(
    PTHREAD_RWLOCK_RDLOCK,
    pthread_rwlock_rdlock(lock: *mut pthread_rwlock_t) -> c_int
);
impl_hook!(
    PTHREAD_RWLOCK_WRLOCK,
    pthread_rwlock_wrlock(lock: *mut pthread_rwlock_t) -> c_int
);
impl_hook!(
    PTHREAD_RWLOCK_TRYRDLOCK,
    pthread_rwlock_tryrdlock(lock: *mut pthread_rwlock_t) -> c_int
);
impl_hook!(
    PTHREAD_RWLOCK_TRYWRLOCK,
    pthread_rwlock_trywrlock(lock: *mut pthread_rwlock_t) -> c_int
);
impl_hook!(
    PTHREAD_RWLOCK_UNLOCK,
    pthread_rwlock_unlock(lock: *mut pthread_rwlock_t) -> c_int
);
// Apple's `std::sync::RwLock` uses the queue backend, whose `Thread::park`
// waits on a libdispatch semaphore rather than `pthread_rwlock_*`.
#[cfg(target_vendor = "apple")]
impl_hook!(DISPATCH_TIME, dispatch_time(when: u64, delta: i64) -> u64);
#[cfg(target_vendor = "apple")]
impl_hook!(
    DISPATCH_SEMAPHORE_CREATE,
    dispatch_semaphore_create(value: isize) -> *mut c_void
);
#[cfg(target_vendor = "apple")]
impl_hook!(
    DISPATCH_SEMAPHORE_WAIT,
    dispatch_semaphore_wait(dsema: *mut c_void, timeout: u64) -> isize
);
#[cfg(target_vendor = "apple")]
impl_hook!(
    DISPATCH_SEMAPHORE_SIGNAL,
    dispatch_semaphore_signal(dsema: *mut c_void) -> isize
);
#[cfg(target_vendor = "apple")]
impl_hook!(
    DISPATCH_RELEASE,
    dispatch_release(object: *mut c_void) -> ()
);
// Panic-path coverage: stat family, mmap family and signal entry points used
// by the panic hook, unwind and abort paths.
impl_hook!(
    STAT,
    stat(path: *const c_char, buf: *mut libc::stat) -> c_int
);
impl_hook!(
    LSTAT,
    lstat(path: *const c_char, buf: *mut libc::stat) -> c_int
);
impl_hook!(FSTAT, fstat(fildes: c_int, buf: *mut libc::stat) -> c_int);
impl_hook!(
    FSTATAT,
    fstatat(dirfd: c_int, pathname: *const c_char, buf: *mut libc::stat, flags: c_int) -> c_int
);
#[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "android"))]
impl_hook!(
    STAT64,
    stat64(path: *const c_char, buf: *mut libc::stat64) -> c_int
);
#[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "android"))]
impl_hook!(
    LSTAT64,
    lstat64(path: *const c_char, buf: *mut libc::stat64) -> c_int
);
#[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "android"))]
impl_hook!(
    FSTAT64,
    fstat64(fildes: c_int, buf: *mut libc::stat64) -> c_int
);
#[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "android"))]
impl_hook!(
    FSTATAT64,
    fstatat64(dirfd: c_int, pathname: *const c_char, buf: *mut libc::stat64, flags: c_int) -> c_int
);
#[cfg(any(target_env = "gnu", target_env = "musl", target_os = "android"))]
impl_hook!(
    STATX,
    statx(
        dirfd: c_int,
        pathname: *const c_char,
        flags: c_int,
        mask: c_uint,
        statxbuf: *mut libc::statx,
    ) -> c_int
);
// `mmap`/`munmap` are deliberately NOT hooked: corosensei allocates every
// coroutine stack through them, so interposition puts the whole dispatch +
// tracing facade on the stack-growth path itself — on a nearly-exhausted
// coroutine stack the extra frames overflow the guard page (SIGSEGV in
// scalable_stack). The core `syscall::mmap`/`munmap` facades remain available
// for internal callers; the panic path does not need them interposed.
impl_hook!(
    SIGACTION,
    sigaction(signum: c_int, act: *const libc::sigaction, oldact: *mut libc::sigaction) -> c_int
);
impl_hook!(SIGEMPTYSET, sigemptyset(set: *mut libc::sigset_t) -> c_int);
impl_hook!(
    SIGADDSET,
    sigaddset(set: *mut libc::sigset_t, signum: c_int) -> c_int
);
impl_hook!(
    PTHREAD_SIGMASK,
    pthread_sigmask(how: c_int, set: *const libc::sigset_t, oldset: *mut libc::sigset_t) -> c_int
);
impl_hook!(
    SIGPROCMASK,
    sigprocmask(how: c_int, set: *const libc::sigset_t, oldset: *mut libc::sigset_t) -> c_int
);
impl_hook!(
    PTHREAD_KILL,
    pthread_kill(thread: libc::pthread_t, sig: c_int) -> c_int
);
#[cfg(any(target_os = "linux", target_os = "android"))]
impl_hook!(GETTID, gettid() -> libc::pid_t);
#[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "android"))]
impl_hook!(
    TGKILL,
    tgkill(tgid: libc::pid_t, tid: libc::pid_t, sig: c_int) -> c_int
);
impl_hook!(GETPID, getpid() -> libc::pid_t);
impl_hook!(ABORT, abort() -> !);
// `syscall()` is the only route to `SYS_futex` — no `libc::futex` symbol
// exists — which is how std's `Mutex`/`Condvar` waits reach the hook on
// Linux/Android. The detour keeps libc's variadic prototype; the core
// router consumes exactly the slots each `SYS_*` number declares.
#[cfg(any(target_os = "linux", target_os = "android"))]
impl_hook!(SYSCALL, syscall(number: libc::c_long, ...) -> libc::c_long);

// Itanium unwinder entry: a successful raise transfers control to a landing
// pad instead of returning through this hook, so the core wrapper uses the
// `unwind` facade form that skips `SyscallState` transitions. Resolution and
// registration are the same as the `std::backtrace` hooks below.
#[cfg(unix)]
impl_unwind_hook!(
    UNWIND_RAISE_EXCEPTION,
    _Unwind_RaiseException(exception: *mut c_void) -> c_int
);
// `std::backtrace` frame walking (libunwind/libgcc). `_Unwind_Backtrace`
// drives the walk; the accessors are called from its callback (and so are
// reentrant bypasses while that hook is active).
#[cfg(unix)]
impl_unwind_hook!(
    UNWIND_BACKTRACE,
    _Unwind_Backtrace(
        trace: extern "C" fn(*mut c_void, *mut c_void) -> c_int,
        trace_argument: *mut c_void,
    ) -> c_int
);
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
impl_unwind_hook!(UNWIND_GET_IP, _Unwind_GetIP(ctx: *mut c_void) -> usize);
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
impl_unwind_hook!(UNWIND_GET_CFA, _Unwind_GetCFA(ctx: *mut c_void) -> usize);
#[cfg(all(unix, target_os = "linux", target_arch = "s390x"))]
impl_unwind_hook!(
    UNWIND_GET_GR,
    _Unwind_GetGR(ctx: *mut c_void, index: c_int) -> usize
);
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
impl_unwind_hook!(
    UNWIND_FIND_ENCLOSING_FUNCTION,
    _Unwind_FindEnclosingFunction(pc: *mut c_void) -> *mut c_void
);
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
impl_unwind_hook!(
    UNWIND_VRS_GET,
    _Unwind_VRS_Get(
        ctx: *mut c_void,
        klass: c_int,
        word: c_uint,
        repr: c_int,
        data: *mut c_void,
    ) -> c_int
);
