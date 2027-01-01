//! Unix dispatch for the unwind/backtrace entry points. All of them use
//! `impl_unpreemptive_syscall!` (`Facade -> Raw`): bypass, reentrant guard,
//! `SyscallState` transitions and enter/exit logging apply like any other
//! syscall facade entry.

#![allow(non_snake_case, clippy::used_underscore_items)]

use core::ffi::{c_int, c_void};

impl_unpreemptive_syscall!(
    UnwindRaiseExceptionSyscall,
    UnwindRaiseExceptionSyscallFacade -> RawUnwindRaiseExceptionSyscall
    impl_facade!(UnwindRaiseExceptionSyscallFacade),
    impl_raw!(RawUnwindRaiseExceptionSyscall),
    _Unwind_RaiseException(exception: *mut c_void) -> c_int
);

#[cfg(unix)]
impl_unpreemptive_syscall!(
    UnwindBacktraceSyscall,
    UnwindBacktraceSyscallFacade -> RawUnwindBacktraceSyscall
    impl_facade!(UnwindBacktraceSyscallFacade),
    impl_raw!(RawUnwindBacktraceSyscall),
    _Unwind_Backtrace(
        trace: extern "C" fn(*mut c_void, *mut c_void) -> c_int,
        trace_argument: *mut c_void,
    ) -> c_int
);

#[cfg(all(
    unix,
    not(any(
        all(target_os = "android", target_arch = "arm"),
        all(target_os = "freebsd", target_arch = "arm"),
        all(target_os = "linux", target_arch = "arm"),
        all(target_os = "horizon", target_arch = "arm"),
        all(target_os = "rtems", target_arch = "arm"),
        all(target_os = "vita", target_arch = "arm"),
        all(target_os = "nuttx", target_arch = "arm"),
    ))
))]
impl_unpreemptive_syscall!(
    UnwindGetIpSyscall,
    UnwindGetIpSyscallFacade -> RawUnwindGetIpSyscall
    impl_facade!(UnwindGetIpSyscallFacade),
    impl_raw!(RawUnwindGetIpSyscall),
    _Unwind_GetIP(ctx: *mut c_void) -> usize
);

#[cfg(all(
    unix,
    not(any(
        all(target_os = "android", target_arch = "arm"),
        all(target_os = "freebsd", target_arch = "arm"),
        all(target_os = "linux", target_arch = "arm"),
        all(target_os = "horizon", target_arch = "arm"),
        all(target_os = "rtems", target_arch = "arm"),
        all(target_os = "vita", target_arch = "arm"),
        all(target_os = "nuttx", target_arch = "arm"),
    )),
    not(all(target_os = "linux", target_arch = "s390x"))
))]
impl_unpreemptive_syscall!(
    UnwindGetCfaSyscall,
    UnwindGetCfaSyscallFacade -> RawUnwindGetCfaSyscall
    impl_facade!(UnwindGetCfaSyscallFacade),
    impl_raw!(RawUnwindGetCfaSyscall),
    _Unwind_GetCFA(ctx: *mut c_void) -> usize
);

#[cfg(all(unix, target_os = "linux", target_arch = "s390x"))]
impl_unpreemptive_syscall!(
    UnwindGetGrSyscall,
    UnwindGetGrSyscallFacade -> RawUnwindGetGrSyscall
    impl_facade!(UnwindGetGrSyscallFacade),
    impl_raw!(RawUnwindGetGrSyscall),
    _Unwind_GetGR(ctx: *mut c_void, index: c_int) -> usize
);

#[cfg(all(
    unix,
    not(any(
        all(target_os = "android", target_arch = "arm"),
        all(target_os = "freebsd", target_arch = "arm"),
        all(target_os = "linux", target_arch = "arm"),
        all(target_os = "horizon", target_arch = "arm"),
        all(target_os = "rtems", target_arch = "arm"),
        all(target_os = "vita", target_arch = "arm"),
        all(target_os = "nuttx", target_arch = "arm"),
    ))
))]
impl_unpreemptive_syscall!(
    UnwindFindEnclosingFunctionSyscall,
    UnwindFindEnclosingFunctionSyscallFacade -> RawUnwindFindEnclosingFunctionSyscall
    impl_facade!(UnwindFindEnclosingFunctionSyscallFacade),
    impl_raw!(RawUnwindFindEnclosingFunctionSyscall),
    _Unwind_FindEnclosingFunction(pc: *mut c_void) -> *mut c_void
);

#[cfg(all(
    unix,
    any(
        all(target_os = "android", target_arch = "arm"),
        all(target_os = "freebsd", target_arch = "arm"),
        all(target_os = "linux", target_arch = "arm"),
        all(target_os = "horizon", target_arch = "arm"),
        all(target_os = "rtems", target_arch = "arm"),
        all(target_os = "vita", target_arch = "arm"),
        all(target_os = "nuttx", target_arch = "arm"),
    )
))]
impl_unpreemptive_syscall!(
    UnwindVrsGetSyscall,
    UnwindVrsGetSyscallFacade -> RawUnwindVrsGetSyscall
    impl_facade!(UnwindVrsGetSyscallFacade),
    impl_raw!(RawUnwindVrsGetSyscall),
    _Unwind_VRS_Get(
        ctx: *mut c_void,
        klass: c_int,
        word: libc::c_uint,
        repr: c_int,
        data: *mut c_void,
    ) -> c_int
);
