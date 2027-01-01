use libc::mode_t;
use std::ffi::{c_char, c_int};

impl_unpreemptive_syscall!(
    MkdiratSyscall,
    MkdiratSyscallFacade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] IoUringMkdiratSyscall -> RawMkdiratSyscall
    impl_facade!(MkdiratSyscallFacade),
    impl_io_uring!(IoUringMkdiratSyscall),
    impl_raw!(RawMkdiratSyscall),
    mkdirat(dirfd: c_int, pathname: *const c_char, mode: mode_t) -> c_int
);
