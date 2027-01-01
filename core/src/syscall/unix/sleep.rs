use crate::io::EventLoops;
use crate::syscall::reset_errno;
use std::ffi::c_uint;
use std::time::Duration;

impl_unpreemptive_syscall!(
    SleepSyscall,
    SleepSyscallFacade -> NioSleepSyscall -> RawSleepSyscall
    impl_facade!(SleepSyscallFacade),
    NioSleepSyscall,
    impl_raw!(RawSleepSyscall),
    sleep(secs: c_uint) -> c_uint
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioSleepSyscall<I: SleepSyscall> {
    inner: I,
}

impl<I: SleepSyscall> SleepSyscall for NioSleepSyscall<I> {
    fn sleep(
        &self,
        secs: c_uint,
    ) -> c_uint {
        if crate::syscall::is_bypass() {
            return self.inner.sleep(secs);
        }
        let time = Duration::from_secs(u64::from(secs));
        if let Some(co) = crate::scheduler::SchedulableCoroutine::current() {
            let syscall_name = crate::common::constants::SyscallName::sleep;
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
