# RFC 0008: Coroutine Cancellation — Upper-Layer Cancel-Signal Adaptation

- Status: draft / design
- Audience: implementation agents and reviewers
- Scope: upper-layer adaptation to `signal::Signal::Cancel` in
  `core/src/coroutine/` (`mod.rs`, `suspender.rs`, `erasure.rs`,
  `korosensei.rs`), `core/src/scheduler.rs`, `core/src/co_pool/mod.rs`,
  and the new post-return assembly primitive this adaptation depends on.
- Related: RFC 0001 (signal module — transport only, already complete),
  BUGS.md B1 (Windows arbitrary-point hijack), B11/B13 (signal-context
  stack switch), B27 (type-erased preemption/cancel), B28 (handler
  registration race)

## 1. Background and scope

RFC 0001 extracted the cross-platform thread-interruption transport into
`core/src/signal/`. That module is complete: it provides `Signal::Cancel`,
`register_handler`, `send_to_thread`, `current_thread_id`,
`unblock_signal`, and the Unix/Windows backends. Cancellation transport is
not part of this RFC and is not expected to change here.

What is missing is the upper layer's adaptation to `Signal::Cancel`:
turning a delivered cancel request into a safe, deterministic coroutine
cancellation. The tree currently contains provisional wiring:
`Coroutine::resume_inner` registers `suspender::on_cancel` for
`Signal::Cancel`; `suspender::on_cancel` unblocks the signal and calls
`erasure::cancel_current()` -> `Suspender::cancel_with()` -> the
corosensei stack switch directly from signal/hijack context;
`CoroutinePool::try_cancel_task` resolves the target thread through
`Scheduler::get_scheduling_thread` and sends `Signal::Cancel`, with
`CANCEL_TASKS`/`CANCEL_COROUTINES` as the pending fallback. That wiring is
the starting point, not the accepted final design.

This RFC defines the upper-layer cancellation contract and the assembly
primitive it depends on.

## 2. Goals

- Deliver an asynchronous cancel request (`Signal::Cancel`) to a running
  coroutine without performing a stack switch inside the signal handler or
  the Windows thread-hijack callback.
- Ensure the running coroutine can still cancel itself and be canceled
  deterministically, ending in `CoroutineState::Canceled`.
- Keep the signal module free of scheduling and coroutine policy.
- Provide a reusable post-return assembly primitive that runs a method
  **after** a function returns, then continues at the original function's
  return point when that method returns normally.
- Preserve existing public cancellation semantics: cancellation of
  running coroutines, pending cancellation of not-yet-running coroutines
  (`CANCEL_TASKS`/`CANCEL_COROUTINES`), cancel yield value handling, and
  listener/state notifications.

## 3. Non-goals

- Changing `signal` module transport details (RFC 0001).
- Changing `CANCEL_TASKS`/`CANCEL_COROUTINES` queue semantics.
- Implementing `CancelIoEx` or other IOCP operation cancellation.
- Removing the arbitrary-point Windows hijack risk documented in BUGS.md
  B1; this RFC reduces what happens inside the hijack callback, not the
  hijack itself.

## 4. Required assembly primitive: post-return method

### 4.1 Why a scope guard is not enough

Rust's RAII/scope guard (`Drop`) can only run **before** a function
returns, while the callee frame, temporaries, and borrows are still live.
The cancel adaptation needs a method that runs **after** the guarded
function has returned:

```text
target function F
  -> F returns normally (all of F's destructors/cleanup already ran,
     return value produced, callee frame gone)
  -> after-return trampoline saves caller-visible return state
  -> method M runs
  -> if M returns normally: restore return state and jump to F's
     original return address (the caller's return point), continuing
     execution exactly as if F had returned directly
```

This is a return-address trampoline, not a `Drop` guard. The original
return point still executes after `M`; `M` is an injected post-return
step, not a replacement for the caller's continuation.

### 4.2 Contract

- **Attachment:** a function invocation can be wrapped/armed so that a
  chosen method `M` runs exactly once after the target returns normally.
- **Value/ABI preservation:** when `M` returns normally, the target's
  return values and caller-visible state must be identical to a direct
  return. At minimum preserve per-ABI return registers (x86_64 SysV:
  `RAX`/`RDX`, `XMM0`/`XMM1`, including vector upper lanes where
  applicable; Windows x64: same plus its ABI requirements; aarch64:
  `X0`/`X1`, `V0`-`V3`/`D0`-`D7`), stack alignment, callee-saved state,
  flags, floating-point control state, and the red zone on x86_64 SysV.
- **Stack discipline:** the trampoline frame lives on the executing
  coroutine's stack so coroutine stack switching/yielding keeps it owned
  by that coroutine. Nested post-return methods must chain correctly
  (LIFO); no heap allocation or shared TLS state that a signal handler
  could corrupt is required on the steady path.
- **No executable-memory requirement (preferred):** use a static naked
  assembly stub per architecture plus per-invocation frame data rather
  than allocating W^X memory at runtime.
- **Normal Rust context for `M`:** `M` runs with a normal stack frame and
  ABI alignment, so it may call Rust code, perform coroutine yields, or
  call cancellation logic. In particular, a signal handler must not be
  the context that performs the stack switch.
- **Suspend/cancel in `M`:** if `M` suspends the coroutine (e.g. yields
  the cancel value), the coroutine stack retains the trampoline frame.
  If the coroutine is resumed later, `M` can return and execution
  continues at the target's original return point with return state
  restored. If the coroutine is dropped as canceled, the trampoline frame
  is reclaimed with the coroutine stack and the original return point is
  never reached.
- **Unwind/panic:** define behavior when the target unwinds instead of
  returning normally (the post-return path is skipped; existing `Drop`
  cleanup runs) and when `M` panics (unwinder must traverse/skip the
  trampoline). Emit unwind metadata as required by the platform: DWARF
  `.eh_frame`/CFI on Unix and SEH unwind info on Windows, including the
  Windows x64 shadow-space rule.
- **Signal/preemption safety:** monitor preemption (`Signal::Preempt`) and
  cancellation (`Signal::Cancel`) may arrive while the trampoline or `M`
  is executing. The primitive must leave enough state atomic/consistent
  that an arriving handler can inspect the thread/coroutine without
  corrupting the trampoline frame.

### 4.3 Platform coverage

Primary targets are Unix x86_64/aarch64 and Windows x86_64/x86 (matching
`signal/windows.rs`'s existing `preempt_asm` coverage). Other Unix
architectures already supported by the workspace (`x86`, `arm`,
`riscv32/riscv64`, `loongarch64`) need either their own backend or an
explicit compile-time/feature fallback decision.

### 4.4 Module layout (proposed)

```text
core/src/coroutine/after_return/
    mod.rs       // safe Rust API + contract docs
    unix.rs      // naked stubs + return-state save/restore
    windows.rs   // naked stubs + SEH unwind info
```

The exact API shape (wrapper around a call vs arming a return address) is
still open; see §7. It must expose a safe abstraction over the unsafe ABI
stub.

## 5. Upper-layer cancel adaptation

### 5.1 Division of responsibility

- `signal` (RFC 0001): delivers a registered handler on the target
  thread via Unix `SIGVTALRM` or the Windows hijack transport; returns
  `false` if `Signal::Cancel` is not registered.
- Post-return assembly (§4): attaches a method to a function return and
  preserves the original return point/ABI.
- Upper layers (this RFC): own pending-cancel state, coroutine identity
  validation, cancellation-point/arming policy, coroutine suspension with
  the cancel yield value, state transitions, listeners, scheduler and
  coroutine-pool bookkeeping.

### 5.2 Required handler behavior

The `Signal::Cancel` handler must stay minimal and async-signal-safe on
Unix (and safe inside the Windows hijack callback):

- record a pending cancel request against the currently running coroutine
  identity (id-checked so a stale signal cannot cancel a different
  coroutine after thread/coroutine reuse);
- do not allocate, lock, mutate Rust collections/TLS destructors, or
  switch coroutine stacks from the handler;
- leave the actual cancellation to upper-layer cancellation logic
  executed in normal Rust context after the guarded function returns via
  the post-return method;
- repeated cancel deliveries for the same pending coroutine coalesce;
  a cancel that arrives after the coroutine has already completed or
  switched out is discarded.

### 5.3 Pending state, arming, and delivery

- `Coroutine::resume_inner` continues to publish the running coroutine
  handle and register the cancel handler; it also owns the lifetime of
  any armed post-return cancellation check.
- When the post-return method runs, it checks the pending request for the
  current coroutine. If pending, the upper layer cancels the coroutine
  through the type-erased path (`erasure::cancel_erased` /
  `Suspender::cancel_with`) in normal context, consuming the configured
  `cancel_yield` value and transitioning `Running -> Canceled`. If no
  cancel is pending, the method returns and the original return point
  continues with the target's return state intact.
- Cancellation of not-yet-running coroutines remains queued in
  `CANCEL_COROUTINES`; cancellation of not-yet-started tasks remains
  queued in `CANCEL_TASKS`. `CoroutinePool::try_cancel_task` keeps the
  `RUNNING_TASKS -> Scheduler::get_scheduling_thread -> signal::
  send_to_thread(Cancel)` path, falling back to `CANCEL_COROUTINES` when
  no scheduling thread exists.
- `set_cancel_yield` / `cancel_yield` semantics remain: a coroutine that
  has no cancel yield value cannot be canceled externally (or must have
  an explicitly defined fallback; see §7).

### 5.4 State and bookkeeping invariants

- A coroutine ends cancellation with `CoroutineState::Canceled`; the
  canceled yield value is dropped and never observed by the resumer.
- Scheduler removes `RUNNING_COROUTINES` and drops the canceled coroutine;
  pool removes `RUNNING_TASKS` and completes/cleans task results as today.
- Listeners receive the same state transitions (`on_cancel` listener
  notification via `Coroutine::change_state`).
- Preemption `Signal::Preempt` and cancellation `Signal::Cancel` may race:
  cancellation must take precedence over a pending preemption, and a
  preempt handler must not switch away from a coroutine with a pending
  cancel in a way that loses the cancel request.

## 6. Implementation and verification plan

1. Implement and unit-test the post-return assembly primitive (§4) in
   isolation: normal returns of integer/pointer/float/aggregate values,
   stack alignment, red-zone/register preservation, nested hooks,
   panic/unwind, and a method that yields/suspends the coroutine.
2. Adapt the cancel handler and upper layers to the pending-flag +
   post-return delivery model (§5); replace direct stack switching inside
   `suspender::on_cancel`/hijack callback.
3. Wire arming at the chosen cancellation boundaries and cover them in
   tests.
4. Required verification:
   - direct running-coroutine cancellation under both
     `preemptive` and non-`preemptive` builds (remove the current
     `#[cfg(not(feature = "preemptive"))]` exclusion of
     `coroutine_cancel`);
   - `CoroutinePool::try_cancel_task` on a running task and queued-task
     fallback;
   - self-cancel via `Suspender::cancel_with`, listener notifications and
     `Canceled` state;
   - repeated/stale cancel, coroutine id reuse on the same thread,
     cancel-vs-preempt race;
   - Unix and Windows debug/release matrices, including `iocp,ci` and
     `iocp,preemptive,ci`.
   - `cargo +nightly fmt --all -- --check`,
     `cargo +nightly clippy --all --all-features -- -D warnings`.

## 7. Open questions

1. **Arming boundary:** which function returns carry the post-return
   cancel check? Options include coroutine entry/suspend paths, hooked
   syscall dispatch boundaries, or an explicit cancellation-point
   primitive. This decides whether a coroutine stuck in a leaf loop is
   cancelable only at its next return boundary or can be canceled by
   another mechanism.
2. **How the handler reaches the arming point:** pre-arm the post-return
   hook before running (and have the handler only set pending), or use
   the handler's saved `ucontext`/hijack context to arrange the
   post-return step. The former avoids inspecting arbitrary interrupted
   stacks but limits cancellation to armed boundaries.
3. **Post-return API shape:** call-site wrapper vs return-address
   replacement; stack-resident frame vs TLS chain; impact on async signal
   handlers firing between arming and return.
4. **Missing cancel yield value:** behavior when `set_cancel_yield` was
   never called for a running coroutine (defer until yield, abort, or
   keep current no-op behavior).
5. **Cross-arch ABI details:** exact return-register/vector/PAC/BTI/
   red-zone/shadow-space/unwind metadata rules for every supported
   target; which architectures are compile-gated vs unsupported.
