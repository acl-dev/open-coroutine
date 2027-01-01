use crate::io::EventLoops;
use crate::syscall::set_errno;
use std::ffi::c_int;

impl_unpreemptive_syscall!(
    ShutdownSyscall,
    ShutdownSyscallFacade -> #[cfg(all(target_os = "linux", feature = "completion_io"))] IoUringShutdownSyscall -> NioShutdownSyscall -> RawShutdownSyscall
    impl_facade!(ShutdownSyscallFacade),
    impl_io_uring!(IoUringShutdownSyscall),
    NioShutdownSyscall,
    impl_raw!(RawShutdownSyscall),
    shutdown(fd: c_int, how: c_int) -> c_int
);

#[repr(C)]
#[derive(Debug, Default)]
struct NioShutdownSyscall<I: ShutdownSyscall> {
    inner: I,
}

impl<I: ShutdownSyscall> ShutdownSyscall for NioShutdownSyscall<I> {
    fn shutdown(
        &self,
        fd: c_int,
        how: c_int,
    ) -> c_int {
        if crate::syscall::is_bypass() {
            return self.inner.shutdown(fd, how);
        }
        _ = match how {
            libc::SHUT_RD => EventLoops::del_read_event(fd),
            libc::SHUT_WR => EventLoops::del_write_event(fd),
            libc::SHUT_RDWR => EventLoops::del_event(fd),
            _ => {
                set_errno(libc::EINVAL);
                return -1;
            }
        };
        self.inner.shutdown(fd, how)
    }
}
