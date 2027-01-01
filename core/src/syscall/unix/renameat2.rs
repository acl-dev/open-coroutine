use std::ffi::{c_char, c_int, c_uint};

impl_unpreemptive_syscall!(
    Renameat2Syscall,
    Renameat2SyscallFacade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] IoUringRenameat2Syscall -> RawRenameat2Syscall
    impl_facade!(Renameat2SyscallFacade),
    impl_io_uring!(IoUringRenameat2Syscall),
    impl_raw!(RawRenameat2Syscall),
    renameat2(
        olddirfd: c_int,
        oldpath: *const c_char,
        newdirfd: c_int,
        newpath: *const c_char,
        flags: c_uint,
    ) -> c_int
);
