use libc::{c_int, c_void, size_t};

impl_unpreemptive_syscall!(
    MunmapSyscall,
    MunmapSyscallFacade,
    RawMunmapSyscall,
    munmap(addr: *mut c_void, len: size_t) -> c_int
);
