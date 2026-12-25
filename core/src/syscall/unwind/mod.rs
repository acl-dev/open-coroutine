//! Dispatch for the backtrace/panic unwind path: `_Unwind_RaiseException`,
//! the Itanium C++ ABI unwinder entry invoked by `panic = "unwind"` builds on
//! unix and `windows-gnu`, `_Unwind_Backtrace` and its libunwind accessors
//! used by `std::backtrace` on unix, `RtlCaptureContext`/
//! `RtlLookupFunctionEntry`/`RtlVirtualUnwind` used by Windows backtraces, and
//! `RaiseException`, the SEH entry that `windows-msvc` panics reach through
//! `_CxxThrowException`. None is a syscall, but they ride the same
//! bypass/reentrant bookkeeping and facade dispatch as syscalls via
//! `impl_unpreemptive_syscall!`.

#[cfg(unix)]
mod unix;

#[cfg(unix)]
pub use unix::*;

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::*;
