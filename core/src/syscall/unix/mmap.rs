use libc::{c_int, c_void, off_t, size_t};

impl_unpreemptive_syscall!(
    MmapSyscall,
    MmapSyscallFacade -> RawMmapSyscall
    impl_facade!(MmapSyscallFacade),
    impl_raw!(RawMmapSyscall),
    mmap(
        addr: *mut c_void,
        len: size_t,
        prot: c_int,
        flags: c_int,
        fd: c_int,
        offset: off_t,
    ) -> *mut c_void
);
