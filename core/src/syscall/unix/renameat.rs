use std::ffi::{c_char, c_int};

impl_unpreemptive_syscall!(
    RenameatSyscall,
    RenameatSyscallFacade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] IoUringRenameatSyscall -> RawRenameatSyscall
    impl_facade!(RenameatSyscallFacade),
    impl_io_uring!(IoUringRenameatSyscall),
    impl_raw!(RawRenameatSyscall),
    renameat(olddirfd: c_int, oldpath: *const c_char, newdirfd: c_int, newpath: *const c_char) -> c_int
);
