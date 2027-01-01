//! `ioctl` dispatch chain.
//!
//! Like `fcntl`, `ioctl` is C-variadic: the hook forwards the caller's
//! `va_list` as a named `VaList` parameter, and `RawIoctlSyscall` decodes the
//! kernel-ABI argument slot before calling the original variadic entry point.
//! `FIONBIO` changes the socket's non-blocking state without going through
//! `fcntl(F_SETFL)`, so the NIO layer refreshes the `common::fd` cache on a
//! successful call, mirroring the Windows `ioctlsocket` handler.

use crate::common::constants::IoctlRequest;
use std::ffi::{VaList, c_int};

impl_unpreemptive_syscall!(
    IoctlSyscall,
    IoctlSyscallFacade -> NioIoctlSyscall -> RawIoctlSyscall
    impl_facade!(IoctlSyscallFacade),
    NioIoctlSyscall,
    RawIoctlSyscall,
    ioctl(fd: c_int, request: IoctlRequest, args: VaList<'_>) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioIoctlSyscall<I: IoctlSyscall> {
    inner: I,
}

impl<I: IoctlSyscall> IoctlSyscall for NioIoctlSyscall<I> {
    fn ioctl(&self, fd: c_int, request: IoctlRequest, args: VaList<'_>) -> c_int {
        let fionbio_argp = if request == libc::FIONBIO {
            let mut peek = args.clone();
            // SAFETY: `FIONBIO` passes a pointer to an `int` as its single
            // variadic argument.
            Some(unsafe { peek.next_arg::<*const c_int>() })
        } else {
            None
        };
        let r = self.inner.ioctl(fd, request, args);
        if r == 0
            && let Some(argp) = fionbio_argp
            && !argp.is_null()
        {
            // SAFETY: the kernel accepted the caller's `int *` argument, so
            // it points to an initialized `int`.
            let non_blocking = unsafe { *argp } != 0;
            crate::common::fd::set_is_non_blocking(fd, non_blocking);
        }
        r
    }
}

#[repr(C)]
#[derive(Debug, Copy, Clone, Default)]
struct RawIoctlSyscall {}

impl IoctlSyscall for RawIoctlSyscall {
    fn ioctl(&self, fd: c_int, request: IoctlRequest, mut args: VaList<'_>) -> c_int {
        // SAFETY: the kernel ABI carries one pointer-sized argument slot after
        // the request word. Reading it as `usize` preserves both pointer and
        // integer arguments, the same policy as `fcntl`'s fallback arm.
        let arg: usize = unsafe { args.next_arg() };
        unsafe { (*crate::common::constants::unix::ioctl)(fd, request, arg) }
    }
}
