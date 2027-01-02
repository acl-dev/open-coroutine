//! Original (unhooked) entry points for syscalls interposed by
//! `open-coroutine-hook` on unix. Each item resolves once per process: the
//! hook-registered pointer first, then `dlsym(RTLD_NEXT)`, then the plain
//! `libc::` symbol — correct whether or not a hook is installed.
//!
//! Signatures mirror the real `libc` declarations so the fallback coerces.

#![allow(non_upper_case_globals)]

use super::IoctlRequest;
#[cfg(any(target_os = "linux", target_os = "android"))]
use libc::c_long;
use libc::{
    c_char, c_int, c_uint, c_void, fd_set, iovec, mode_t, msghdr, nfds_t, off_t, pollfd,
    pthread_cond_t, pthread_mutex_t, pthread_rwlock_t, sigset_t, size_t, sockaddr, socklen_t,
    ssize_t, timespec, timeval,
};
use std::sync::LazyLock;

macro_rules! impl_real_syscall {
    // C-variadic entry points (e.g. `fcntl`): the `...` is matched literally.
    ($name:ident($($arg:ident : $arg_type:ty),+ , ...) -> $result:ty) => {
        #[doc = concat!("Original `libc::", stringify!($name), "` entry point.")]
        pub static $name: LazyLock<unsafe extern "C" fn($($arg_type),*, ...) -> $result> =
            LazyLock::new(|| {
                let ptr = $crate::common::constants::real_syscall_ptr(
                    $crate::common::constants::SyscallName::$name,
                )
                .or_else(|| unsafe {
                        let name: &str =
                            $crate::common::constants::SyscallName::$name.into();
                        let symbol = std::ffi::CString::new(name)
                            .expect("syscall name contains NUL");
                        let ptr = libc::dlsym(libc::RTLD_NEXT, symbol.as_ptr());
                        (!ptr.is_null()).then_some(ptr as usize)
                    });
                match ptr {
                    Some(ptr) => unsafe {
                        std::mem::transmute::<
                            usize,
                            unsafe extern "C" fn($($arg_type),*, ...) -> $result,
                        >(ptr)
                    },
                    None => libc::$name,
                }
            });
    };
    ($name:ident($($arg:ident : $arg_type:ty),* $(,)?) -> $result:ty) => {
        #[doc = concat!("Original `libc::", stringify!($name), "` entry point.")]
        pub static $name: LazyLock<unsafe extern "C" fn($($arg_type),*) -> $result> =
            LazyLock::new(|| {
                let ptr = $crate::common::constants::real_syscall_ptr(
                    $crate::common::constants::SyscallName::$name,
                )
                .or_else(|| unsafe {
                        let name: &str =
                            $crate::common::constants::SyscallName::$name.into();
                        let symbol = std::ffi::CString::new(name)
                            .expect("syscall name contains NUL");
                        let ptr = libc::dlsym(libc::RTLD_NEXT, symbol.as_ptr());
                        (!ptr.is_null()).then_some(ptr as usize)
                    });
                match ptr {
                    Some(ptr) => unsafe {
                        std::mem::transmute::<
                            usize,
                            unsafe extern "C" fn($($arg_type),*) -> $result,
                        >(ptr)
                    },
                    None => libc::$name,
                }
            });
    };
}

macro_rules! impl_real_unwind {
    ($name:ident($fallback:ident)($($arg:ident : $arg_type:ty),* $(,)?) -> $result:ty) => {
        #[doc = concat!("Original `", stringify!($name), "` entry point.")]
        pub static $name: LazyLock<unsafe extern "C-unwind" fn($($arg_type),*) -> $result> =
            LazyLock::new(|| {
                let ptr = $crate::common::constants::real_syscall_ptr(
                    $crate::common::constants::SyscallName::$name,
                )
                .or_else(|| unsafe {
                    let name: &str = $crate::common::constants::SyscallName::$name.into();
                    let symbol = std::ffi::CString::new(name).expect("syscall name contains NUL");
                    let ptr = libc::dlsym(libc::RTLD_NEXT, symbol.as_ptr());
                    (!ptr.is_null()).then_some(ptr as usize)
                });
                match ptr {
                    Some(ptr) => unsafe {
                        std::mem::transmute::<
                            usize,
                            unsafe extern "C-unwind" fn($($arg_type),*) -> $result,
                        >(ptr)
                    },
                    None => $fallback,
                }
            });
    };
}

impl_real_syscall!(sleep(secs: c_uint) -> c_uint);
impl_real_syscall!(usleep(microseconds: c_uint) -> c_int);
impl_real_syscall!(nanosleep(rqtp: *const timespec, rmtp: *mut timespec) -> c_int);
impl_real_syscall!(
    select(
        nfds: c_int,
        readfds: *mut fd_set,
        writefds: *mut fd_set,
        errorfds: *mut fd_set,
        timeout: *mut timeval,
    ) -> c_int
);
impl_real_syscall!(socket(domain: c_int, type_: c_int, protocol: c_int) -> c_int);
impl_real_syscall!(
    setsockopt(
        socket: c_int,
        level: c_int,
        name: c_int,
        value: *const c_void,
        option_len: socklen_t,
    ) -> c_int
);
impl_real_syscall!(
    getsockopt(
        fd: c_int,
        level: c_int,
        name: c_int,
        value: *mut c_void,
        option_len: *mut socklen_t,
    ) -> c_int
);
impl_real_syscall!(connect(fd: c_int, address: *const sockaddr, len: socklen_t) -> c_int);
impl_real_syscall!(listen(fd: c_int, backlog: c_int) -> c_int);
impl_real_syscall!(accept(fd: c_int, address: *mut sockaddr, address_len: *mut socklen_t) -> c_int);
#[cfg(target_os = "linux")]
impl_real_syscall!(
    accept4(fd: c_int, addr: *mut sockaddr, len: *mut socklen_t, flg: c_int) -> c_int
);
impl_real_syscall!(shutdown(fd: c_int, how: c_int) -> c_int);
impl_real_syscall!(recv(fd: c_int, buf: *mut c_void, len: size_t, flags: c_int) -> ssize_t);
impl_real_syscall!(
    recvfrom(
        fd: c_int,
        buf: *mut c_void,
        len: size_t,
        flags: c_int,
        addr: *mut sockaddr,
        addrlen: *mut socklen_t,
    ) -> ssize_t
);
impl_real_syscall!(read(fd: c_int, buf: *mut c_void, count: size_t) -> ssize_t);
impl_real_syscall!(pread(fd: c_int, buf: *mut c_void, count: size_t, offset: off_t) -> ssize_t);
#[cfg(any(target_os = "linux", target_os = "android"))]
impl_real_syscall!(
    pread64(fd: c_int, buf: *mut c_void, count: size_t, offset: libc::off64_t) -> ssize_t
);
impl_real_syscall!(readv(fd: c_int, iov: *const iovec, iovcnt: c_int) -> ssize_t);
impl_real_syscall!(preadv(fd: c_int, iov: *const iovec, iovcnt: c_int, offset: off_t) -> ssize_t);
impl_real_syscall!(recvmsg(fd: c_int, msg: *mut msghdr, flags: c_int) -> ssize_t);
impl_real_syscall!(send(fd: c_int, buf: *const c_void, len: size_t, flags: c_int) -> ssize_t);
impl_real_syscall!(
    sendto(
        fd: c_int,
        buf: *const c_void,
        len: size_t,
        flags: c_int,
        addr: *const sockaddr,
        addrlen: socklen_t,
    ) -> ssize_t
);
impl_real_syscall!(write(fd: c_int, buf: *const c_void, count: size_t) -> ssize_t);
impl_real_syscall!(pwrite(fd: c_int, buf: *const c_void, count: size_t, offset: off_t) -> ssize_t);
#[cfg(any(target_os = "linux", target_os = "android"))]
impl_real_syscall!(
    pwrite64(fd: c_int, buf: *const c_void, count: size_t, offset: libc::off64_t) -> ssize_t
);
impl_real_syscall!(writev(fd: c_int, iov: *const iovec, iovcnt: c_int) -> ssize_t);
impl_real_syscall!(pwritev(fd: c_int, iov: *const iovec, iovcnt: c_int, offset: off_t) -> ssize_t);
impl_real_syscall!(sendmsg(fd: c_int, msg: *const msghdr, flags: c_int) -> ssize_t);
impl_real_syscall!(
    pthread_cond_wait(cond: *mut pthread_cond_t, lock: *mut pthread_mutex_t) -> c_int
);
impl_real_syscall!(
    pthread_cond_timedwait(
        cond: *mut pthread_cond_t,
        lock: *mut pthread_mutex_t,
        abstime: *const timespec,
    ) -> c_int
);
#[cfg(target_vendor = "apple")]
impl_real_syscall!(
    pthread_cond_timedwait_relative_np(
        cond: *mut pthread_cond_t,
        lock: *mut pthread_mutex_t,
        reltime: *const timespec,
    ) -> c_int
);
impl_real_syscall!(dup(fd: c_int) -> c_int);
impl_real_syscall!(dup2(oldfd: c_int, newfd: c_int) -> c_int);
#[cfg(any(target_os = "linux", target_os = "android"))]
impl_real_syscall!(dup3(oldfd: c_int, newfd: c_int, flags: c_int) -> c_int);
impl_real_syscall!(socketpair(domain: c_int, ty: c_int, protocol: c_int, sv: *mut c_int) -> c_int);
impl_real_syscall!(pipe(fds: *mut c_int) -> c_int);
#[cfg(target_os = "linux")]
impl_real_syscall!(pipe2(fds: *mut c_int, flags: c_int) -> c_int);
#[cfg(target_os = "linux")]
impl_real_syscall!(eventfd(initval: c_uint, flags: c_int) -> c_int);
#[cfg(target_os = "linux")]
impl_real_syscall!(timerfd_create(clockid: libc::clockid_t, flags: c_int) -> c_int);
#[cfg(target_os = "linux")]
impl_real_syscall!(signalfd(fd: c_int, mask: *const sigset_t, flags: c_int) -> c_int);
#[cfg(target_os = "linux")]
impl_real_syscall!(inotify_init() -> c_int);
#[cfg(target_os = "linux")]
impl_real_syscall!(inotify_init1(flags: c_int) -> c_int);
#[cfg(target_os = "linux")]
impl_real_syscall!(epoll_create(size: c_int) -> c_int);
impl_real_syscall!(close(fd: c_int) -> c_int);
#[cfg(all(target_os = "linux", target_env = "gnu"))]
impl_real_syscall!(close_range(first: c_uint, last: c_uint, flags: c_int) -> c_int);
impl_real_syscall!(poll(fds: *mut pollfd, nfds: nfds_t, timeout: c_int) -> c_int);
#[cfg(target_os = "linux")]
impl_real_syscall!(
    epoll_ctl(epfd: c_int, op: c_int, fd: c_int, event: *mut libc::epoll_event) -> c_int
);
#[cfg(target_os = "linux")]
impl_real_syscall!(epoll_create1(flags: c_int) -> c_int);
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
impl_real_syscall!(kqueue() -> c_int);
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
impl_real_syscall!(
    kevent(
        kq: c_int,
        changelist: *const libc::kevent,
        nchanges: c_int,
        eventlist: *mut libc::kevent,
        nevents: c_int,
        timeout: *const timespec,
    ) -> c_int
);
#[cfg(target_os = "linux")]
impl_real_syscall!(
    epoll_wait(
        epfd: c_int,
        events: *mut libc::epoll_event,
        maxevents: c_int,
        timeout: c_int,
    ) -> c_int
);
#[cfg(target_os = "linux")]
impl_real_syscall!(
    epoll_pwait(
        epfd: c_int,
        events: *mut libc::epoll_event,
        maxevents: c_int,
        timeout: c_int,
        sigmask: *const sigset_t,
    ) -> c_int
);
#[cfg(any(target_os = "linux", target_os = "android"))]
impl_real_syscall!(
    ppoll(
        fds: *mut pollfd,
        nfds: nfds_t,
        timeout: *const timespec,
        sigmask: *const sigset_t,
    ) -> c_int
);
#[cfg(any(target_os = "linux", target_os = "android"))]
impl_real_syscall!(
    pselect(
        nfds: c_int,
        readfds: *mut fd_set,
        writefds: *mut fd_set,
        errorfds: *mut fd_set,
        timeout: *const timespec,
        sigmask: *const sigset_t,
    ) -> c_int
);
impl_real_syscall!(pthread_mutex_lock(lock: *mut pthread_mutex_t) -> c_int);
impl_real_syscall!(pthread_mutex_unlock(lock: *mut pthread_mutex_t) -> c_int);
impl_real_syscall!(pthread_mutex_trylock(lock: *mut pthread_mutex_t) -> c_int);
impl_real_syscall!(pthread_rwlock_rdlock(lock: *mut pthread_rwlock_t) -> c_int);
impl_real_syscall!(pthread_rwlock_wrlock(lock: *mut pthread_rwlock_t) -> c_int);
impl_real_syscall!(pthread_rwlock_tryrdlock(lock: *mut pthread_rwlock_t) -> c_int);
impl_real_syscall!(pthread_rwlock_trywrlock(lock: *mut pthread_rwlock_t) -> c_int);
impl_real_syscall!(pthread_rwlock_unlock(lock: *mut pthread_rwlock_t) -> c_int);
impl_real_syscall!(openat(dirfd: c_int, pathname: *const c_char, flags: c_int, ...) -> c_int);
impl_real_syscall!(mkdir(path: *const c_char, mode: mode_t) -> c_int);
impl_real_syscall!(rmdir(path: *const c_char) -> c_int);
impl_real_syscall!(lseek(fd: c_int, offset: off_t, whence: c_int) -> off_t);
impl_real_syscall!(link(src: *const c_char, dst: *const c_char) -> c_int);
impl_real_syscall!(unlink(src: *const c_char) -> c_int);
impl_real_syscall!(fsync(fd: c_int) -> c_int);
impl_real_syscall!(mkdirat(dirfd: c_int, pathname: *const c_char, mode: mode_t) -> c_int);
impl_real_syscall!(
    renameat(
        olddirfd: c_int,
        oldpath: *const c_char,
        newdirfd: c_int,
        newpath: *const c_char,
    ) -> c_int
);
#[cfg(target_os = "linux")]
impl_real_syscall!(
    renameat2(
        olddirfd: c_int,
        oldpath: *const c_char,
        newdirfd: c_int,
        newpath: *const c_char,
        flags: c_uint,
    ) -> c_int
);
impl_real_syscall!(fcntl(fd: c_int, cmd: c_int, ...) -> c_int);
impl_real_syscall!(ioctl(fd: c_int, request: IoctlRequest, ...) -> c_int);
impl_real_syscall!(stat(path: *const c_char, buf: *mut libc::stat) -> c_int);
impl_real_syscall!(lstat(path: *const c_char, buf: *mut libc::stat) -> c_int);
impl_real_syscall!(fstat(fildes: c_int, buf: *mut libc::stat) -> c_int);
impl_real_syscall!(
    fstatat(dirfd: c_int, pathname: *const c_char, buf: *mut libc::stat, flags: c_int) -> c_int
);
#[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "android"))]
impl_real_syscall!(stat64(path: *const c_char, buf: *mut libc::stat64) -> c_int);
#[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "android"))]
impl_real_syscall!(lstat64(path: *const c_char, buf: *mut libc::stat64) -> c_int);
#[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "android"))]
impl_real_syscall!(fstat64(fildes: c_int, buf: *mut libc::stat64) -> c_int);
#[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "android"))]
impl_real_syscall!(
    fstatat64(dirfd: c_int, pathname: *const c_char, buf: *mut libc::stat64, flags: c_int) -> c_int
);
#[cfg(any(target_env = "gnu", target_env = "musl", target_os = "android"))]
impl_real_syscall!(
    statx(
        dirfd: c_int,
        pathname: *const c_char,
        flags: c_int,
        mask: c_uint,
        statxbuf: *mut libc::statx,
    ) -> c_int
);
impl_real_syscall!(
    mmap(
        addr: *mut c_void,
        len: size_t,
        prot: c_int,
        flags: c_int,
        fd: c_int,
        offset: off_t,
    ) -> *mut c_void
);
impl_real_syscall!(munmap(addr: *mut c_void, len: size_t) -> c_int);
impl_real_syscall!(
    sigaction(signum: c_int, act: *const libc::sigaction, oldact: *mut libc::sigaction) -> c_int
);
impl_real_syscall!(sigemptyset(set: *mut sigset_t) -> c_int);
impl_real_syscall!(sigaddset(set: *mut sigset_t, signum: c_int) -> c_int);
impl_real_syscall!(
    pthread_sigmask(how: c_int, set: *const sigset_t, oldset: *mut sigset_t) -> c_int
);
impl_real_syscall!(sigprocmask(how: c_int, set: *const sigset_t, oldset: *mut sigset_t) -> c_int);
impl_real_syscall!(pthread_kill(thread: libc::pthread_t, sig: c_int) -> c_int);
#[cfg(any(target_os = "linux", target_os = "android"))]
impl_real_syscall!(gettid() -> libc::pid_t);
#[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "android"))]
impl_real_syscall!(tgkill(tgid: libc::pid_t, tid: libc::pid_t, sig: c_int) -> c_int);
impl_real_syscall!(getpid() -> libc::pid_t);
impl_real_syscall!(abort() -> !);
// Original `libc::syscall` entry point — C-variadic like `fcntl`. The
// interposed detour keeps libc's `fn(c_long, ...)` prototype and forwards
// the caller's `va_list`; the core router materializes the six
// kernel-ABI argument slots, so every caller of this real entry passes the
// same six trailing arguments — the kernel reads only as far as the
// syscall number declares.
#[cfg(any(target_os = "linux", target_os = "android"))]
impl_real_syscall!(syscall(number: c_long, ...) -> c_long);

/// `futex` fallback: libc exports no `futex` symbol, so there is nothing
/// for the hook registry or `dlsym` to find — the real entry is
/// `syscall(SYS_futex, ...)` itself.
#[cfg(any(target_os = "linux", target_os = "android"))]
#[allow(trivial_numeric_casts)]
unsafe extern "C-unwind" fn syscall_futex(
    uaddr: *mut u32,
    op: c_int,
    val: u32,
    timeout: *const timespec,
    uaddr2: *mut u32,
    val3: u32,
) -> c_int {
    // SAFETY: forwards the six kernel-ABI arguments to the real `syscall`
    // entry point with their natural C types (`c_long` is `i32` on 32-bit
    // targets, so neither `u32 -> c_long` `From` nor `c_long -> c_int` `as`
    // is uniform across word sizes); the kernel reads exactly what
    // `SYS_futex` declares.
    unsafe {
        c_int::try_from((*syscall)(
            libc::SYS_futex,
            uaddr,
            op,
            val,
            timeout,
            uaddr2,
            val3,
        ))
        .expect("syscall result overflow")
    }
}
#[cfg(any(target_os = "linux", target_os = "android"))]
impl_real_unwind!(futex(syscall_futex)(
    uaddr: *mut u32,
    op: c_int,
    val: u32,
    timeout: *const timespec,
    uaddr2: *mut u32,
    val3: u32
) -> c_int);
// Original libdispatch entry points on Apple, used by `std::sync::RwLock`'s
// `queue` backend via `Thread::park` (`dispatch_semaphore_wait`).
#[cfg(target_vendor = "apple")]
unsafe extern "C-unwind" {
    #[link_name = "dispatch_time"]
    fn syscall_dispatch_time(when: u64, delta: i64) -> u64;
    #[link_name = "dispatch_semaphore_create"]
    fn syscall_dispatch_semaphore_create(value: isize) -> *mut c_void;
    #[link_name = "dispatch_semaphore_wait"]
    fn syscall_dispatch_semaphore_wait(dsema: *mut c_void, timeout: u64) -> isize;
    #[link_name = "dispatch_semaphore_signal"]
    fn syscall_dispatch_semaphore_signal(dsema: *mut c_void) -> isize;
    #[link_name = "dispatch_release"]
    fn syscall_dispatch_release(object: *mut c_void);
}
#[cfg(target_vendor = "apple")]
impl_real_unwind!(dispatch_time(syscall_dispatch_time)(when: u64, delta: i64) -> u64);
#[cfg(target_vendor = "apple")]
impl_real_unwind!(dispatch_semaphore_create(syscall_dispatch_semaphore_create)(value: isize) -> *mut c_void);
#[cfg(target_vendor = "apple")]
impl_real_unwind!(dispatch_semaphore_wait(syscall_dispatch_semaphore_wait)(
    dsema: *mut c_void,
    timeout: u64
) -> isize);
#[cfg(target_vendor = "apple")]
impl_real_unwind!(dispatch_semaphore_signal(syscall_dispatch_semaphore_signal)(dsema: *mut c_void) -> isize);
#[cfg(target_vendor = "apple")]
impl_real_unwind!(dispatch_release(syscall_dispatch_release)(object: *mut c_void) -> ());

unsafe extern "C-unwind" {
    // Direct links to the real unwinder entry points, used only as the
    // last-resort fallbacks when neither the hook registry nor
    // `dlsym(RTLD_NEXT)` resolves them. `#[link_name]` avoids colliding with
    // the statics of the same name below.
    #[link_name = "_Unwind_RaiseException"]
    fn unwind_raise_exception(exception: *mut c_void) -> c_int;

    #[link_name = "_Unwind_Backtrace"]
    fn unwind_backtrace(
        trace: extern "C" fn(*mut c_void, *mut c_void) -> c_int,
        trace_argument: *mut c_void,
    ) -> c_int;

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
    #[link_name = "_Unwind_GetIP"]
    fn unwind_get_ip(ctx: *mut c_void) -> usize;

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
    #[link_name = "_Unwind_GetCFA"]
    fn unwind_get_cfa(ctx: *mut c_void) -> usize;

    #[cfg(all(unix, target_os = "linux", target_arch = "s390x"))]
    #[link_name = "_Unwind_GetGR"]
    fn unwind_get_gr(ctx: *mut c_void, index: c_int) -> usize;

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
    #[link_name = "_Unwind_FindEnclosingFunction"]
    fn unwind_find_enclosing_function(pc: *mut c_void) -> *mut c_void;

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
    #[link_name = "_Unwind_VRS_Get"]
    fn unwind_vrs_get(
        ctx: *mut c_void,
        klass: c_int,
        word: c_uint,
        repr: c_int,
        data: *mut c_void,
    ) -> c_int;
}
impl_real_unwind!(_Unwind_RaiseException(unwind_raise_exception)(exception: *mut c_void) -> c_int);
#[cfg(unix)]
impl_real_unwind!(
    _Unwind_Backtrace(unwind_backtrace)(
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
impl_real_unwind!(_Unwind_GetIP(unwind_get_ip)(ctx: *mut c_void) -> usize);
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
impl_real_unwind!(_Unwind_GetCFA(unwind_get_cfa)(ctx: *mut c_void) -> usize);
#[cfg(all(unix, target_os = "linux", target_arch = "s390x"))]
impl_real_unwind!(_Unwind_GetGR(unwind_get_gr)(ctx: *mut c_void, index: c_int) -> usize);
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
impl_real_unwind!(
    _Unwind_FindEnclosingFunction(unwind_find_enclosing_function)(
        pc: *mut c_void
    ) -> *mut c_void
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
impl_real_unwind!(
    _Unwind_VRS_Get(unwind_vrs_get)(
        ctx: *mut c_void,
        klass: c_int,
        word: c_uint,
        repr: c_int,
        data: *mut c_void,
    ) -> c_int
);
