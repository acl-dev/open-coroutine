//! Original (unhooked) entry points for syscalls interposed by
//! `open-coroutine-hook` on unix. Each item resolves once per process: the
//! hook-registered pointer first, then `dlsym(RTLD_NEXT)`, then the plain
//! `libc::` symbol — correct whether or not a hook is installed.
//!
//! Signatures mirror the real `libc` declarations so the fallback coerces.

#![allow(non_upper_case_globals)]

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

use libc::{
    c_char, c_int, c_long, c_uint, c_void, fd_set, iovec, mode_t, msghdr, nfds_t, off_t, pollfd,
    pthread_cond_t, pthread_mutex_t, size_t, sockaddr, socklen_t, ssize_t, timespec, timeval,
};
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
    pthread_cond_timedwait(
        cond: *mut pthread_cond_t,
        lock: *mut pthread_mutex_t,
        abstime: *const timespec,
    ) -> c_int
);
impl_real_syscall!(close(fd: c_int) -> c_int);
impl_real_syscall!(poll(fds: *mut pollfd, nfds: nfds_t, timeout: c_int) -> c_int);
impl_real_syscall!(pthread_mutex_lock(lock: *mut pthread_mutex_t) -> c_int);
impl_real_syscall!(pthread_mutex_unlock(lock: *mut pthread_mutex_t) -> c_int);
impl_real_syscall!(pthread_mutex_trylock(lock: *mut pthread_mutex_t) -> c_int);
/// Original `libc::openat` entry point.
///
/// `openat` is variadic in C, so it cannot use `impl_real_syscall!` and the
/// pointer must stay variadic: Apple's arm64 ABI passes variadic arguments on
/// the stack, so calling the real symbol through a fixed-arity pointer reads
/// a garbage `mode`.
pub static openat: LazyLock<unsafe extern "C" fn(c_int, *const c_char, c_int, ...) -> c_int> =
    LazyLock::new(|| {
        let ptr = crate::common::constants::real_syscall_ptr(
            crate::common::constants::SyscallName::openat,
        )
        .or_else(|| unsafe {
            let name: &str = crate::common::constants::SyscallName::openat.into();
            let symbol = std::ffi::CString::new(name).expect("syscall name contains NUL");
            let ptr = libc::dlsym(libc::RTLD_NEXT, symbol.as_ptr());
            (!ptr.is_null()).then_some(ptr as usize)
        });
        match ptr {
            Some(ptr) => unsafe {
                std::mem::transmute::<
                    usize,
                    unsafe extern "C" fn(c_int, *const c_char, c_int, ...) -> c_int,
                >(ptr)
            },
            None => libc::openat,
        }
    });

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

// Original `libc::syscall` entry point — C-variadic like `fcntl`. The
// interposed detour uses a fixed-arity signature (number + six args, the
// kernel ABI maximum); this real entry keeps libc's own `fn(c_long, ...)`
// shape and every caller passes the same six trailing arguments, which the
// kernel reads only as far as the syscall number declares.
#[cfg(any(target_os = "linux", target_os = "android"))]
impl_real_syscall!(syscall(number: c_long, ...) -> c_long);

// Original `futex` entry point on platforms whose libc exports the symbol
// (OpenBSD). Standard resolution — registry, `dlsym(RTLD_NEXT)`, then
// `libc::futex` — via `impl_real_syscall!` like every other entry.
#[cfg(target_os = "openbsd")]
impl_real_syscall!(
    futex(
        uaddr: *mut u32,
        op: c_int,
        val: c_int,
        timeout: *const timespec,
        uaddr2: *mut u32,
    ) -> c_int
);

/// Original `futex` entry point for Linux/Android, which export no `futex`
/// symbol — futex is reachable only through `syscall(SYS_futex, ...)`.
/// Hand-written rather than `impl_real_syscall!` because `libc::futex` does
/// not exist on these targets; the fallback forwards through the resolved
/// `syscall` pointer. The six `c_long` slots mirror the kernel ABI.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub static futex: LazyLock<
    unsafe extern "C" fn(c_long, c_long, c_long, c_long, c_long, c_long) -> c_long,
> = LazyLock::new(|| {
    let ptr =
        crate::common::constants::real_syscall_ptr(crate::common::constants::SyscallName::futex)
            .or_else(|| unsafe {
                let name: &str = crate::common::constants::SyscallName::futex.into();
                let symbol = std::ffi::CString::new(name).expect("syscall name contains NUL");
                let ptr = libc::dlsym(libc::RTLD_NEXT, symbol.as_ptr());
                (!ptr.is_null()).then_some(ptr as usize)
            });
    if let Some(ptr) = ptr {
        unsafe {
            std::mem::transmute::<
                usize,
                unsafe extern "C" fn(c_long, c_long, c_long, c_long, c_long, c_long) -> c_long,
            >(ptr)
        }
    } else {
        // SAFETY: forwards to the resolved real `syscall` entry point.
        unsafe extern "C" fn via_syscall(
            uaddr: c_long,
            futex_op: c_long,
            val: c_long,
            timeout: c_long,
            uaddr2: c_long,
            val3: c_long,
        ) -> c_long {
            unsafe { (*syscall)(libc::SYS_futex, uaddr, futex_op, val, timeout, uaddr2, val3) }
        }
        via_syscall
    }
});
