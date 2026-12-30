//! `fcntl` interpose.
//!
//! The entry is C-variadic: the hook forwards its `va_list` as a named
//! `VaList` parameter. Forwarding that `VaList` into a C `...` slot would pass
//! the `va_list` cursor itself as the third argument, so `RawFcntlSyscall`
//! decodes the slot declared by libc for `cmd` before calling the real entry.

use std::ffi::{VaList, c_int};

impl_unpreemptive_syscall!(
    FcntlSyscall,
    FcntlSyscallFacade,
    NioFcntlSyscall,
    custom RawFcntlSyscall,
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
            // Clone the cursor so RawFcntlSyscall still reads from the start.
            Some(unsafe { args.clone().next_arg::<c_int>() })
        } else {
            None
        };
        let r = self.inner.fcntl(fd, cmd, args);
        if r >= 0 {
            match cmd {
                libc::F_SETFL => {
                    if let Some(flags) = setfl_flags {
                        crate::common::fd::set_is_non_blocking(fd, (flags & libc::O_NONBLOCK) != 0);
                    }
                }
                libc::F_GETFL => {
                    crate::common::fd::set_is_non_blocking(fd, (r & libc::O_NONBLOCK) != 0);
                }
                libc::F_DUPFD | libc::F_DUPFD_CLOEXEC => {
                    crate::common::fd::duplicate_fd(fd, r);
                }
                _ => {}
            }
        }
        r
    }
}

#[allow(clippy::too_many_lines)]
#[repr(C)]
#[derive(Debug, Copy, Clone, Default)]
struct RawFcntlSyscall {}

impl FcntlSyscall for RawFcntlSyscall {
    fn fcntl(&self, fd: c_int, cmd: c_int, mut args: VaList<'_>) -> c_int {
        // SAFETY: every `next_arg::<T>` reads exactly the variadic slot
        // declared by libc for `cmd`, with the same type the caller supplied.
        // The fallback passes a harmless extra `usize` slot for commands
        // without a third argument (C variadic callees ignore unused slots).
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
                // `cmd` values not listed above still carry at most one
                // variadic argument. Forwarding the raw `usize` slot
                // preserves whatever the caller placed there — pointer or
                // integer — bit-for-bit, which the callee then reads with
                // its own declared type. Commands without an argument ignore
                // the extra slot.
                _ => {
                    let arg: usize = args.next_arg();
                    (*crate::common::constants::unix::fcntl)(fd, cmd, arg)
                }
            }
        }
    }
}
