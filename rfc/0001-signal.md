---
title: Signal Module Plan
date: 2026-12-20 00:00:00
author: loongs-zhang
---

# Signal Module Plan

## Background

`CoroutinePool::try_cancel_task` can cancel a task that is already running only on Unix: it sends `SIGVTALRM` to the
scheduling thread, and the `SIGVTALRM` handler calls `Suspender::cancel`. On Windows the branch is still a
`todo windows support`, so a running task can only be marked for cancellation and takes effect the next time the
coroutine is scheduled.

The `monitor` module already contains the missing piece: a platform-specific way to interrupt a thread that is executing
a coroutine.

- Unix: `monitor/unix.rs` installs a `SIGURG` handler and sends `pthread_kill(SIGURG)`.
- Windows: `monitor/windows.rs` uses `SuspendThread`, rewrites `RIP`/`RSP`, and enters `preempt_asm`, which calls a
  function on the target thread.

The plan is to extract this transport into a standalone `signal` module. `monitor` keeps its preemption policy, and
`try_cancel_task` reuses the same transport for cancellation.

## Goals

- Provide one cross-platform way to interrupt a thread running a coroutine.
- Keep platform handlers platform-specific, including their native parameters.
- Keep the `signal` module free of scheduling/coroutine policy.
- Let `monitor` and cancellation share the transport without exposing platform details.
- Make adding a new logical signal a local change: a new `Signal` variant plus its platform mapping, without adding a
  new `install_*`/`send_*` method.

## Non-goals

- Replacing `trap_handler`; it can adopt the same pattern later, but is out of scope here.
- Changing the cancellation queue semantics (`CANCEL_TASKS`/`CANCEL_COROUTINES`).
- Implementing `CancelIoEx` or other IOCP cancellation work.
- Supporting running-task cancellation on Windows in this iteration: `CoroutinePool::try_cancel_task` keeps its
  Unix branch and Windows TODO, and the Windows signal backend currently carries only `Preempt`.
- Removing the inherent risk of hijacking a thread at an arbitrary point on Windows (see BUGS.md B1).

## Module Layout

```text
core/src/signal/
    mod.rs      // Signal, Handler, register_handler/send_to_thread/current_thread_id/unblock_signal
    unix.rs     // sigaction + pthread_kill + pthread_sigmask
    windows.rs  // SuspendThread + context rewrite + preempt_asm
```

The module is always compiled and does not depend on `feature = "korosensei"` or `feature = "preemptive"`.
The crate does not use `nix`: the Unix backend calls `libc` directly (`sigaction`, `pthread_kill`, `pthread_sigmask`,
`pthread_self`), and the `korosensei` trap handler installs its `SIGBUS`/`SIGSEGV` handler with `libc::sigaction`.

## Public Surface

```rust,ignore
// signal/mod.rs
const PREEMPT_SIGNAL: i32 = 23;
const CANCEL_SIGNAL: i32 = 26;

#[repr(i32)]
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(crate) enum Signal {
    Preempt = PREEMPT_SIGNAL,
    Cancel = CANCEL_SIGNAL,
}

#[cfg(unix)]
pub(crate) type Handler =
    extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut std::ffi::c_void);

#[cfg(windows)]
pub(crate) type Handler = extern "C" fn(std::ffi::c_int);

pub(crate) fn register_handler(signal: Signal, handler: Handler) -> std::io::Result<()>;

pub(crate) fn send_to_thread(thread: usize, signal: Signal) -> bool;

pub(crate) fn current_thread_id() -> usize;

#[cfg(unix)]
pub(crate) fn unblock_signal(signal: Signal) -> std::io::Result<()>;
```

The `Signal` enum is shared by all platforms. Its discriminants are our own constants matching Unix signal numbers
and chosen not to collide with Windows CRT signals; each platform backend maps the variant to its native delivery
mechanism.

`Handler` must remain platform-specific. Flattening it to `extern "C" fn()` would discard `signum`, `siginfo`, and
`ucontext` on Unix. On Windows the handler matches the CRT signal handler signature (`void (__cdecl *)(int)`);
the hijack passes the enum's signal number as `signum`.

`register_handler` is the only registration API. It is idempotent and stores the callback for the given `Signal`. `send_to_thread` returns
`false` if the signal has not been installed; on Unix this prevents an unhandled `SIGVTALRM` from terminating the
process.

## Platform Implementation

### Unix

`register_handler` maps the `Signal` variant to its native Unix signal and installs the caller's handler with
`libc::sigaction`, `SA_SIGINFO | SA_RESTART`, and a mask containing that signal. The handler receives the full native
arguments.

`send_to_thread` checks that the signal is registered and calls `libc::pthread_kill(thread, signal.into())`.
`From<Signal> for libc::c_int` maps each variant to its native Unix signal, and
`TryFrom<libc::c_int> for Signal` maps native signals back to variants. On Windows the same conversions map to the
enum's own signal numbers.

`unblock_signal` clears the signal from the calling thread's mask with `libc::pthread_sigmask(SIG_UNBLOCK, ...)`.
Handlers call it before suspending/cancelling so the same signal can re-enter the handler while the current one is
suspended.

Initial mapping:

| `Signal` | OS signal  | Handler policy |
|----------|------------|----------------|
| `Preempt` | `SIGURG`   | monitor preemption |
| `Cancel`  | `SIGVTALRM` | `Suspender::cancel` |

### Windows

There is no OS signal to install. `register_handler` stores the caller's `Handler` in the slot for that `Signal`. `send_to_thread` opens
the target thread, suspends it, rewrites its context so `preempt_asm` calls the registered handler, and resumes it.

`preempt_asm` stays in `signal/windows.rs`: it is transport, not policy. The handler it calls is selected by the
`Signal` slot. Both `Preempt` and `Cancel` have handler slots in this iteration, but only `Preempt` is wired into
monitor preemption; Windows running-task cancellation remains deferred.

## Business Integration

The dependency direction is `monitor -> signal`: `monitor` calls `signal::register_handler` and `signal::send_to_thread` directly.
`signal` never depends on `monitor`, `scheduler`, or `coroutine`.

### Monitor

The preemption policy stays in `monitor`:

- `monitor/unix.rs` defines `on_preempt(signum, siginfo, context)`: skip coroutines that are not in `Running` state,
  unmask `SIGURG`, and suspend the current suspender.
- `monitor/windows.rs` defines `on_preempt(signum)`: keep the two-level preemption behavior, skip non-`Running`
  coroutines, and suspend the current suspender.

`Monitor::start` calls `signal::register_handler(Signal::Preempt, platform::on_preempt)?`; `platform::on_preempt` is monitor's
own platform submodule, not part of `signal`. The monitor thread calls `signal::send_to_thread(thread, Signal::Preempt)`.

### Cancellation

The cancellation policy stays with the suspender:

- `suspender.rs` defines a Unix `on_cancel` that unmasks `SIGVTALRM` and cancels the current suspender.
- `Coroutine::resume_with` calls `signal::register_handler(Signal::Cancel, suspender::on_cancel)` instead of the old
  `setup_sigvtalrm_handler`.
- `CoroutinePool::try_cancel_task` calls `signal::send_to_thread(thread, Signal::Cancel)` on Unix. The Windows branch remains
  `todo windows support`; running-task cancellation on Windows is deferred to a later change.

`Scheduler::RUNNING_COROUTINES` stores `signal::current_thread_id()` on both platforms. This also fixes the current
Windows bug where the map stores the `GetCurrentThread()` pseudo-handle (`-2`) instead of a usable thread id.
`Scheduler::get_scheduling_thread` returns `Option<usize>`.

## Migration Steps

1. Add `core/src/signal/` with `Signal`, platform `Handler`, `register_handler`, `send_to_thread`, and
   `current_thread_id`.
2. Move the Unix `SIGURG` handler and `pthread_kill` logic, and the Windows `SuspendThread`/`preempt_asm` logic, out of
   `monitor` into `signal`. Keep the monitor policy in monitor platform handlers.
3. Switch `monitor` to `signal::register_handler`/`signal::send_to_thread`; delete the old `monitor::platform::install`,
   `preempt`, and `current_thread_id`.
4. Move the `SIGVTALRM` handler to the suspender side, register it through `signal::register_handler`, and delete
   `Coroutine::setup_sigvtalrm_handler`.
5. Switch `Scheduler::RUNNING_COROUTINES` to `signal::current_thread_id()` on both platforms, and switch Unix
   `CoroutinePool::try_cancel_task` to `signal::send_to_thread`; keep the Windows cancellation TODO.
6. Add tests and update documentation.

## Verification

Windows running-cancellation tests are deferred with the Windows cancellation implementation.

Required checks:

- `cargo +nightly fmt --all -- --check`
- `cargo +nightly clippy --all --all-features -- -D warnings`
- `open-coroutine-core` with `preemptive,ci` (debug and release)
- Windows `open-coroutine-core` with `iocp,ci` (no preemptive) and `iocp,preemptive,ci`
- Unix cancellation and monitor preemption tests, including the existing `coroutine_preemptive` test

## Risks

- Windows cancellation inherits the arbitrary-point hijack risk documented in BUGS.md B1. Direct forced cancellation
  matches Unix `SIGVTALRM` semantics; better hook coverage reduces the probability of landing inside non-reentrant
  state.
- Unix handlers run in signal context and must remain async-signal-safe. The existing constraints on TLS access and
  allocations still apply.
- `send_to_thread` must never deliver an uninstalled signal on Unix, or the default disposition can terminate the process.
