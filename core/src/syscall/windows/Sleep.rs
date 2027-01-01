use crate::io::EventLoops;
use std::time::Duration;

impl_unpreemptive_syscall!(
    SleepSyscall,
    SleepSyscallFacade -> NioSleepSyscall -> RawSleepSyscall
    impl_facade!(SleepSyscallFacade),
    NioSleepSyscall,
    impl_raw!(RawSleepSyscall),
    Sleep(dw_milliseconds: u32) -> ()
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioSleepSyscall<I: SleepSyscall> {
    inner: I,
}

impl<I: SleepSyscall> SleepSyscall for NioSleepSyscall<I> {
    fn Sleep(&self, dw_milliseconds: u32) {
        if crate::syscall::is_bypass() {
            return self.inner.Sleep(dw_milliseconds);
        }
        let time = Duration::from_millis(u64::from(dw_milliseconds));
        if let Some(co) = crate::scheduler::SchedulableCoroutine::current() {
            let syscall_name = crate::common::constants::SyscallName::Sleep;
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
    }
}
