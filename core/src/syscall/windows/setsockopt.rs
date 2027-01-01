use std::ffi::c_int;
use windows_sys::core::PSTR;
use crate::common::fd::{set_recv_time_limit, set_send_time_limit};
use windows_sys::Win32::Networking::WinSock::{SO_RCVTIMEO, SO_SNDTIMEO, SOCKET, SOL_SOCKET};

impl_unpreemptive_syscall!(
    SetsockoptSyscall,
    SetsockoptSyscallFacade -> NioSetsockoptSyscall -> RawSetsockoptSyscall
    impl_facade!(SetsockoptSyscallFacade),
    NioSetsockoptSyscall,
    impl_raw!(RawSetsockoptSyscall),
    setsockopt(socket: SOCKET, level: c_int, name: c_int, value: PSTR, option_len: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioSetsockoptSyscall<I: SetsockoptSyscall> {
    inner: I,
}

#[allow(clippy::cast_ptr_alignment)]
impl<I: SetsockoptSyscall> SetsockoptSyscall for NioSetsockoptSyscall<I> {
    fn setsockopt(
        &self,
        socket: SOCKET,
        level: c_int,
        name: c_int,
        value: PSTR,
        option_len: c_int
    ) -> c_int {
        let r= self.inner.setsockopt(socket, level, name, value, option_len);
        if 0 == r && SOL_SOCKET == level {
            if SO_SNDTIMEO == name {
                let ms = unsafe { *value.cast::<c_int>() };
                let mut time_limit = u64::try_from(ms)
                    .expect("overflow")
                    .saturating_mul(1_000_000);
                if 0 == time_limit {
                    // 取消超时
                    time_limit = u64::MAX;
                }
                set_send_time_limit(socket, time_limit);
            } else if SO_RCVTIMEO == name {
                let ms = unsafe { *value.cast::<c_int>() };
                let mut time_limit = u64::try_from(ms)
                    .expect("overflow")
                    .saturating_mul(1_000_000);
                if 0 == time_limit {
                    // 取消超时
                    time_limit = u64::MAX;
                }
                set_recv_time_limit(socket, time_limit);
            }
        }
        r
    }
}
