use libc::{off64_t, size_t, ssize_t};
use std::ffi::{c_int, c_void};

trait Pwrite64Syscall {
    extern "C" fn pwrite64(
        &self,
        fd: c_int,
        buf: *const c_void,
        count: size_t,
        offset: off64_t,
    ) -> ssize_t;
}

impl_syscall!(Pwrite64SyscallFacade, IoUringPwrite64Syscall, NioPwrite64Syscall, RawPwrite64Syscall,
    pwrite64(fd: c_int, buf: *const c_void, len: size_t, offset: off64_t) -> ssize_t
);

impl_facade!(Pwrite64SyscallFacade, Pwrite64Syscall,
    pwrite64(fd: c_int, buf: *const c_void, len: size_t, offset: off64_t) -> ssize_t
);

impl_io_uring_write!(IoUringPwrite64Syscall, Pwrite64Syscall,
    pwrite64(fd: c_int, buf: *const c_void, len: size_t, offset: off64_t) -> ssize_t
);

impl_nio_write_buf!(NioPwrite64Syscall, Pwrite64Syscall,
    pwrite64(fd: c_int, buf: *const c_void, len: size_t, offset: off64_t) -> ssize_t
);

impl_raw!(RawPwrite64Syscall, Pwrite64Syscall,
    pwrite64(fd: c_int, buf: *const c_void, len: size_t, offset: off64_t) -> ssize_t
);
