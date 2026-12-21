use libc::pid_t;

impl_unpreemptive_syscall!(GettidSyscall, GettidSyscallFacade, RawGettidSyscall, gettid() -> pid_t);
