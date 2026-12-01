use crate::net::EventLoops;
use std::ffi::c_int;
use std::time::Duration;
use windows_sys::Win32::Networking::WinSock::{FD_SET, TIMEVAL};

trait SelectSyscall {
    extern "system" fn select(
        &self,
        nfds: c_int,
        readfds: *mut FD_SET,
        writefds: *mut FD_SET,
        errorfds: *mut FD_SET,
        timeout: *mut TIMEVAL,
    ) -> c_int;
}

impl_syscall!(SelectSyscallFacade, NioSelectSyscall, RawSelectSyscall,
    select(
        nfds: c_int,
        readfds: *mut FD_SET,
        writefds: *mut FD_SET,
        errorfds: *mut FD_SET,
        timeout: *mut TIMEVAL
    ) -> c_int
);

impl_facade!(SelectSyscallFacade, SelectSyscall,
    select(
        nfds: c_int,
        readfds: *mut FD_SET,
        writefds: *mut FD_SET,
        errorfds: *mut FD_SET,
        timeout: *mut TIMEVAL
    ) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioSelectSyscall<I: SelectSyscall> {
    inner: I,
}

impl<I: SelectSyscall> SelectSyscall for NioSelectSyscall<I> {
    extern "system" fn select(
        &self,
        nfds: c_int,
        readfds: *mut FD_SET,
        writefds: *mut FD_SET,
        errorfds: *mut FD_SET,
        timeout: *mut TIMEVAL,
    ) -> c_int {
        // TIMEVAL is in microseconds; keep `t` in micros so the slice
        // backoff below is not inflated by 1000x.
        let mut t = if timeout.is_null() {
            u64::MAX
        } else {
            unsafe {
                u64::try_from((*timeout).tv_sec)
                    .expect("overflow")
                    .saturating_mul(1_000_000)
                    .saturating_add(u64::try_from((*timeout).tv_usec).expect("overflow"))
            }
        };
        let mut o = TIMEVAL {
            tv_sec: 0,
            tv_usec: 0,
        };
        let mut s: [FD_SET; 3] = unsafe { std::mem::zeroed() };
        if !readfds.is_null() {
            s[0] = unsafe { *readfds };
        }
        if !writefds.is_null() {
            s[1] = unsafe { *writefds };
        }
        if !errorfds.is_null() {
            s[2] = unsafe { *errorfds };
        }
        let mut x = 1;
        let mut r;
        // just check select every x ms
        loop {
            r = self
                .inner
                .select(nfds, readfds, writefds, errorfds, &raw mut o);
            if r != 0 || t == 0 {
                break;
            }
            let wait_micros = t.min(x * 1_000);
            _ = EventLoops::wait_event(Some(Duration::from_micros(wait_micros)));
            if t != u64::MAX {
                t = t.saturating_sub(wait_micros);
            }
            if x < 16 {
                x <<= 1;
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
            o.tv_sec = 0;
            o.tv_usec = 0;
        }
        r
    }
}

impl_raw!(RawSelectSyscall, SelectSyscall,
    select(
        nfds: c_int,
        readfds: *mut FD_SET,
        writefds: *mut FD_SET,
        errorfds: *mut FD_SET,
        timeout: *mut TIMEVAL
    ) -> c_int
);
