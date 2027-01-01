use crate::io::EventLoops;
use crate::syscall::reset_errno;
use std::ffi::{c_int, c_uint};
use std::time::Duration;

impl_unpreemptive_syscall!(
    UsleepSyscall,
    UsleepSyscallFacade -> NioUsleepSyscall -> RawUsleepSyscall
    impl_facade!(UsleepSyscallFacade),
    NioUsleepSyscall,
    impl_raw!(RawUsleepSyscall),
    usleep(microseconds: c_uint) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioUsleepSyscall<I: UsleepSyscall> {
    inner: I,
}

impl<I: UsleepSyscall> UsleepSyscall for NioUsleepSyscall<I> {
    fn usleep(
        &self,
        microseconds: c_uint,
    ) -> c_int {
        if crate::syscall::is_bypass() {
            return self.inner.usleep(microseconds);
        }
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
