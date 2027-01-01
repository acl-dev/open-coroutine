use std::convert::TryInto;
use crate::io::EventLoops;
use std::ffi::{c_int, c_uint};
use std::time::Duration;
use windows_sys::Win32::Networking::WinSock::WSAPOLLFD;

impl_unpreemptive_syscall!(
    PollSyscall,
    PollSyscallFacade -> NioPollSyscall -> RawPollSyscall
    impl_facade!(PollSyscallFacade),
    NioPollSyscall,
    impl_raw!(RawPollSyscall),
    WSAPoll(fds: *mut WSAPOLLFD, nfds: c_uint, timeout: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioPollSyscall<I: PollSyscall> {
    inner: I,
}

impl<I: PollSyscall> PollSyscall for NioPollSyscall<I> {
    fn WSAPoll(
        &self,
        fds: *mut WSAPOLLFD,
        nfds: c_uint,
        timeout: c_int,
    ) -> c_int {
        if crate::syscall::is_bypass() {
            return self.inner.WSAPoll(fds, nfds, timeout);
        }
        let mut t = if timeout < 0 { c_int::MAX } else { timeout };
        let mut x = 1;
        let mut r;
        // just check poll every x ms
        loop {
            r = self.inner.WSAPoll(fds, nfds, 0);
            if r != 0 || t == 0 {
                break;
            }
            _ = EventLoops::wait_event(Some(Duration::from_millis(t.min(x).try_into().expect("overflow"))));
            if t != c_int::MAX {
                t = if t > x { t - x } else { 0 };
            }
            if x < 16 {
                x <<= 1;
            }
        }
        r
    }
}
