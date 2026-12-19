//! `libc::syscall` interpose router for Linux/Android.
//!
//! `syscall()` is the only door to `SYS_futex` — there is no `libc::futex`
//! symbol — so std's `Mutex`/`Condvar` waits arrive here as
//! `syscall(SYS_futex, FUTEX_WAIT_BITSET | FUTEX_PRIVATE_FLAG, ...)`.
//!
//! The hook crate's `syscall` detour (`impl_hook!` variadic arm) owns the
//! exported symbol and the real-entry-point registration; it forwards the
//! caller's `va_list` to this router as a named `VaList` parameter — the
//! only supported way to pass C variadic arguments through (`...` cannot be
//! forwarded to another variadic function).
//!
//! Routing rule: a syscall number that has a hooked dispatch entry forwards
//! into the regular `core::syscall` chain, so each facade's `is_bypass` gate
//! decides dispatch vs. raw exactly as if the libc wrapper had been called —
//! `syscall(SYS_read, ...)` behaves like `read(...)`. Every other number goes
//! straight to the real `syscall` entry point in `constants::unix::syscall`.
//!
//! Each arm consumes exactly the arguments the kernel ABI declares for its
//! syscall number via `VaList::next_arg`; the inferred type matches the
//! dispatch entry's signature, so no manual casts are needed. The fallback
//! arm cannot know the arity of an unknown number, so it consumes the six
//! kernel ABI slots unconditionally — slots the caller did not fill hold
//! unspecified values the kernel discards, matching `libc::syscall` itself.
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
use std::ffi::VaList;

/// # Safety
/// `args` must be the `va_list` of a real `syscall(num, ...)` call; each arm
/// reads only the slots the kernel ABI declares for `num`.
#[allow(
    clippy::cast_lossless,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::unnecessary_cast
)]
#[must_use]
pub extern "C" fn syscall(num: c_long, mut args: VaList<'_>) -> c_long {
    // SAFETY: `args.next_arg()` and the raw entry-point call below are unsafe
    // operations; the `# Safety` contract above covers the argument reads.
    unsafe {
        match num {
            #[cfg(not(any(target_arch = "x86", target_arch = "m68k")))]
            libc::SYS_accept => {
                super::accept(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            #[cfg(target_os = "linux")]
            libc::SYS_accept4 => {
                super::accept4(args.next_arg(), args.next_arg(), args.next_arg(), args.next_arg())
                    as c_long
            }
            libc::SYS_close => super::close(args.next_arg()) as c_long,
            libc::SYS_connect => {
                super::connect(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            libc::SYS_fsync => super::fsync(args.next_arg()) as c_long,
            // `SYS_futex` has no dispatch entry yet — it falls through to the
            // raw `syscall` passthrough below like any other unhandled number.
            #[cfg(not(any(
                target_arch = "aarch64",
                target_arch = "csky",
                target_arch = "riscv32",
                target_arch = "riscv64",
                target_arch = "loongarch64"
            )))]
            libc::SYS_link => super::link(args.next_arg(), args.next_arg()) as c_long,
            libc::SYS_listen => super::listen(args.next_arg(), args.next_arg()) as c_long,
            // `SYS_lseek` is absent only on Android's riscv64 port.
            #[cfg(not(all(target_os = "android", target_arch = "riscv64")))]
            libc::SYS_lseek => super::lseek(args.next_arg(), args.next_arg(), args.next_arg())
                as c_long,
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
            #[cfg(not(any(target_arch = "m68k", target_arch = "riscv32")))]
            libc::SYS_nanosleep => {
                super::nanosleep(args.next_arg(), args.next_arg()) as c_long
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
            libc::SYS_pread64 => {
                super::pread64(args.next_arg(), args.next_arg(), args.next_arg(), args.next_arg())
                    as c_long
            }
            libc::SYS_preadv => {
                super::preadv(args.next_arg(), args.next_arg(), args.next_arg(), args.next_arg())
                    as c_long
            }
            libc::SYS_pwrite64 => {
                super::pwrite64(args.next_arg(), args.next_arg(), args.next_arg(), args.next_arg())
                    as c_long
            }
            libc::SYS_pwritev => {
                super::pwritev(args.next_arg(), args.next_arg(), args.next_arg(), args.next_arg())
                    as c_long
            }
            #[cfg(not(any(
                target_arch = "csky",
                target_arch = "riscv32",
                target_arch = "riscv64",
                target_arch = "loongarch64"
            )))]
            libc::SYS_renameat => {
                super::renameat(
                    args.next_arg(),
                    args.next_arg(),
                    args.next_arg(),
                    args.next_arg(),
                ) as c_long
            }
            #[cfg(target_os = "linux")]
            libc::SYS_renameat2 => {
                super::renameat2(
                    args.next_arg(),
                    args.next_arg(),
                    args.next_arg(),
                    args.next_arg(),
                    args.next_arg(),
                ) as c_long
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
                    args.next_arg(),
                    args.next_arg(),
                    args.next_arg(),
                    args.next_arg(),
                    args.next_arg(),
                ) as c_long
            }
            libc::SYS_sendmsg => {
                super::sendmsg(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            libc::SYS_sendto => {
                super::sendto(
                    args.next_arg(),
                    args.next_arg(),
                    args.next_arg(),
                    args.next_arg(),
                    args.next_arg(),
                    args.next_arg(),
                ) as c_long
            }
            libc::SYS_setsockopt => {
                super::setsockopt(
                    args.next_arg(),
                    args.next_arg(),
                    args.next_arg(),
                    args.next_arg(),
                    args.next_arg(),
                ) as c_long
            }
            libc::SYS_shutdown => super::shutdown(args.next_arg(), args.next_arg()) as c_long,
            libc::SYS_socket => {
                super::socket(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            libc::SYS_read => {
                super::read(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            libc::SYS_readv => {
                super::readv(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
            libc::SYS_recvfrom => {
                super::recvfrom(
                    args.next_arg(),
                    args.next_arg(),
                    args.next_arg(),
                    args.next_arg(),
                    args.next_arg(),
                    args.next_arg(),
                ) as c_long
            }
            libc::SYS_recvmsg => {
                super::recvmsg(args.next_arg(), args.next_arg(), args.next_arg()) as c_long
            }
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
            // Unknown number: the arity is unknowable, so consume the six
            // kernel ABI slots unconditionally — unfilled slots hold
            // unspecified values the kernel discards, as with `libc::syscall`.
            _ => {
                (*crate::common::constants::unix::syscall)(num, args)
            }
        }
    }
}
