//! Unix dispatch for `_Unwind_RaiseException` — a hand-written mirror of the
//! `impl_trait!`/`impl_facade!`/`impl_syscall!`/`impl_raw!` expansion. Those
//! macros live in `syscall::unix` and assume syscall semantics, so the chain
//! (`Facade -> Raw`) is spelled out here.

#![allow(non_snake_case, clippy::used_underscore_items)]

use core::ffi::{c_int, c_void};
use std::sync::LazyLock;

use crate::common::constants::{self, SyscallName};

/// Itanium C++ ABI unwinder entry point. `exception` is an opaque
/// `_Unwind_Exception *`; `_Unwind_Reason_Code` is ABI-compatible with
/// `c_int` and is only forwarded, never inspected.
trait UnwindRaiseException {
    extern "C-unwind" fn _Unwind_RaiseException(&self, exception: *mut c_void) -> c_int;
}

#[repr(C)]
#[derive(Debug, Default)]
struct UnwindRaiseExceptionFacade<I: UnwindRaiseException> {
    inner: I,
}

impl<I: UnwindRaiseException> UnwindRaiseException for UnwindRaiseExceptionFacade<I> {
    extern "C-unwind" fn _Unwind_RaiseException(&self, exception: *mut c_void) -> c_int {
        if crate::syscall::is_bypass() || crate::syscall::is_reentrant() {
            return self.inner._Unwind_RaiseException(exception);
        }
        let _guard = crate::syscall::ReentrantGuard::new();
        let syscall_name = SyscallName::_Unwind_RaiseException;
        crate::info!("enter syscall {}", syscall_name);
        // No `SyscallState::Executing` transition and no exit path: on
        // success the unwinder never returns here — it installs the landing
        // pad context and this frame is destroyed during phase 2. The
        // coroutine is still `Running` user code after `catch_unwind`, so
        // marking it `Executing` would strand it in the syscall table.
        let r = self.inner._Unwind_RaiseException(exception);
        crate::info!(
            "exit syscall {} {:?} {}",
            syscall_name,
            r,
            std::io::Error::last_os_error()
        );
        r
    }
}

#[repr(C)]
#[derive(Debug, Copy, Clone, Default)]
struct RawUnwindRaiseException;

impl UnwindRaiseException for RawUnwindRaiseException {
    extern "C-unwind" fn _Unwind_RaiseException(&self, exception: *mut c_void) -> c_int {
        // Invoke the original entry point resolved once in
        // `constants::unix` — hook registry, `dlsym(RTLD_NEXT)`, then the
        // direct link when no hook is installed.
        unsafe { (*constants::unix::_Unwind_RaiseException)(exception) }
    }
}

static CHAIN: LazyLock<UnwindRaiseExceptionFacade<RawUnwindRaiseException>> =
    LazyLock::new(Default::default);

/// Dispatch entry point interposed by `open-coroutine-hook`; mirrors the
/// `impl_syscall!` two-name arm (`Facade -> Raw`).
#[must_use]
pub extern "C-unwind" fn _Unwind_RaiseException(exception: *mut c_void) -> c_int {
    CHAIN._Unwind_RaiseException(exception)
}
