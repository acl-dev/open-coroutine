use libc::{off64_t, size_t, ssize_t};
use std::ffi::{c_int, c_void};

trait Pread64Syscall {
    extern "C" fn pread64(
        &self,
        fd: c_int,
        buf: *mut c_void,
        len: size_t,
        offset: off64_t,
    ) -> ssize_t;
}

impl_syscall!(Pread64SyscallFacade, IoUringPread64Syscall, NioPread64Syscall, RawPread64Syscall,
    pread64(fd: c_int, buf: *mut c_void, len: size_t, offset: off64_t) -> ssize_t
);

impl_facade!(Pread64SyscallFacade, Pread64Syscall,
    pread64(fd: c_int, buf: *mut c_void, len: size_t, offset: off64_t) -> ssize_t
);

impl_io_uring_read!(IoUringPread64Syscall, Pread64Syscall,
    pread64(fd: c_int, buf: *mut c_void, len: size_t, offset: off64_t) -> ssize_t
);

impl_nio_read_buf!(NioPread64Syscall, Pread64Syscall,
    pread64(fd: c_int, buf: *mut c_void, len: size_t, offset: off64_t) -> ssize_t
);

impl_raw!(RawPread64Syscall, Pread64Syscall,
    pread64(fd: c_int, buf: *mut c_void, len: size_t, offset: off64_t) -> ssize_t
);
