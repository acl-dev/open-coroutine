//! `libc::syscall` interpose router for Linux/Android.
//!
//! `syscall()` is the only door to `SYS_futex` — there is no `libc::futex`
//! symbol — so std's `Mutex`/`Condvar` waits arrive here as
//! `syscall(SYS_futex, FUTEX_WAIT_BITSET | FUTEX_PRIVATE_FLAG, ...)`.
//!
//! The hook crate's `syscall` detour owns the exported symbol and the
//! real-entry-point registration; it keeps libc's variadic prototype and
//! forwards the caller's `va_list` to the entry point below unchanged —
//! `VaList` is a plain by-value parameter here, so no argument is ever
//! re-packed on the Rust side.
//!
//! This module is hand-written rather than `impl_unpreemptive_syscall!`:
//! the trait method takes a `VaList`, which cannot flow through the
//! macro-generated `impl_raw!` (a `VaList` passed into `...` is not
//! forwarded — verified experimentally). The entry point is a pure number
//! router: routed `SYS_*` arms delegate straight into their own
//! per-syscall chains (without holding an outer `ReentrantGuard` or facade
//! state transition), and only the unrouted fallback arm runs through
//! `FallbackSyscallFacade`.
//!
//! `pread`/`pwrite`, `send`/`recv`, `sleep`/`usleep` have no `SYS_*` numbers
//! at all (libc aliases or non-syscall wrappers) and are unreachable here by
//! construction.

#![allow(clippy::too_many_arguments)]

use libc::c_long;
use std::ffi::VaList;

/// The kernel `pselect6` sixth argument: a pointer to this pair — the
/// `sigset_t` pointer followed by its size in bytes.
#[cfg(target_pointer_width = "64")]
#[repr(C)]
struct SigsetArgpack {
    sigmask: *const libc::sigset_t,
    #[allow(dead_code)]
    size: usize,
}

/// Public entry point called by the hook detour. Routes on the syscall
/// number: numbers with a dispatch entry consume exactly the slots their
/// kernel ABI declares and forward into the regular `core::syscall`
/// chain; every other number forwards all six kernel-ABI slots to
/// `fallback_syscall`.
/// Every arm normalizes its dispatch return to `c_long` with `as` —
/// the return types are heterogeneous (`c_int`, `ssize_t`, `off_t`,
/// `pid_t`, pointers) and the casts are intentional.
#[allow(
    clippy::cast_lossless,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::unnecessary_cast
)]
#[must_use]
pub fn syscall(number: c_long, mut args: VaList<'_>) -> c_long {
    // SAFETY: every `next_arg` below reads exactly the argument slots
    // the kernel ABI declares for its `SYS_*` number — the same slots
    // `libc::syscall` would read — and the type is the one the routed
    // dispatch declares, so the cursor never runs past what the caller
    // supplied for that number.
    unsafe {
        match number {
            #[cfg(not(any(target_arch = "x86", target_arch = "m68k")))]
            libc::SYS_accept => {
                super::accept(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            #[cfg(target_os = "linux")]
            libc::SYS_accept4 => super::accept4(
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
            ) as c_long,
            libc::SYS_connect => {
                super::connect(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            libc::SYS_listen => super::listen(args.next_arg(), args.next_arg()) as c_long,
            libc::SYS_recvfrom => super::recvfrom(
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
            ) as c_long,
            libc::SYS_recvmsg => {
                super::recvmsg(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            // `rename(old, new)` is `renameat(AT_FDCWD, old, AT_FDCWD, new)`.
            #[cfg(not(any(
                target_arch = "aarch64",
                target_arch = "csky",
                target_arch = "riscv32",
                target_arch = "riscv64",
                target_arch = "loongarch64"
            )))]
            libc::SYS_rename => super::renameat(
                libc::AT_FDCWD,
                args.next_arg(),
                libc::AT_FDCWD,
                args.next_arg(),
            ) as c_long,
            #[cfg(not(any(
                target_arch = "aarch64",
                target_arch = "csky",
                target_arch = "riscv32",
                target_arch = "riscv64",
                target_arch = "loongarch64"
            )))]
            libc::SYS_renameat => super::renameat(
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
            ) as c_long,
            #[cfg(target_os = "linux")]
            libc::SYS_renameat2 => super::renameat2(
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
            ) as c_long,
            #[cfg(not(any(
                target_arch = "aarch64",
                target_arch = "arm",
                target_arch = "csky",
                target_arch = "mips",
                target_arch = "mips64",
                target_arch = "riscv32",
                target_arch = "riscv64",
                target_arch = "loongarch64"
            )))]
            libc::SYS_select => super::select(
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
            ) as c_long,
            libc::SYS_sendmsg => {
                super::sendmsg(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            libc::SYS_sendto => super::sendto(
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
            ) as c_long,
            libc::SYS_setsockopt => super::setsockopt(
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
            ) as c_long,
            libc::SYS_shutdown => super::shutdown(args.next_arg(), args.next_arg()) as c_long,
            libc::SYS_socket => {
                super::socket(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            libc::SYS_socketpair => super::socketpair(
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
            ) as c_long,
            #[cfg(all(
                target_os = "linux",
                not(any(
                    target_arch = "aarch64",
                    target_arch = "csky",
                    target_arch = "riscv32",
                    target_arch = "riscv64",
                    target_arch = "loongarch64"
                ))
            ))]
            libc::SYS_pipe => super::pipe(args.next_arg()) as c_long,
            #[cfg(target_os = "linux")]
            libc::SYS_pipe2 => super::pipe2(args.next_arg(), args.next_arg()) as c_long,
            #[cfg(target_os = "linux")]
            libc::SYS_eventfd2 => {
                super::eventfd(args.next_arg(), args.next_arg()) as c_long
            }
            #[cfg(target_os = "linux")]
            libc::SYS_timerfd_create => {
                super::timerfd_create(args.next_arg(), args.next_arg()) as c_long
            }
            #[cfg(target_os = "linux")]
            libc::SYS_signalfd4 => {
                let fd = args.next_arg();
                let mask = args.next_arg();
                // The kernel's `sizemask` slot is fixed to `_NSIG / 8` by the
                // libc wrapper; consume it without forwarding.
                let _sizemask: usize = args.next_arg();
                let flags = args.next_arg();
                super::signalfd(fd, mask, flags) as c_long
            }
            #[cfg(all(
                target_os = "linux",
                not(any(
                    target_arch = "aarch64",
                    target_arch = "csky",
                    target_arch = "riscv32",
                    target_arch = "riscv64",
                    target_arch = "loongarch64"
                ))
            ))]
            libc::SYS_inotify_init => super::inotify_init() as c_long,
            #[cfg(target_os = "linux")]
            libc::SYS_inotify_init1 => super::inotify_init1(args.next_arg()) as c_long,
            #[cfg(all(
                target_os = "linux",
                not(any(
                    target_arch = "aarch64",
                    target_arch = "csky",
                    target_arch = "riscv32",
                    target_arch = "riscv64",
                    target_arch = "loongarch64"
                ))
            ))]
            libc::SYS_epoll_create => super::epoll_create(args.next_arg()) as c_long,
            #[cfg(target_os = "linux")]
            libc::SYS_epoll_create1 => super::epoll_create1(args.next_arg()) as c_long,
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            libc::SYS_close_range => super::close_range(
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
            ) as c_long,
            libc::SYS_dup => super::dup(args.next_arg()) as c_long,
            // `dup2` has no syscall number on the unified-table arches —
            // libc implements it on top of `dup3` there.
            #[cfg(not(any(
                target_arch = "aarch64",
                target_arch = "csky",
                target_arch = "riscv32",
                target_arch = "riscv64",
                target_arch = "loongarch64"
            )))]
            libc::SYS_dup2 => super::dup2(args.next_arg(), args.next_arg()) as c_long,
            libc::SYS_dup3 => super::dup3(
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
            ) as c_long,
            // `SYS_fcntl` is a three-argument kernel entry
            // (`SYSCALL_DEFINE3(fcntl, fd, cmd, arg)`): only one variadic
            // `unsigned long` slot follows `cmd`, unlike generic `syscall()`
            // which always receives six slots in registers. Consume only
            // `fd`/`cmd` and forward the remaining `va_list` cursor to the
            // `fcntl` chain, which decodes the single optional slot by `cmd`;
            // reading six slots here would over-read argless commands
            // (`F_GETFD`/`F_GETFL`) and the kernel ignores anything past the
            // third register anyway.
            libc::SYS_fcntl => {
                super::fcntl(args.next_arg(), args.next_arg(), args) as c_long
            }
            // `SYS_ioctl` is also a three-argument kernel entry: `fd`, the
            // request word, and one pointer-sized variadic slot. Consume only
            // `fd`/`request` and let the `ioctl` chain decode the trailing
            // slot, mirroring `SYS_fcntl`.
            libc::SYS_ioctl => {
                super::ioctl(args.next_arg(), args.next_arg(), args) as c_long
            }
            libc::SYS_close => super::close(args.next_arg()) as c_long,
            libc::SYS_fsync => super::fsync(args.next_arg()) as c_long,
            #[cfg(not(any(
                target_arch = "aarch64",
                target_arch = "csky",
                target_arch = "riscv32",
                target_arch = "riscv64",
                target_arch = "loongarch64"
            )))]
            libc::SYS_link => super::link(args.next_arg(), args.next_arg()) as c_long,
            // `SYS_lseek` is absent only on Android's riscv64 port.
            #[cfg(not(all(target_os = "android", target_arch = "riscv64")))]
            libc::SYS_lseek => {
                super::lseek(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            #[cfg(not(any(
                target_arch = "aarch64",
                target_arch = "csky",
                target_arch = "riscv32",
                target_arch = "riscv64",
                target_arch = "loongarch64"
            )))]
            libc::SYS_mkdir => super::mkdir(args.next_arg(), args.next_arg()) as c_long,
            libc::SYS_mkdirat => {
                super::mkdirat(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            #[cfg(not(any(
                target_arch = "aarch64",
                target_arch = "csky",
                target_arch = "riscv32",
                target_arch = "riscv64",
                target_arch = "loongarch64"
            )))]
            libc::SYS_poll => {
                super::poll(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            // Kernel `ppoll` carries a trailing `sigsetsize` the libc
            // wrapper supplies itself — same convention as
            // `rt_sigprocmask` above, the slot is never read. Its
            // `timespec` is the kernel's 64-bit `timespec64`, which
            // only matches `libc::timespec` on 64-bit targets.
            #[cfg(target_pointer_width = "64")]
            libc::SYS_ppoll => super::ppoll(
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
            ) as c_long,
            // `pselect6`'s sixth slot is a `sigset_argpack` pointer —
            // `{ sigset_t *p; size_t size }` — while the dispatch
            // takes the `sigset_t` pointer the libc wrapper repacks
            // itself. The argpack is dereferenced here on the caller's
            // behalf; a malformed pointer faults instead of returning
            // EFAULT, an accepted divergence for routed numbers.
            #[cfg(target_pointer_width = "64")]
            libc::SYS_pselect6 => {
                let nfds = args.next_arg();
                let readfds = args.next_arg();
                let writefds = args.next_arg();
                let errorfds = args.next_arg();
                let timeout = args.next_arg();
                let argpack = args.next_arg::<*const SigsetArgpack>();
                // A null `sig` means "keep the signal mask" — same as
                // a null `sigmask` for the dispatch.
                let sigmask = if argpack.is_null() {
                    std::ptr::null()
                } else {
                    (*argpack).sigmask
                };
                super::pselect(nfds, readfds, writefds, errorfds, timeout, sigmask) as c_long
            }
            libc::SYS_pread64 => super::pread64(
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
            ) as c_long,
            libc::SYS_preadv => super::preadv(
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
            ) as c_long,
            libc::SYS_pwrite64 => super::pwrite64(
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
            ) as c_long,
            libc::SYS_pwritev => super::pwritev(
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
            ) as c_long,
            libc::SYS_read => {
                super::read(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            libc::SYS_readv => {
                super::readv(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            #[cfg(not(any(
                target_arch = "aarch64",
                target_arch = "csky",
                target_arch = "riscv32",
                target_arch = "riscv64",
                target_arch = "loongarch64"
            )))]
            libc::SYS_rmdir => super::rmdir(args.next_arg()) as c_long,
            #[cfg(not(any(
                target_arch = "aarch64",
                target_arch = "csky",
                target_arch = "riscv32",
                target_arch = "riscv64",
                target_arch = "loongarch64"
            )))]
            libc::SYS_unlink => super::unlink(args.next_arg()) as c_long,
            libc::SYS_write => {
                super::write(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            libc::SYS_writev => {
                super::writev(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            // The legacy `stat`/`lstat`/`fstat`/`newfstatat` numbers
            // still use the current `struct stat` layout only on x86_64;
            // elsewhere they are either absent or carry a different
            // layout, so they stay raw.
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            libc::SYS_stat => super::stat(args.next_arg(), args.next_arg()) as c_long,
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            libc::SYS_lstat => super::lstat(args.next_arg(), args.next_arg()) as c_long,
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            libc::SYS_fstat => super::fstat(args.next_arg(), args.next_arg()) as c_long,
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            libc::SYS_newfstatat => super::fstatat(
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
            ) as c_long,
            #[cfg(any(target_env = "gnu", target_env = "musl", target_os = "android"))]
            libc::SYS_statx => super::statx(
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
            ) as c_long,
            // `sys_old_mmap` on 32-bit and m68k takes the offset in
            // pages, not bytes — only x86_64's `mmap` ABI matches the
            // `mmap` dispatch.
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            libc::SYS_mmap => super::mmap(
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
            ) as usize as c_long,
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            libc::SYS_munmap => super::munmap(args.next_arg(), args.next_arg()) as c_long,
            // `rt_sigaction`/`rt_sigprocmask` carry a trailing
            // `sigsetsize` (always `_NSIG / 8`) that the libc wrappers
            // supply themselves — the routed dispatch does not take it,
            // so its slot is never read here.
            libc::SYS_rt_sigaction => {
                super::sigaction(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            libc::SYS_rt_sigprocmask => {
                super::sigprocmask(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            libc::SYS_getpid => super::getpid() as c_long,
            libc::SYS_gettid => super::gettid() as c_long,
            #[cfg(any(all(target_os = "linux", target_env = "gnu"), target_os = "android"))]
            libc::SYS_tgkill => {
                super::tgkill(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            #[cfg(not(any(target_arch = "m68k", target_arch = "riscv32")))]
            libc::SYS_nanosleep => super::nanosleep(args.next_arg(), args.next_arg()) as c_long,
            // `futex` has no libc wrapper — `SYS_futex` is its only
            // door. All six kernel-ABI slots are declared, so every
            // `next_arg` is consumed.
            libc::SYS_futex => super::futex(
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
                args.next_arg(),
            ) as c_long,
            // Unknown number: forward all six slots untouched — the
            // kernel reads only as many as the number declares.
            _ => {
                // The kernel ABI carries at most six arguments after the
                // number. `next_arg` is only defined while arguments
                // remain, but on every supported ABI the slots
                // physically exist (register save area, then the
                // caller's stack arg area), so unfilled ones yield
                // unspecified values that are forwarded verbatim — the
                // kernel reads only as many as `number` declares.
                let arg1 = args.next_arg::<c_long>();
                let arg2 = args.next_arg::<c_long>();
                let arg3 = args.next_arg::<c_long>();
                let arg4 = args.next_arg::<c_long>();
                let arg5 = args.next_arg::<c_long>();
                let arg6 = args.next_arg::<c_long>();
                fallback_syscall(number, arg1, arg2, arg3, arg4, arg5, arg6)
            }
        }
    }
}

/// Facade for the unrouted fallback arm only: bypass/reentrant traffic goes
/// straight to `constants::unix::syscall`; otherwise the coroutine state is
/// marked `Executing`, the real `libc::syscall` runs under a
/// `ReentrantGuard`, and `Running` is restored with errno preserved across
/// the bookkeeping. `libc::syscall` already reports errors as `-1` + `errno`,
/// so `r` is returned verbatim.
fn fallback_syscall(
    number: c_long,
    arg1: c_long,
    arg2: c_long,
    arg3: c_long,
    arg4: c_long,
    arg5: c_long,
    arg6: c_long,
) -> c_long {
    if crate::syscall::is_bypass() || crate::syscall::is_reentrant() {
        return unsafe {
            (*crate::common::constants::unix::syscall)(number, arg1, arg2, arg3, arg4, arg5, arg6)
        };
    }
    let _guard = crate::syscall::ReentrantGuard::new();
    let syscall_name = crate::common::constants::SyscallName::syscall;
    crate::info!("enter syscall {}", syscall_name);
    if let Some(co) = crate::scheduler::SchedulableCoroutine::current() {
        let new_state = crate::common::constants::SyscallState::Executing;
        if co.syscall((), syscall_name, new_state).is_err() {
            crate::error!(
                "{} change to syscall {} {} failed !",
                co.name(),
                syscall_name,
                new_state
            );
        }
    }
    let r = unsafe {
        (*crate::common::constants::unix::syscall)(number, arg1, arg2, arg3, arg4, arg5, arg6)
    };
    // Coroutine bookkeeping and logging run below the syscall layers and can
    // clobber the thread's errno, so preserve it across them.
    let saved_errno = std::io::Error::last_os_error();
    if let Some(co) = crate::scheduler::SchedulableCoroutine::current()
        && co.running().is_err()
    {
        crate::error!("{} change to running state failed !", co.name());
    }
    crate::info!("exit syscall {} {:?} {}", syscall_name, r, saved_errno);
    if let Some(e) = saved_errno.raw_os_error() {
        crate::syscall::set_errno(e);
    }
    r
}
