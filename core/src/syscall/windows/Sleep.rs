use crate::net::EventLoops;
use std::time::Duration;

trait SleepSyscall {
    extern "system" fn Sleep(&self, dw_milliseconds: u32);
}

impl_syscall!(SleepSyscallFacade, NioSleepSyscall, Sleep(dw_milliseconds: u32) -> ());

impl_facade!(SleepSyscallFacade, SleepSyscall,
    Sleep(dw_milliseconds: u32) -> ()
);

#[repr(C)]
#[derive(Debug, Copy, Clone, Default)]
struct NioSleepSyscall {}

impl SleepSyscall for NioSleepSyscall {
    extern "system" fn Sleep(&self, dw_milliseconds: u32) {
        let time = Duration::from_millis(u64::from(dw_milliseconds));
        if let Some(co) = crate::scheduler::SchedulableCoroutine::current() {
            let syscall = crate::common::constants::SyscallName::Sleep;
            let new_state = crate::common::constants::SyscallState::Suspend(
                crate::common::get_timeout_time(time),
            );
            if co.syscall((), syscall, new_state).is_err() {
                crate::error!(
                    "{} change to syscall {} {} failed !",
                    co.name(),
                    syscall,
                    new_state
                );
            }
        }
        _ = EventLoops::wait_event(Some(time));
    }
}
