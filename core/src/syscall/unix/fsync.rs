use std::ffi::c_int;

impl_unpreemptive_syscall!(
    FsyncSyscall,
    FsyncSyscallFacade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] IoUringFsyncSyscall -> RawFsyncSyscall
    impl_facade!(FsyncSyscallFacade),
    impl_io_uring!(IoUringFsyncSyscall),
    impl_raw!(RawFsyncSyscall),
    fsync(fd: c_int) -> c_int
);
