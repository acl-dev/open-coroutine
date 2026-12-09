use crate::net::EventLoops;
use std::ffi::c_int;

trait CloseSyscall {
    extern "C" fn close(&self, fd: c_int) -> c_int;
}

// `close` deliberately stays on the Facade -> Nio -> Raw chain: routing it
// through io_uring (`IORING_OP_CLOSE`) suspends the caller on a per-coroutine
// wait-table token, but `close` is invoked reentrantly by runtime internals
// (e.g. the log appender) while a dispatch is already in flight, and the
// shared token then collides. A synchronous close has no meaningful blocking
// cost, so there is nothing to gain from the async path anyway.
impl_syscall!(CloseSyscallFacade, NioCloseSyscall, RawCloseSyscall,
    close(fd: c_int) -> c_int
);

impl_facade!(CloseSyscallFacade, CloseSyscall, close(fd: c_int) -> c_int);

#[repr(C)]
#[derive(Debug, Default)]
struct NioCloseSyscall<I: CloseSyscall> {
    inner: I,
}

impl<I: CloseSyscall> CloseSyscall for NioCloseSyscall<I> {
    extern "C" fn close(&self, fd: c_int) -> c_int {
        _ = EventLoops::del_event(fd);
        self.inner.close(fd)
    }
}

impl_raw!(RawCloseSyscall, CloseSyscall, close(fd: c_int) -> c_int);
