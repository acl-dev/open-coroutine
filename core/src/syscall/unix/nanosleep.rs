use crate::io::EventLoops;
use crate::syscall::{reset_errno, set_errno};
use libc::timespec;
use std::ffi::c_int;
use std::time::Duration;

impl_unpreemptive_syscall!(
    NanosleepSyscall,
    NanosleepSyscallFacade -> NioNanosleepSyscall -> RawNanosleepSyscall
    impl_facade!(NanosleepSyscallFacade),
    NioNanosleepSyscall,
    impl_raw!(RawNanosleepSyscall),
    nanosleep(rqtp: *const timespec, rmtp: *mut timespec) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioNanosleepSyscall<I: NanosleepSyscall> {
    inner: I,
}

impl<I: NanosleepSyscall> NanosleepSyscall for NioNanosleepSyscall<I> {
    fn nanosleep(
        &self,
        rqtp: *const timespec,
        rmtp: *mut timespec,
    ) -> c_int {
        if crate::syscall::is_bypass() {
            return self.inner.nanosleep(rqtp, rmtp);
        }
        let rqtp = unsafe { *rqtp };
        if rqtp.tv_sec < 0 || rqtp.tv_nsec < 0 || rqtp.tv_nsec > 999_999_999 {
            set_errno(libc::EINVAL);
            return -1;
        }
        let time = Duration::new(
            rqtp.tv_sec.try_into().expect("overflow"),
            rqtp.tv_nsec.try_into().expect("overflow")
        );
        if let Some(co) = crate::scheduler::SchedulableCoroutine::current() {
            let syscall_name = crate::common::constants::SyscallName::nanosleep;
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
        //等待事件到来
        _ = EventLoops::wait_event(Some(time));
        reset_errno();
        if !rmtp.is_null() {
            unsafe {
                (*rmtp).tv_sec = 0;
                (*rmtp).tv_nsec = 0;
            }
        }
        0
    }
}
