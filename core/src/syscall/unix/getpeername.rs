use libc::{c_int, sockaddr, socklen_t};

trait GetpeernameSyscall {
    extern "C" fn getpeername(
        &self,
        fd: c_int,
        addr: *mut sockaddr,
        addrlen: *mut socklen_t,
    ) -> c_int;
}

impl_syscall!(GetpeernameSyscallFacade, RawGetpeernameSyscall,
    getpeername(fd: c_int, addr: *mut sockaddr, addrlen: *mut socklen_t) -> c_int
);

impl_facade!(GetpeernameSyscallFacade, GetpeernameSyscall,
    getpeername(fd: c_int, addr: *mut sockaddr, addrlen: *mut socklen_t) -> c_int
);

impl_raw!(RawGetpeernameSyscall, GetpeernameSyscall,
    getpeername(fd: c_int, addr: *mut sockaddr, addrlen: *mut socklen_t) -> c_int
);
