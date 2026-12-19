use crate::net::EventLoops;
use crate::syscall::reset_errno;
use std::ffi::{c_int, c_uint};
use std::time::Duration;

trait UsleepSyscall {
    extern "C" fn usleep(
        &self,
        microseconds: c_uint,
    ) -> c_int;
}

impl_syscall!(UsleepSyscallFacade, NioUsleepSyscall,
    usleep(microseconds: c_uint) -> c_int
);

impl_facade!(UsleepSyscallFacade, UsleepSyscall,
    usleep(microseconds: c_uint) -> c_int
);

#[repr(C)]
#[derive(Debug, Copy, Clone, Default)]
struct NioUsleepSyscall {}

impl UsleepSyscall for NioUsleepSyscall {
    extern "C" fn usleep(
        &self,
        microseconds: c_uint,
    ) -> c_int {
        let time = match u64::from(microseconds).checked_mul(1_000) {
            Some(v) => Duration::from_nanos(v),
            None => Duration::MAX,
        };
        if let Some(co) = crate::scheduler::SchedulableCoroutine::current() {
            let syscall_name = crate::common::constants::SyscallName::usleep;
            let new_state = crate::common::constants::SyscallState::Suspend(
                crate::common::get_timeout_time(time),
            );
            if co.syscall((), syscall_name, new_state).is_err() {
                crate::error!(
                    "{} change to syscall {} {} failed !",
                    co.name(),
                    syscall_name,
                    new_state
                );
            }
        }
        _ = EventLoops::wait_event(Some(time));
        reset_errno();
        0
    }
}
