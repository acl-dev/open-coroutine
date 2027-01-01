use crate::common::constants::SLICE;
use crate::common::{duration_from_timeval, duration_into_timeval, wait_slices};
use crate::io::EventLoops;
use libc::{fd_set, timeval};
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    SelectSyscall,
    SelectSyscallFacade -> NioSelectSyscall -> RawSelectSyscall
    impl_facade!(SelectSyscallFacade),
    NioSelectSyscall,
    impl_raw!(RawSelectSyscall),
    select(
        nfds: c_int,
        readfds: *mut fd_set,
        writefds: *mut fd_set,
        errorfds: *mut fd_set,
        timeout: *mut timeval
    ) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioSelectSyscall<I: SelectSyscall> {
    inner: I,
}

impl<I: SelectSyscall> SelectSyscall for NioSelectSyscall<I> {
    fn select(
        &self,
        nfds: c_int,
        readfds: *mut fd_set,
        writefds: *mut fd_set,
        errorfds: *mut fd_set,
        timeout: *mut timeval,
    ) -> c_int {
        if crate::syscall::is_bypass() {
            return self.inner.select(nfds, readfds, writefds, errorfds, timeout);
        }
        // Invalid timevals are rejected like the kernel rejects them.
        let mut budget = if timeout.is_null() {
            None
        } else {
            // SAFETY: `timeout` is non-null and points at the caller's timeval.
            match duration_from_timeval(unsafe { &*timeout }) {
                Ok(budget) => Some(budget),
                Err(errno) => {
                    crate::syscall::set_errno(errno);
                    return -1;
                }
            }
        };
        let mut zero = timeval {
            tv_sec: 0,
            tv_usec: 0,
        };
        let mut s: [fd_set; 3] = unsafe { std::mem::zeroed() };
        if !readfds.is_null() {
            s[0] = unsafe { *readfds };
        }
        if !writefds.is_null() {
            s[1] = unsafe { *writefds };
        }
        if !errorfds.is_null() {
            s[2] = unsafe { *errorfds };
        }
        let mut slices = wait_slices(budget, SLICE);
        let mut r;
        loop {
            r = self.inner.select(nfds, readfds, writefds, errorfds, &raw mut zero);
            if r != 0 {
                break;
            }
            let Some(wait) = slices.next() else {
                break;
            };
            _ = EventLoops::wait_event(Some(wait));
            if let Some(left) = budget.as_mut() {
                *left = left.saturating_sub(wait);
            }

            if !readfds.is_null() {
                unsafe { *readfds = s[0] };
            }
            if !writefds.is_null() {
                unsafe { *writefds = s[1] };
            }
            if !errorfds.is_null() {
                unsafe { *errorfds = s[2] };
            }
            zero.tv_sec = 0;
            zero.tv_usec = 0;
        }
        // Linux select writes the unslept time back through `timeout` on
        // every non-error return (including timeout, which writes zero).
        if r >= 0
            && let Some(left) = budget
            && !timeout.is_null()
        {
            // SAFETY: `timeout` is non-null and points at the caller's timeval.
            duration_into_timeval(left, unsafe { &mut *timeout });
        }
        r
    }
}
