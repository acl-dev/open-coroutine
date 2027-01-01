use libc::off_t;
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    LseekSyscall,
    LseekSyscallFacade -> RawLseekSyscall
    impl_facade!(LseekSyscallFacade),
    impl_raw!(RawLseekSyscall),
    lseek(fd: c_int, offset: off_t, whence: c_int) -> off_t
);
