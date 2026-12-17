use libc::{c_int, stat};

trait FstatSyscall {
    extern "C" fn fstat(&self, fd: c_int, buf: *mut stat) -> c_int;
}

impl_syscall!(FstatSyscallFacade, RawFstatSyscall,
    fstat(fd: c_int, buf: *mut stat) -> c_int
);

impl_facade!(FstatSyscallFacade, FstatSyscall,
    fstat(fd: c_int, buf: *mut stat) -> c_int
);

impl_raw!(RawFstatSyscall, FstatSyscall,
    fstat(fd: c_int, buf: *mut stat) -> c_int
);
