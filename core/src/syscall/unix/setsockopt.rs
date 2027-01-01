use std::ffi::{c_int, c_void};
use libc::{socklen_t, timeval};
use crate::common::fd::{get_time_limit, set_recv_time_limit, set_send_time_limit};

impl_unpreemptive_syscall!(
    SetsockoptSyscall,
    SetsockoptSyscallFacade -> NioSetsockoptSyscall -> RawSetsockoptSyscall
    impl_facade!(SetsockoptSyscallFacade),
    NioSetsockoptSyscall,
    impl_raw!(RawSetsockoptSyscall),
    setsockopt(socket: c_int, level: c_int, name: c_int, value: *const c_void, option_len: socklen_t) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioSetsockoptSyscall<I: SetsockoptSyscall> {
    inner: I,
}

impl<I: SetsockoptSyscall> SetsockoptSyscall for NioSetsockoptSyscall<I> {
    fn setsockopt(
        &self,
        socket: c_int,
        level: c_int,
        name: c_int,
        value: *const c_void,
        option_len: socklen_t
    ) -> c_int {
        let r= self.inner.setsockopt(socket, level, name, value, option_len);
        if 0 == r && libc::SOL_SOCKET == level {
            if libc::SO_SNDTIMEO == name {
                set_send_time_limit(socket, get_time_limit(unsafe { &*value.cast::<timeval>() }));
            } else if libc::SO_RCVTIMEO == name {
                set_recv_time_limit(socket, get_time_limit(unsafe { &*value.cast::<timeval>() }));
            }
        }
        r
    }
}
