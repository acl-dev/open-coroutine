use std::ffi::c_int;

impl_trait!(SocketSyscall, socket(domain: c_int, ty: c_int, protocol: c_int) -> c_int);

impl_syscall2!(SocketSyscallFacade, IoUringSocketSyscall, RawSocketSyscall,
    socket(domain: c_int, ty: c_int, protocol: c_int) -> c_int
);

impl_facade!(SocketSyscallFacade, SocketSyscall,
    socket(domain: c_int, ty: c_int, protocol: c_int) -> c_int
);

impl_io_uring!(IoUringSocketSyscall, SocketSyscall,
    socket(domain: c_int, ty: c_int, protocol: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Copy, Clone, Default)]
struct RawSocketSyscall {}

impl SocketSyscall for RawSocketSyscall {
    fn socket(&self, domain: c_int, ty: c_int, protocol: c_int) -> c_int {
        let r = unsafe { (*crate::common::constants::unix::socket)(domain, ty, protocol) };
        if r >= 0 {
            _ = crate::common::fd::set_is_socket(r);
        }
        r
    }
}
