//! `fcntl` dispatch chain.
//!
//! `fcntl` is C-variadic; the hook detour forwards the caller's `va_list` as a
//! named `VaList` parameter through the regular `Facade -> Nio -> Raw` chain.
//! Forwarding that `VaList` into the real C `...` slot would pass the cursor
//! itself as the third argument, so the hand-written `RawFcntlSyscall` decodes
//! the single kernel-ABI slot after `cmd` with the type libc declares for that
//! command before calling the original entry point. Argless commands read an
//! unfilled slot whose unspecified value is ignored by the kernel (same policy
//! as the `syscall` router's fallback arm).
//!
//! The NIO layer refreshes the `common::fd` caches like `dup*`/`close` do:
//! `F_DUPFD`/`F_DUPFD_CLOEXEC` copy the source fd's metadata to the new fd
//! (`duplicate_fd`), `F_GETFL` records the observed `O_NONBLOCK` state and
//! `F_SETFL` records the newly applied state (`set_is_non_blocking`). The
//! `F_SETFL` flag word is peeked through a `va_copy` cursor (`VaList::clone`)
//! so the original `VaList` reaches `Raw` untouched.

use std::ffi::{VaList, c_int};

impl_unpreemptive_syscall!(
    FcntlSyscall,
    FcntlSyscallFacade -> NioFcntlSyscall -> RawFcntlSyscall
    impl_facade!(FcntlSyscallFacade),
    NioFcntlSyscall,
    RawFcntlSyscall,
    fcntl(fd: c_int, cmd: c_int, args: VaList<'_>) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioFcntlSyscall<I: FcntlSyscall> {
    inner: I,
}

impl<I: FcntlSyscall> FcntlSyscall for NioFcntlSyscall<I> {
    fn fcntl(&self, fd: c_int, cmd: c_int, args: VaList<'_>) -> c_int {
        let setfl_flags = if cmd == libc::F_SETFL {
            let mut peek = args.clone();
            // SAFETY: `F_SETFL` passes its flag word as the single variadic
            // slot after `cmd`.
            Some(unsafe { peek.next_arg::<c_int>() })
        } else {
            None
        };
        let r = self.inner.fcntl(fd, cmd, args);
        if r >= 0 {
            match cmd {
                libc::F_DUPFD | libc::F_DUPFD_CLOEXEC => {
                    crate::common::fd::duplicate_fd(fd, r);
                }
                libc::F_GETFL => {
                    crate::common::fd::set_is_non_blocking(fd, libc::O_NONBLOCK & r != 0);
                }
                libc::F_SETFL => {
                    if let Some(flags) = setfl_flags {
                        crate::common::fd::set_is_non_blocking(
                            fd,
                            flags & libc::O_NONBLOCK != 0,
                        );
                    }
                }
                _ => {}
            }
        }
        r
    }
}

#[repr(C)]
#[derive(Debug, Copy, Clone, Default)]
struct RawFcntlSyscall {}

impl FcntlSyscall for RawFcntlSyscall {
    fn fcntl(&self, fd: c_int, cmd: c_int, mut args: VaList<'_>) -> c_int {
        // SAFETY: every `next_arg::<T>` reads exactly the variadic slot
        // declared by libc for `cmd`, with the same type the caller supplied.
        // The fallback forwards the raw word for commands whose argument is a
        // pointer or an unlisted integer type; commands without a third
        // argument ignore the extra slot.
        unsafe {
            match cmd {
                libc::F_SETFL
                | libc::F_SETFD
                | libc::F_SETOWN
                | libc::F_DUPFD
                | libc::F_DUPFD_CLOEXEC => {
                    let arg: c_int = args.next_arg();
                    (*crate::common::constants::unix::fcntl)(fd, cmd, arg)
                }
                libc::F_GETLK | libc::F_SETLK | libc::F_SETLKW => {
                    let arg: *mut libc::flock = args.next_arg();
                    (*crate::common::constants::unix::fcntl)(fd, cmd, arg)
                }
                _ => {
                    let arg: usize = args.next_arg();
                    (*crate::common::constants::unix::fcntl)(fd, cmd, arg)
                }
            }
        }
    }
}
