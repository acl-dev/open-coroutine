//! `libc::syscall` interpose router for Linux/Android.
//!
//! `syscall()` is the only door to `SYS_futex` — there is no `libc::futex`
//! symbol — so std's `Mutex`/`Condvar` waits arrive here as
//! `syscall(SYS_futex, FUTEX_WAIT_BITSET | FUTEX_PRIVATE_FLAG, ...)`.
//!
//! Routing rule: a syscall number that has a hooked dispatch entry
//! forwards into the regular `core::syscall` chain, so each facade's
//! `is_bypass` gate decides dispatch vs. raw exactly as if the libc
//! wrapper had been called — `syscall(SYS_read, ...)` behaves like
//! `read(...)`. Every other number goes straight to the real `syscall`
//! entry point in `constants::unix::syscall`.
//!
//! Arms are `#[cfg]`-gated to arches where `libc` actually defines the
//! `SYS_*` constant: the generic-syscall-table arches (aarch64, riscv*,
//! loongarch64, csky) have no legacy `poll`/`select`/`mkdir`-family numbers,
//! 32-bit x86/m68k have no `SYS_accept`, and `select` is absent on more
//! arches still. A missing arm is never incorrect — the number simply
//! passes through raw, matching real `syscall()` semantics. All types are
//! referenced as `libc::` paths (no `use` imports) so `#[cfg]`-gated arms
//! cannot leave unused imports on arches where they compile out.
//!
//! `pread`/`pwrite`, `send`/`recv`, `sleep`/`usleep` have no `SYS_*`
//! numbers at all (libc aliases or non-syscall wrappers) and are
//! unreachable here by construction.

use libc::c_long;

/// Routes an interposed `syscall()` call. Fixed arity — number plus the
/// six kernel ABI argument slots; slots a given syscall does not read are
/// ignored by the kernel exactly as they are by real `libc::syscall`.
// `as c_long` truncates `ssize_t`/`off_t` on 32-bit targets where they are
// wider than `c_long` — identical to what the real `syscall()` returns.
// The `argN as T` casts are the ABI translation itself: `syscall()` args
// arrive as raw `c_long` slots and each dispatch entry reinterprets them.
#[allow(
    clippy::cast_lossless,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::unnecessary_cast
)]
#[must_use]
pub extern "C" fn syscall(
    number: c_long,
    arg1: c_long,
    arg2: c_long,
    arg3: c_long,
    arg4: c_long,
    arg5: c_long,
    arg6: c_long,
) -> c_long {
    match number {
        #[cfg(not(any(target_arch = "x86", target_arch = "m68k")))]
        libc::SYS_accept => {
            super::accept(arg1 as libc::c_int, arg2 as *mut libc::sockaddr, arg3 as *mut libc::socklen_t)
                as c_long
        }
        #[cfg(target_os = "linux")]
        libc::SYS_accept4 => {
            super::accept4(
                arg1 as libc::c_int,
                arg2 as *mut libc::sockaddr,
                arg3 as *mut libc::socklen_t,
                arg4 as libc::c_int,
            ) as c_long
        }
        libc::SYS_close => super::close(arg1 as libc::c_int) as c_long,
        libc::SYS_connect => {
            super::connect(arg1 as libc::c_int, arg2 as *const libc::sockaddr, arg3 as libc::socklen_t)
                as c_long
        }
        libc::SYS_fsync => super::fsync(arg1 as libc::c_int) as c_long,
        libc::SYS_futex => super::futex(arg1, arg2, arg3, arg4, arg5, arg6),
        #[cfg(not(any(
            target_arch = "aarch64",
            target_arch = "csky",
            target_arch = "riscv32",
            target_arch = "riscv64",
            target_arch = "loongarch64"
        )))]
        libc::SYS_link => {
            super::link(arg1 as *const libc::c_char, arg2 as *const libc::c_char) as c_long
        }
        libc::SYS_listen => super::listen(arg1 as libc::c_int, arg2 as libc::c_int) as c_long,
        // `SYS_lseek` is absent only on Android's riscv64 port.
        #[cfg(not(all(target_os = "android", target_arch = "riscv64")))]
        libc::SYS_lseek => {
            super::lseek(arg1 as libc::c_int, arg2 as libc::off_t, arg3 as libc::c_int) as c_long
        }
        #[cfg(not(any(
            target_arch = "aarch64",
            target_arch = "csky",
            target_arch = "riscv32",
            target_arch = "riscv64",
            target_arch = "loongarch64"
        )))]
        libc::SYS_mkdir => {
            super::mkdir(arg1 as *const libc::c_char, arg2 as libc::mode_t) as c_long
        }
        libc::SYS_mkdirat => {
            super::mkdirat(arg1 as libc::c_int, arg2 as *const libc::c_char, arg3 as libc::mode_t)
                as c_long
        }
        #[cfg(not(any(target_arch = "m68k", target_arch = "riscv32")))]
        libc::SYS_nanosleep => {
            super::nanosleep(arg1 as *const libc::timespec, arg2 as *mut libc::timespec) as c_long
        }
        #[cfg(not(any(
            target_arch = "aarch64",
            target_arch = "csky",
            target_arch = "riscv32",
            target_arch = "riscv64",
            target_arch = "loongarch64"
        )))]
        libc::SYS_poll => {
            super::poll(arg1 as *mut libc::pollfd, arg2 as libc::nfds_t, arg3 as libc::c_int)
                as c_long
        }
        libc::SYS_pread64 => {
            super::pread64(
                arg1 as libc::c_int,
                arg2 as *mut libc::c_void,
                arg3 as libc::size_t,
                arg4 as libc::off64_t,
            ) as c_long
        }
        libc::SYS_preadv => {
            super::preadv(
                arg1 as libc::c_int,
                arg2 as *const libc::iovec,
                arg3 as libc::c_int,
                arg4 as libc::off_t,
            ) as c_long
        }
        libc::SYS_pwrite64 => {
            super::pwrite64(
                arg1 as libc::c_int,
                arg2 as *const libc::c_void,
                arg3 as libc::size_t,
                arg4 as libc::off64_t,
            ) as c_long
        }
        libc::SYS_pwritev => {
            super::pwritev(
                arg1 as libc::c_int,
                arg2 as *const libc::iovec,
                arg3 as libc::c_int,
                arg4 as libc::off_t,
            ) as c_long
        }
        #[cfg(not(any(
            target_arch = "csky",
            target_arch = "riscv32",
            target_arch = "riscv64",
            target_arch = "loongarch64"
        )))]
        libc::SYS_renameat => {
            super::renameat(
                arg1 as libc::c_int,
                arg2 as *const libc::c_char,
                arg3 as libc::c_int,
                arg4 as *const libc::c_char,
            ) as c_long
        }
        #[cfg(target_os = "linux")]
        libc::SYS_renameat2 => {
            super::renameat2(
                arg1 as libc::c_int,
                arg2 as *const libc::c_char,
                arg3 as libc::c_int,
                arg4 as *const libc::c_char,
                arg5 as libc::c_uint,
            ) as c_long
        }
        #[cfg(not(any(
            target_arch = "aarch64",
            target_arch = "csky",
            target_arch = "riscv32",
            target_arch = "riscv64",
            target_arch = "loongarch64"
        )))]
        libc::SYS_rmdir => super::rmdir(arg1 as *const libc::c_char) as c_long,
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
        libc::SYS_select => {
            super::select(
                arg1 as libc::c_int,
                arg2 as *mut libc::fd_set,
                arg3 as *mut libc::fd_set,
                arg4 as *mut libc::fd_set,
                arg5 as *mut libc::timeval,
            ) as c_long
        }
        libc::SYS_sendmsg => {
            super::sendmsg(arg1 as libc::c_int, arg2 as *const libc::msghdr, arg3 as libc::c_int)
                as c_long
        }
        libc::SYS_sendto => {
            super::sendto(
                arg1 as libc::c_int,
                arg2 as *const libc::c_void,
                arg3 as libc::size_t,
                arg4 as libc::c_int,
                arg5 as *const libc::sockaddr,
                arg6 as libc::socklen_t,
            ) as c_long
        }
        libc::SYS_setsockopt => {
            super::setsockopt(
                arg1 as libc::c_int,
                arg2 as libc::c_int,
                arg3 as libc::c_int,
                arg4 as *const libc::c_void,
                arg5 as libc::socklen_t,
            ) as c_long
        }
        libc::SYS_shutdown => super::shutdown(arg1 as libc::c_int, arg2 as libc::c_int) as c_long,
        libc::SYS_socket => {
            super::socket(arg1 as libc::c_int, arg2 as libc::c_int, arg3 as libc::c_int) as c_long
        }
        libc::SYS_read => {
            super::read(arg1 as libc::c_int, arg2 as *mut libc::c_void, arg3 as libc::size_t)
                as c_long
        }
        libc::SYS_readv => {
            super::readv(arg1 as libc::c_int, arg2 as *const libc::iovec, arg3 as libc::c_int)
                as c_long
        }
        libc::SYS_recvfrom => {
            super::recvfrom(
                arg1 as libc::c_int,
                arg2 as *mut libc::c_void,
                arg3 as libc::size_t,
                arg4 as libc::c_int,
                arg5 as *mut libc::sockaddr,
                arg6 as *mut libc::socklen_t,
            ) as c_long
        }
        libc::SYS_recvmsg => {
            super::recvmsg(arg1 as libc::c_int, arg2 as *mut libc::msghdr, arg3 as libc::c_int)
                as c_long
        }
        #[cfg(not(any(
            target_arch = "aarch64",
            target_arch = "csky",
            target_arch = "riscv32",
            target_arch = "riscv64",
            target_arch = "loongarch64"
        )))]
        libc::SYS_unlink => super::unlink(arg1 as *const libc::c_char) as c_long,
        libc::SYS_write => {
            super::write(arg1 as libc::c_int, arg2 as *const libc::c_void, arg3 as libc::size_t)
                as c_long
        }
        libc::SYS_writev => {
            super::writev(arg1 as libc::c_int, arg2 as *const libc::iovec, arg3 as libc::c_int)
                as c_long
        }
        // SAFETY: same resolved real `syscall` entry point as above.
        _ => unsafe {
            (*crate::common::constants::unix::syscall)(number, arg1, arg2, arg3, arg4, arg5, arg6)
        },
    }
}
