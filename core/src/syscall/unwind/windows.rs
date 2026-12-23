//! Dispatch for the panic unwind path on Windows. On `windows-msvc` Rust
//! panics raise a C++-style SEH exception through `_CxxThrowException`,
//! which ends in `RaiseException`; on `windows-gnu` the Itanium
//! `_Unwind_RaiseException` from libgcc is used — the same entry as unix.
//! Neither is a syscall, but they ride the same bypass/reentrant bookkeeping
//! as the syscall facade layer. Hand-written mirror of `unwind::unix`: the
//! `impl_*` macros assume syscall semantics (return values, `SyscallState`
//! transitions), so each chain (`Facade -> Raw`) is spelled out here.

#![allow(non_snake_case, clippy::used_underscore_items)]

use std::sync::LazyLock;

use crate::common::constants::{self, SyscallName};

/// `RaiseException` kernel32 entry point. `lparguments` is an opaque
/// `EXCEPTION_ARGUMENTS` array; it is only forwarded, never inspected.
trait RaiseExceptionSyscall {
    fn RaiseException(
        &self,
        dwexceptioncode: u32,
        dwexceptionflags: u32,
        nnumberofarguments: u32,
        lparguments: *const usize,
    );
}

#[repr(C)]
#[derive(Debug, Default)]
struct RaiseExceptionFacade<I: RaiseExceptionSyscall> {
    inner: I,
}

impl<I: RaiseExceptionSyscall> RaiseExceptionSyscall for RaiseExceptionFacade<I> {
    fn RaiseException(
        &self,
        dwexceptioncode: u32,
        dwexceptionflags: u32,
        nnumberofarguments: u32,
        lparguments: *const usize,
    ) {
        if crate::syscall::is_bypass() || crate::syscall::is_reentrant() {
            self.inner.RaiseException(
                dwexceptioncode,
                dwexceptionflags,
                nnumberofarguments,
                lparguments,
            );
            return;
        }
        let _guard = crate::syscall::ReentrantGuard::new();
        let syscall_name = SyscallName::RaiseException;
        crate::info!("enter syscall {}", syscall_name);
        // No `SyscallState::Executing` transition and no exit path: the
        // exception dispatcher never returns here — execution resumes at
        // the SEH landing pad and this frame is destroyed during the
        // unwind. The coroutine is still `Running` user code after
        // `catch_unwind`, so marking it `Executing` would strand it in the
        // syscall table.
        self.inner.RaiseException(
            dwexceptioncode,
            dwexceptionflags,
            nnumberofarguments,
            lparguments,
        );
    }
}

#[repr(C)]
#[derive(Debug, Copy, Clone, Default)]
struct RawRaiseException;

impl RaiseExceptionSyscall for RawRaiseException {
    fn RaiseException(
        &self,
        dwexceptioncode: u32,
        dwexceptionflags: u32,
        nnumberofarguments: u32,
        lparguments: *const usize,
    ) {
        // Invoke the original entry point resolved once in
        // `constants::windows` — the minhook trampoline registered by
        // open-coroutine-hook, or the direct kernel32 import when unhooked.
        unsafe {
            (*constants::windows::RaiseException)(
                dwexceptioncode,
                dwexceptionflags,
                nnumberofarguments,
                lparguments,
            );
        }
    }
}

static RAISE_EXCEPTION_CHAIN: LazyLock<RaiseExceptionFacade<RawRaiseException>> =
    LazyLock::new(Default::default);

/// Dispatch entry point interposed by `open-coroutine-hook`; mirrors the
/// `impl_syscall!` two-name arm (`Facade -> Raw`).
pub fn RaiseException(
    dwexceptioncode: u32,
    dwexceptionflags: u32,
    nnumberofarguments: u32,
    lparguments: *const usize,
) {
    RAISE_EXCEPTION_CHAIN.RaiseException(
        dwexceptioncode,
        dwexceptionflags,
        nnumberofarguments,
        lparguments,
    );
}

/// Itanium C++ ABI unwinder entry — `panic = "unwind"` on `windows-gnu`
/// (libgcc's `_Unwind_RaiseException`, the same symbol unix interposes).
/// `exception` is an opaque `_Unwind_Exception *`; `_Unwind_Reason_Code` is
/// ABI-compatible with `c_int` and is only forwarded, never inspected.
#[cfg(target_env = "gnu")]
mod gnu {
    use core::ffi::{c_int, c_void};

    use crate::common::constants::{self, SyscallName};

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
            // success the unwinder never returns here — it installs the
            // landing pad context and this frame is destroyed during phase
            // 2. The coroutine is still `Running` user code after
            // `catch_unwind`, so marking it `Executing` would strand it in
            // the syscall table.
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
            // `constants::windows` — the minhook trampoline registered by
            // open-coroutine-hook, `GetProcAddress` on the libgcc module,
            // then the direct link when no hook is installed.
            unsafe { (*constants::windows::_Unwind_RaiseException)(exception) }
        }
    }

    static CHAIN: std::sync::LazyLock<UnwindRaiseExceptionFacade<RawUnwindRaiseException>> =
        std::sync::LazyLock::new(Default::default);

    /// Dispatch entry point interposed by `open-coroutine-hook`; mirrors the
    /// `impl_syscall!` two-name arm (`Facade -> Raw`).
    #[must_use]
    pub extern "C-unwind" fn _Unwind_RaiseException(exception: *mut c_void) -> c_int {
        CHAIN._Unwind_RaiseException(exception)
    }
}

#[cfg(target_env = "gnu")]
pub use gnu::*;
