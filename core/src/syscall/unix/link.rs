use std::ffi::{c_char, c_int};

impl_unpreemptive_syscall!(
    LinkSyscall,
    LinkSyscallFacade,
    RawLinkSyscall,
    link(src: *const c_char, dst: *const c_char) -> c_int
);
