use libc::{epoll_event, sigset_t};
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    EpollPwaitSyscall,
    EpollPwaitSyscallFacade -> RawEpollPwaitSyscall
    impl_facade!(EpollPwaitSyscallFacade),
    impl_raw!(RawEpollPwaitSyscall),
    epoll_pwait(
        epfd: c_int,
        events: *mut epoll_event,
        maxevents: c_int,
        timeout: c_int,
        sigmask: *const sigset_t
    ) -> c_int
);
