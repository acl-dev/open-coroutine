# RFC 0004: Unified completion_io Layer, Operator Contract, and Conformance Tests

- Status: draft / design
- Audience: implementation agents and reviewers
- Scope: `core/src/io/operator`, the `completion_io` layer of the syscall chain,
  adjacent `EventLoop`/syscall-facade wiring, and operator tests

## 1. Goal and Scope

For each hooked syscall, OC's dispatch chain is:

```text
Facade -> completion_io -> Nio -> Raw
```

Some syscalls omit `completion_io` and use `Facade -> Nio -> Raw` or
`Facade -> Raw`.

This RFC defines the `completion_io` layer and the `Operator` service behind
it:

- one platform-neutral synchronous contract and completion model;
- operation-instance, control-block, and buffer-lifetime ownership;
- one completion-processing path in `EventLoop`;
- a shared conformance suite instead of duplicated per-platform tests;
- private platform backends hidden behind the common contract.

It does not merge the Linux and Windows completion engines into one
implementation.

### Non-goals

- Do not expose platform engine names in the syscall chain, `Operator`
  contract, `EventLoop` integration, or shared tests.
- Do not add an async runtime or external driver dependency.
- Do not introduce async/await, futures, wakers, or callback-driven completion.
- Do not introduce an owned user-buffer API. Syscall hooks borrow caller memory.
- Do not change the public C syscall ABI or syscall return semantics.
- Do not bypass the `constants::unix` / `constants::windows` trampolines for
  hooked functions; see `AGENTS.md`.
- Do not require Linux-only operations from the Windows backend. Unsupported
  operations return `Unsupported` and the chain falls through to `Nio`/`Raw`.

## 2. Target Architecture

```text
Caller / interposed syscall entry (C ABI, hook DLL or core)
        |
        v
+-------------------------------------------------------------+
| Syscall layer (OC's core public boundary)                   |
|                                                             |
|   Per-syscall chain composition                             |
|                                                             |
|   +---------+     +---------------+     +-----+     +-----+ |
|   | Facade  | --> | completion_io | --> | Nio | --> | Raw | |
|   +---------+     +---------------+     +-----+     +-----+ |
|   bypass guard     submits/cancels       nonblocking original|
|   ReentrantGuard   via EventLoop         + selector  syscall |
|   coroutine state                        fallback    pointers|
|   logging, errno                                             |
+---------------+---------------------------------------------+
                | submit / cancel through EventLoop
                v
+-------------------------------------------------------------+
| EventLoop (single owner of the Operator)                     |
|  - owns Operator and completion/timer state                  |
|  - maps OpToken to waiter/coroutine identity                 |
|  - only caller of Operator::select                           |
|  - processes completions, then resumes waiters               |
+-------------------------------+-----------------------------+
                                |
                                v
+-------------------------------------------------------------+
| Operator                                                     |
|  Completion { token, result }                                |
|  Request / operation semantics                               |
|  submit / select / cancel / drop / attach                    |
|  OpSlot lifecycle and stable kernel control blocks           |
|  Platform completion engine (private implementation)         |
|    Linux engine / Windows engine selected at compile time    |
+-------------------------------------------------------------+
```

Architecture boundaries:

1. `Facade`, `completion_io`, `Nio`, and `Raw` are links in each syscall's
   chain; `completion_io` is not a top-level API or backend name.
2. `completion_io` submits and cancels operations. `Nio` and `Raw` remain below
   it and are used when the operation is unsupported, non-blocking, or cannot
   be submitted safely.
3. `EventLoop` owns one `Operator` and is the only caller of `select`.
   `completion_io` never reaches into a backend; it submits/cancels through the
   owning `EventLoop`. `Facade`, `Nio`, `Raw`, and unrelated syscalls never call
   `Operator` directly.
4. `Operator` is single-owner and not shared or called concurrently from
   arbitrary threads. Completion or cancellation work originating elsewhere is
   queued to the owning EventLoop.
5. A `select` call must release all backend borrows and locks before returning.
   Waiters are resumed only after completion processing, because a resumed
   coroutine may immediately submit or cancel another operation.
6. Kernel-referenced storage lives at stable addresses inside an `OpSlot`.
   Waiter state and coroutine identity live outside the slot and are matched by
   an opaque token plus generation.
7. A handle is attached to at most one operator. Ownership is identified by an
   operator generation, not by a reusable raw handle address.

## 3. Operator Contract

The rules in this section are normative. Shared tests assert them.

### 3.1 Completion and token representation

```rust
pub(crate) struct Completion {
    pub token: u64,
    pub result: i64,
}

pub(crate) struct SelectResult {
    pub completions: Vec<Completion>,
    pub remaining: Option<Duration>,
}
```

- `result >= 0` is the syscall success value: a byte count, a new
  descriptor/socket for accept, or `0` for zero-result operations such as
  `connect`, `shutdown`, `fsync`, and `close`.
- `result < 0` is a failure encoded as a negative platform error code:
  `-errno` on Unix and `-WSA error` on Windows. Common helpers expose
  `is_ok`/`error_code`/`io_kind` so tests assert categories rather than
  platform numeric values.
- `select` returns owned completions and the remaining wait budget. It never
  exposes a backend queue, `Overlapped`, or a borrowed completion handle.
- `token` is allocated by the common operation layer. It encodes an operation
  slot and generation, is unique among in-flight operations, and is not a
  coroutine id, thread id, or name hash. A token may be reused only after the
  previous completion is harvested and the slot generation advances.
- The operation result belongs to the operation slot until harvested.
  Token-to-operation and token-to-waiter mapping are separate; a waiter is
  resolved only after the operation generation is validated.
- Platform result-width and handle conversions happen in the platform adapter.
  An unrepresentable result is an explicit backend error, never silent
  truncation.

### 3.2 Request and buffer description

`Request` describes semantic operations, not platform ABI structures:
`Accept`, `Recv`, `Send`, `Read`, `Write`, `Connect`, `Close`, `Shutdown`,
`Fsync`, and so on. Platform syscall wrappers translate native arguments into
these requests.

An operation's memory description has three parts:

- **Data ranges**: zero or more caller-owned read/write ranges (`iovec`,
  `WSABUF[]`, etc.). They are referenced, never copied for ownership.
- **Control block**: operation-specific kernel control structures copied into
  the stable `OpSlot`, with any embedded pointers rebased to stable addresses.
  The kernel may read these asynchronously for the whole operation lifetime.
- **Output parameters**: caller-owned destinations for transferred byte counts,
  flags, accept addresses, and similar results. The operation adapter writes
  them during post-processing before publishing the completion; the waiter is
  still suspended, so caller memory remains valid.

The operation adapter owns internal control storage but never takes ownership of
caller data. If an operation cannot be represented this way, it returns
`Unsupported` or is defined as an explicit platform extension; raw platform
structures do not enter the common contract.

Only operations actually used by OC's `completion_io` dispatch are required.
Unsupported operations are rejected before an operation slot is created.

### 3.3 Submission and completion invariants

1. **One user completion per accepted submit.** An accepted operation produces
   exactly one user-visible completion, including when it completes
   synchronously. On Windows, synchronous success must still be delivered
   through the completion queue (or an explicit synthetic completion that keeps
   the same contract); it must not return only through `submit`. Internal
   timeout, cancellation, and notification completions are consumed by the
   backend and never enter the user stream.
2. **No completion after failed submit.** "Accepted" includes an operation
   retained in an internal backlog that will complete later. If `submit` returns
   `Err`, the operation was not accepted: no completion may appear, waiter
   registration is removed, and no slot state remains. Side effects that cannot
   be rolled back must occur only after fallible steps, or the failure must be
   delivered as a completion rather than `Err`.
3. **Submit failure taxonomy.** Capability rejection (`Unsupported`, or
   `InvalidInput` for a handle class the backend cannot offload) happens before
   token/waiter creation so the chain can fall back to `Nio`. A genuine submit
   failure after in-flight state exists rolls back completely. Kernel-reported
   per-operation errors (for example an invalid descriptor reported as a
   completion) are completions, not submit failures.
4. **Token uniqueness.** Duplicate submission of an in-flight token is rejected.
   Late or duplicate completions with an old generation are discarded and must
   not wake any waiter.
5. **No callbacks into caller state.** Completions are reported only through
   `select`/`Completion`; the operator never invokes futures, wakers, or syscall
   callbacks.

### 3.4 `select`, `want`, and timeout

There are two distinct timeouts:

- `select(timeout, want)`'s timeout is a **wait budget for harvesting
  completions**. Expiring it never cancels or modifies an operation.
- A socket timeout (`SO_RCVTIMEO`/`SO_SNDTIMEO`) or other operation deadline is
  an **operation timeout**, owned by `completion_io`/`EventLoop` and handled by
  the cancellation/quiescence state machine in §3.6.

Semantics:

- **`want == 0` is a non-blocking drain.** Return immediately with all currently
  available user completions, even if there are none; timeout is not a reason to
  wait. `remaining` reports unused accounting budget for a caller that will wait
  elsewhere.
- **`want > 0` waits until at least `want` user completions are available or the
  deadline expires.** Internal bookkeeping completions do not count toward
  `want` and are not returned. A batch may contain fewer than `want` entries
  only when the deadline expires.
- `timeout == None` means no deadline. `remaining` is the unspent budget, with
  an expired deadline represented as zero; it is `None` for an unbounded wait.
- `select` must have released all internal borrows/locks before returning, so
  the same thread may immediately submit, cancel, or drop operations.
- `EventLoop::wait_just` uses the drain form: `select(Some(budget), 0)`, process
  completions, then wait for socket readiness with the remaining budget. It must
  use a bounded slice or equivalent wake mechanism so the earliest pending
  operation deadline/cancellation timer is serviced; it must not sleep past that
  deadline. Pending completions must not wait for a full selector slice.
- Standalone callers may use `want > 0` for batching, but EventLoop delivery uses
  the drain-plus-selector path so socket readiness and completions progress
  together.

### 3.5 Operation slots, state, and post-processing

Every accepted operation has an `OpSlot` at a stable address. It owns:

- all kernel-referenced control blocks and copied descriptors;
- token/generation and the operation adapter;
- lifecycle state and final result;
- platform bookkeeping needed to cancel or reclaim it.

The storage must not move while the kernel holds pointers into it: boxed or
non-moving slab allocation is required; a reallocating `Vec` is not. In
particular, stack-local timeout parameters, copied vector descriptors, and
submission metadata are not valid kernel pointers.

State is conceptually:

```text
Submitted --(final completion arrives)--> Completed --(harvested)--> Recycled
    |
    +-- CancelRequested / TimeoutRequested may be set while still in flight;
        the original operation's final completion is still required.
```

- A slot is not freed on timeout, cancellation request, or `drop` while the
  kernel may reference it. It is recycled only after the final completion is
  observed, or through the internal-leak policy in §3.7.
- Operation adapters perform completion post-processing before publishing the
  completion:
  - Windows accept queries final overlapped status, updates accept context
    (`SO_UPDATE_ACCEPT_CONTEXT`), writes address outputs, and closes/unregisters
    a failed pending socket before reporting the result.
  - Windows recv/send queries `WSAGetOverlappedResult` and writes byte
    count/flags before reporting, so failure is not mistaken for a zero-byte
    success.
  - Windows `WSAAccept` preserves any condition-callback semantics as part of
    the operation adapter, not a global hook.
  - Linux preserves negative errno results and filters only internal
    bookkeeping entries.
- The backend/operation adapter handles platform result normalization; the
  common layer and EventLoop never interpret platform-specific result types.

### 3.6 Cancellation, operation timeout, and quiescence

`cancel(token)` is a request, not a completion and not a way to reclaim an
operation. It may return `Unsupported` if the operation cannot be safely
cancelled in its current state.

When cancellation is supported:

- the original operation still produces its final completion, which may be a
  cancellation error (`ECANCELED`/`ERROR_OPERATION_ABORTED`) or its real result
  if completion won the race;
- cancellation creates no second user completion; internal cancellation
  completions are consumed by the backend;
- cancelling an operation that already has a final result returns a defined
  non-success (`NotFound`/`InvalidInput`/`AlreadyCompleted`) and leaves that
  result untouched;
- repeated cancellation requests are idempotent.

For a syscall-facing operation timeout (including socket timeouts and
coroutine cancellation aligned with RFC 0008):

1. Record `TimeoutRequested` (or equivalent cancellation reason) in the slot.
2. Request cancellation of the original operation. Do not wake the caller yet;
   the coroutine stays suspended and the EventLoop keeps harvesting.
3. Wait for the original operation's final completion, whether success,
   cancellation error, or another error. Internal cancellation/timeout entries
   are filtered.
4. If normal completion won before the deadline decision, return its real
   result. If timeout/cancellation won, discard the late result and wake the
   waiter with the timeout/cancellation error. Free the slot only after the
   final completion is consumed.

Therefore:

- A syscall may return **after** its nominal deadline: the deadline triggers
  cancellation; it does not permit return while the kernel can access caller
  memory.
- `completion_io` must not submit an operation with a finite deadline unless
  the backend can both request cancellation and observe its final completion.
  If that cannot be guaranteed, the operation falls back to `Nio` before
  submission.
- Windows uses `CancelIoEx`. `ERROR_NOT_FOUND` means no matching pending I/O
  was found (it may already have completed or been queued); it is not a
  completion and must not produce a synthetic second completion. Continue
  waiting for the original completion packet. Other cancellation failures do
  not permit early release.
- Linux uses asynchronous cancellation where supported. `-EALREADY`/`-ENOENT`
  mean no additional cancellation request was accepted, not that the operation
  is gone; wait for the original CQE. Internal sentinel entries are filtered.
- A non-blocking descriptor (`O_NONBLOCK`/`FIONBIO`) bypasses completion_io
  before slot creation so `Nio`/`Raw` return `EAGAIN`/`WSAEWOULDBLOCK`
  immediately without suspension.
- Coroutine cancellation under RFC 0008 must not reclaim a coroutine stack or
  resume it with a cancellation error while `completion_io` still has an
  operation holding pointers into that stack. It follows the same quiescence
  rule.

### 3.7 Drop policy

`drop` follows one policy:

1. non-blockingly reap already-completed entries;
2. request cancellation for remaining in-flight operations;
3. wait/reap with a bounded timeout;
4. for entries still kernel-referenced at timeout, warn and deliberately leak
   their internal backing memory rather than free it;
5. clear socket binding/registration state and close the platform completion
   handle/ring after quiescence or the safe-leak boundary.

Leaking an `OpSlot`/`OVERLAPPED` protects only internal memory; it cannot protect
a caller buffer or coroutine stack. Therefore `Operator::drop` does not make
caller memory safe. Runtime/EventLoop shutdown must not reclaim a suspended
coroutine's stack while a dropped operator may still have an operation pointing
into it; it must quiesce first or keep the stack alive. Leaked internal slots
must never be reclaimed later through handle or counter reuse.

### 3.8 Capabilities, initialization, and attachment

- **Fail-safe startup.** If the completion engine cannot be constructed or its
  required probe fails, completion_io is disabled for that EventLoop and
  requests use `Nio`/`Raw`. Initialization and lazy probing must not panic
  `EventLoops::init`.
- **Per-request capability.** Before creating a token/waiter, the layer can ask
  whether a semantic request is supported for this handle state. The answer
  covers operation kind, handle class, non-blocking state, ability to guarantee
  cancellation+completion for a deadline, and attach/file support. A capability
  rejection is clean fallback to `Nio`, not a failed submission.
- **Attachment.** Attachment is an optional backend capability:
  - Linux: no-op success.
  - Windows: bind and record ownership; duplicate attach to the same operator
    is idempotent; attaching a handle already bound to another operator returns
    `WouldBlock`.
  - Ownership records carry an operator generation/lifecycle identity and are
    removed on explicit close, failed submit/accept rollback, and operator drop.
    A raw port handle address is never the permanent owner identity.
- Syscall modules do not mutate backend registries directly; registration and
  cleanup go through the backend lifecycle API.

## 4. Platform Backends

Backends implement the contract above; these notes define platform-specific
requirements.

### 4.1 Linux engine

- Own ring construction and probe detection. Construction/probe failure is a
  capability-unavailable result, not an EventLoop panic.
- Map semantic requests to submission entries. Return `Unsupported` when the
  opcode is unavailable.
- Backlog entries are owned by value in a queue or operation slot; successful
  submissions are never leaked.
- Timeout parameters and all kernel-referenced descriptors live in the slot
  until final completion.
- Completion user_data identifies slot/generation. Reserved sentinel values for
  timeout, cancellation, and notification entries never enter the user stream.
- Cancellation is asynchronous and internal. `-EALREADY`/`-ENOENT` races still
  wait for the original CQE.
- Zero-copy/notification completions are consumed internally; one submitted
  operation yields exactly one user completion.
- Only operations used by OC's syscall dispatch belong in the common request
  model; unused platform-only methods are removed or kept as explicitly named
  backend extensions.

### 4.2 Windows engine

- Isolate completion-port operations in a `CompletionPort` wrapper:
  create/attach, `GetQueuedCompletionStatusEx`, `PostQueuedCompletionStatus`,
  and NTSTATUS/error conversion.
- Each in-flight slot owns its `Overlapped` and all associated control/output
  buffers at stable addresses, reclaimed on completion, submit failure, or
  cancel/drop cleanup.
- Socket overlapped capability and bound-port registries are backend-private and
  cleaned on close, failed accept, and operator drop. Ownership uses an operator
  generation, not a port handle address.
- Cancellation uses `CancelIoEx` and preserves the completion-reaping and
  `ERROR_NOT_FOUND` rules in §3.6.
- Winsock extension function pointers (`AcceptEx`, `GetAcceptExSockaddrs`,
  `ConnectEx`, etc.) are resolved per socket/provider, not cached in one
  process-global pointer; layered service providers may dispatch different
  sockets through different providers.
- Preserve WinSock result semantics: failed I/O returns a negative WSA error,
  synchronous success still produces one queued completion, and accept updates
  context and returns the new socket through `result`.
- Use the `constants::windows` trampolines for every hooked API. Do not add a
  named call that re-enters syscall dispatch inside the hook DLL.

## 5. completion_io and EventLoop Integration

### 5.1 Layer responsibilities

- **Facade**: bypass, dispatch-depth guard, coroutine syscall state transitions,
  logging, and restoring saved errors. It knows nothing about `Operator`.
- **Chain composition**: each syscall composes its layers, e.g.
  `Facade<CompletionIo<Nio<Raw>>>` or `Facade<Nio<Raw>>`. Layers implement the
  same syscall trait; `CompletionIo` falls through on unsupported, non-blocking,
  or unsubmittable requests.
- **CompletionIo**: translates the syscall into a common `Request`, asks the
  owning EventLoop to register a waiter and submit with a token, suspends the
  coroutine, and returns the final result. It owns per-operation
  timeout/cancellation/quiescence behavior.
- **Nio**: nonblocking retry and selector readiness wait.
- **Raw**: invokes original syscall pointers from
  `constants::unix`/`constants::windows`.

### 5.2 EventLoop

- An EventLoop owns one common `Operator` and a waiter table keyed by
  token/generation. A waiter entry carries coroutine/wakeup identity explicitly;
  token is not treated as coroutine id.
- Completion processing has one path:
  1. call `Operator::select` with `want == 0` to drain available completions;
  2. validate generation/state, remove the waiter, and publish the result or
     timeout/cancellation outcome;
  3. release operator/queue borrows before resuming any waiter;
  4. continue draining; then wait for selector readiness with the remaining
     budget, waking often enough for pending operation deadlines.
- Register the waiter before submitting, because completion can be immediate.
  Capability rejection and NIO fallback happen before insertion; submit failure
  removes the inserted waiter and rolls back the slot.
- Late/duplicate completions for a recycled slot are discarded and never wake a
  reused waiter.
- Operation deadlines are tracked by EventLoop/scheduler. When a deadline fires,
  request cancellation and keep harvesting until the original completion
  arrives; do not use an early timeout return path.
- Platform syscall wrappers remain the ABI boundary. They translate arguments
  to `Request`, use the common submission path, and preserve existing
  suspend/resume and `ReentrantGuard` behavior. Only error-domain conversion and
  result widths are platform-specific.

### 5.3 Naming and feature boundary

- The layer, contract, macros, and tests use `completion_io` terminology.
- Platform engine names appear only in internal Cargo dependency wiring and the
  private engine modules; they do not name the chain layer, EventLoop path,
  operator contract, or shared tests.
- The unified feature row is `completion_io`. CI tests it with and without
  `preemptive` on supported platforms; there are no separate engine-named CI
  feature rows.

## 6. Conformance Tests

### 6.1 Layout

```text
core/src/io/operator/
  mod.rs                 # common contract + Operator facade
  tests.rs               # shared Operator conformance suite
  tests_support.rs       # platform helpers + capability queries
  tests_mock.rs          # cfg(test) deterministic fake backend
  backend/
    linux.rs             # Linux engine-specific tests
    windows.rs           # Windows engine-specific tests

open-coroutine/tests/    # completion_io + EventLoop + coroutine integration
```

Operator shared tests live in-crate because `Operator` is `pub(crate)`. Tests
that require a suspended coroutine, scheduler deadline, or EventLoop wait path
live in integration tests. A `cfg(test)` fake backend makes cancellation races,
late completions, and drop behavior deterministic; real backends still cover
platform ABI behavior.

Platform helpers may only provide handle extraction (`AsRawFd`/`AsRawSocket`),
socket fixtures (RST/linger/close), error-category conversion, capability
queries, and convenient `Request` construction. Test bodies and assertions are
shared.

### 6.2 Shared Operator cases

1. `select_timeout_and_empty`: `want == 0` returns immediately and ignores wait
   timeout; `want > 0` honors timeout on an empty operator.
2. `tcp_echo_roundtrip`: accept -> recv -> partial send/recv -> echo -> EOF.
3. `failed_completion_reports_negative_error`: RST recv yields `result < 0` and
   `ConnectionReset`.
4. `sync_completion_always_queued`: synchronous success is observed as exactly
   one completion through `select`.
5. `submit_failure_leaves_no_state`: inject failure via duplicate token,
   unsupported request, mock backend, or resource limit. Do not use invalid fd:
   a kernel may report it asynchronously as a completion. Assert no completion,
   no waiter residue, and continued operator usability.
6. `batch_select_and_want`: multiple operations, batch limited by `want`;
   internal entries do not count, are not lost, and are not duplicated.
7. `token_reuse_and_generation`: token reuse after harvest; duplicate in-flight
   token rejected; stale-generation completion discarded.
8. `unsupported_capability_fallback`: unsupported request returns
   `Unsupported`/`InvalidInput`; supported request succeeds.
9. `cancel_contract`: supported cancel produces its final user completion
   exactly once; repeated or already-complete cancel does not create another;
   internal entries stay hidden. Unsupported returns `Unsupported` and the
   original operation still completes.
10. `cancel_races_completion`: mock backend races cancel and completion in both
    orders; exactly one result wins and one completion is delivered.
11. `drop_with_inflight`: drop with a deterministically pending mock operation
    does not crash or free kernel-referenced storage; internal/socket state is
    released per policy; a new operator works.
12. `multiple_operator_isolation`: operators complete only their own operations;
    cross-operator attach is rejected (`WouldBlock`); handle reuse does not
    inherit old ownership.
13. `capability_file_io` (optional): supported backends run file I/O; others
    assert `Unsupported`.

### 6.3 Chain-level integration cases

- `timeout_does_not_release_buffer_early`: a short socket timeout with delayed
  peer write must not return while the kernel can touch the caller buffer; no
  late completion mutates a poisoned/guarded buffer. Deterministic ordering may
  use a fake backend at the chain boundary.
- `timeout_waits_for_final_completion`: deadline triggers cancellation, the
  coroutine stays suspended until the original final completion, and the
  late result is discarded.
- `nonblocking_fd_bypass`: a non-blocking socket with no data returns
  `EAGAIN`/`WSAEWOULDBLOCK` immediately and never enters the completion wait
  path.
- `shutdown_does_not_reclaim_inflight_stack`: dropping/closing an EventLoop with
  an in-flight operation does not free its coroutine stack or caller buffer.
- `rfc0008_cancel_waits_quiescence`: cancelling a coroutine blocked in a
  completion_io syscall does not resume/reclaim it until the operation is
  quiescent.
- `late_completion_does_not_wake_reused_waiter`: delayed old-generation
  completion is discarded after a waiter/token is reused.

### 6.4 Platform-specific cases

- Linux: opcode probe/fallback, SQ full/backlog, `EINTR`/`ETIME`, sentinel
  filtering, internal cancellation suppression, `-EALREADY`/`-ENOENT` races,
  and construction/probe failure fallback.
- Windows: completion port close, cross-operator binding rejection,
  `SO_UPDATE_ACCEPT_CONTEXT` failure cleanup, `WSAGetOverlappedResult` mapping,
  `CancelIoEx` `ERROR_NOT_FOUND` plus wait for the original packet, registry
  cleanup, per-socket extension lookup, and synchronous-success delivery.

### 6.5 CI

CI verifies the feature sets with `RUST_TEST_THREADS=1`, debug and release, per
`AGENTS.md`/CI scripts:

- `--features ci` on both platforms;
- `--no-default-features --features completion_io,ci` on Linux and Windows;
- `--features preemptive,ci` on both platforms;
- `--no-default-features --features completion_io,preemptive,ci` on both
  platforms.

## 7. Implementation Sequence

1. **Contract and tests.** Add common completion/select types, token/generation,
   semantic requests, capability queries, and the operator facade. Build the
   shared tests and deterministic fake backend against thin current-backend
   adapters.
2. **Common completion path.** Remove backend types from `Operator::select`,
   implement `want` semantics, and route EventLoop through drain then selector
   wait.
3. **Ownership and lifecycle.** Introduce stable `OpSlot` ownership, generation
   tokens, cancellation and timeout quiescence, drop policy, attach ownership,
   and fail-safe initialization. Implement Windows `CancelIoEx` and Linux async
   cancellation under the common contract.
4. **Chain wiring.** Replace platform-specific EventLoop/syscall submission
   macros with common `completion_io` helpers, add non-blocking bypass and
   capability fallback, and keep platform wrappers as ABI translators.
5. **Cleanup.** Remove duplicate tests and unused backend methods; update
   ledger entries fixed by the change; leave only shared conformance tests and
   genuinely engine-specific tests.

## 8. Acceptance Criteria

- `EventLoop` solely owns `Operator` and calls `select`; `completion_io` is the
  only layer submitting or cancelling, through the EventLoop.
- `Operator::select` exposes only common `Completion`/`SelectResult`; platform
  engine names and types do not escape the backend.
- `want == 0` drains without blocking; `want > 0` waits to the deadline;
  internal completions never count toward `want` or enter the user stream.
- Every accepted submit yields exactly one completion; failed submit yields none
  and leaves no state; stale-generation completions are discarded.
- Tokens are separate from coroutine identity, and waiters are resumed only
  after generation validation and release of operator borrows.
- All kernel-referenced storage is owned at stable slot addresses until final
  completion or the documented drop leak.
- Caller memory is never returned to the caller while the kernel may still
  access it, including timeouts, cancellation, RFC 0008 coroutine cancellation,
  and shutdown. Runtime shutdown does not reclaim affected stacks.
- Non-blocking descriptors bypass completion_io immediately. Operations with
  finite deadlines fall back before submission when quiescence cannot be
  guaranteed.
- Backend registries, attach ownership, and cleanup are private and
  generation-based; startup/probe failure falls back to NIO without panicking.
- Shared conformance tests pass on Linux and Windows; chain-level integration
  tests cover timeout/cancellation/shutdown semantics.
- Hooked APIs continue to go through the platform trampolines, and CI passes the
  actual `completion_io`/`preemptive` matrix in debug and release.
