//! Dispatch for the panic unwind path: `_Unwind_RaiseException`, the Itanium
//! C++ ABI unwinder entry invoked by `panic = "unwind"` builds. It is not a
//! syscall, but it rides the same bypass/reentrant bookkeeping as the syscall
//! facade layer.
//!
//! TODO(windows): Windows unwinding goes through `RaiseException`/SEH, not
//! `_Unwind_RaiseException` — add the windows dispatch here when needed.

#[cfg(unix)]
mod unix;

#[cfg(unix)]
pub use unix::*;
