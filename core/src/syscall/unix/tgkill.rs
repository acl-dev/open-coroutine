use libc::{c_int, pid_t};

impl_unpreemptive_syscall!(
    TgkillSyscall,
    TgkillSyscallFacade -> RawTgkillSyscall
    impl_facade!(TgkillSyscallFacade),
    impl_raw!(RawTgkillSyscall),
    tgkill(tgid: pid_t, tid: pid_t, sig: c_int) -> c_int
);
