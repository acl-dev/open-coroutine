use libc::epoll_event;
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    EpollWaitSyscall,
    EpollWaitSyscallFacade,
    RawEpollWaitSyscall,
    epoll_wait(
        epfd: c_int,
        events: *mut epoll_event,
        maxevents: c_int,
        timeout: c_int
    ) -> c_int
);
