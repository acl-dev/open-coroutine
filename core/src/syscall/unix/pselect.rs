use crate::common::constants::SLICE;
use crate::common::wait_slices;
use crate::io::EventLoops;
use libc::{fd_set, sigset_t, timespec};
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    PselectSyscall,
    PselectSyscallFacade,
    NioPselectSyscall,
    RawPselectSyscall,
    pselect(
        nfds: c_int,
        readfds: *mut fd_set,
        writefds: *mut fd_set,
        errorfds: *mut fd_set,
        timeout: *const timespec,
        sigmask: *const sigset_t
    ) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioPselectSyscall<I: PselectSyscall> {
    inner: I,
}

impl<I: PselectSyscall> PselectSyscall for NioPselectSyscall<I> {
    fn pselect(
        &self,
        nfds: c_int,
        readfds: *mut fd_set,
        writefds: *mut fd_set,
        errorfds: *mut fd_set,
        timeout: *const timespec,
        sigmask: *const sigset_t,
    ) -> c_int {
        if crate::syscall::is_bypass() {
            return self
                .inner
                .pselect(nfds, readfds, writefds, errorfds, timeout, sigmask);
        }
        // The kernel rejects invalid timespecs with EINVAL before waiting.
        let budget = if timeout.is_null() {
            None
        } else {
            // SAFETY: `timeout` is non-null and points at the caller's timespec.
            match crate::common::duration_from_timespec(unsafe { &*timeout }) {
                Ok(budget) => Some(budget),
                Err(errno) => {
                    crate::syscall::set_errno(errno);
                    return -1;
                }
            }
        };
        // The real pselect holds `sigmask` for the whole wait; this loop
        // only applies it during each instant probe — an accepted
        // approximation, same class as the select emulation's fd_set
        // restoration.
        let zero = timespec {
            tv_sec: 0,
            tv_nsec: 0,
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
            r = self.inner.pselect(
                nfds,
                readfds,
                writefds,
                errorfds,
                &raw const zero,
                sigmask,
            );
            if r != 0 {
                break;
            }
            let Some(wait) = slices.next() else {
                break;
            };
            _ = EventLoops::wait_event(Some(wait));

            if !readfds.is_null() {
                unsafe { *readfds = s[0] };
            }
            if !writefds.is_null() {
                unsafe { *writefds = s[1] };
            }
            if !errorfds.is_null() {
                unsafe { *errorfds = s[2] };
            }
        }
        r
    }
}
