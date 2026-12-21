use libc::pid_t;

impl_unpreemptive_syscall!(GetpidSyscall, GetpidSyscallFacade, RawGetpidSyscall, getpid() -> pid_t);
