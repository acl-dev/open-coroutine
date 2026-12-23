//! Dispatch for the panic unwind path: `_Unwind_RaiseException`, the Itanium
//! C++ ABI unwinder entry invoked by `panic = "unwind"` builds on unix and
//! `windows-gnu`, and `RaiseException`, the SEH entry that `windows-msvc`
//! panics reach through `_CxxThrowException`. Neither is a syscall, but they
//! ride the same bypass/reentrant bookkeeping as the syscall facade layer.

#[cfg(unix)]
mod unix;

#[cfg(unix)]
pub use unix::*;

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::*;
