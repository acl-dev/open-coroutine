use libc::{c_int, socklen_t};
use std::ffi::c_void;

trait GetsockoptSyscall {
    extern "C" fn getsockopt(
        &self,
        fd: c_int,
        level: c_int,
        name: c_int,
        optval: *mut c_void,
        optlen: *mut socklen_t,
    ) -> c_int;
}

impl_syscall!(GetsockoptSyscallFacade, RawGetsockoptSyscall,
    getsockopt(fd: c_int, level: c_int, name: c_int, optval: *mut c_void, optlen: *mut socklen_t) -> c_int
);

impl_facade!(GetsockoptSyscallFacade, GetsockoptSyscall,
    getsockopt(fd: c_int, level: c_int, name: c_int, optval: *mut c_void, optlen: *mut socklen_t) -> c_int
);

impl_raw!(RawGetsockoptSyscall, GetsockoptSyscall,
    getsockopt(fd: c_int, level: c_int, name: c_int, optval: *mut c_void, optlen: *mut socklen_t) -> c_int
);
