//! Dispatch for the panic unwind path on Windows. On `windows-msvc` Rust
//! panics raise a C++-style SEH exception through `_CxxThrowException`,
//! which ends in `RaiseException`; on `windows-gnu` the Itanium
//! `_Unwind_RaiseException` from libgcc is used — the same entry as unix.
//! Neither is a syscall, but they ride the same bypass/reentrant bookkeeping
//! and `SyscallState` transitions as syscalls through
//! `impl_unpreemptive_syscall!`.

#![allow(non_snake_case, clippy::used_underscore_items)]

#[cfg(target_env = "gnu")]
use core::ffi::{c_int, c_void};

impl_unpreemptive_syscall!(
    RaiseExceptionSyscall,
    RaiseExceptionSyscallFacade -> RawRaiseExceptionSyscall
    impl_facade!(RaiseExceptionSyscallFacade),
    impl_raw!(RawRaiseExceptionSyscall),
    RaiseException(
        dwexceptioncode: u32,
        dwexceptionflags: u32,
        nnumberofarguments: u32,
        lparguments: *const usize,
    ) -> ()
);

#[cfg(target_env = "gnu")]
impl_unpreemptive_syscall!(
    UnwindRaiseExceptionSyscall,
    UnwindRaiseExceptionSyscallFacade -> RawUnwindRaiseExceptionSyscall
    impl_facade!(UnwindRaiseExceptionSyscallFacade),
    impl_raw!(RawUnwindRaiseExceptionSyscall),
    _Unwind_RaiseException(exception: *mut c_void) -> c_int
);
