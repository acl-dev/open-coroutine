# RFC 0007: Unified completion_io Layer, Operator Contract, and Conformance Tests

- Status: draft / design
- Audience: implementation agents and reviewers
- Scope: `core/src/io/operator`, the `completion_io` layer of the syscall chain,
  adjacent `EventLoop`/syscall-facade wiring, and operator tests
- Related design reference: local `compio-driver` checkout (design inspiration only; do not add a dependency)

## 1. Goal

OC's core boundary is the syscall layer. For each hooked syscall, dispatch
flows through a chain:

```text
Facade -> completion_io -> Nio -> Raw
```

(Some syscalls have no `completion_io` layer and use `Facade -> Nio -> Raw` or
`Facade -> Raw`.)

This RFC covers the `completion_io` layer and the `Operator` service that backs
it:

- make `completion_io` the single architectural name and feature/layer concept;
- give it one platform-neutral synchronous contract and completion model;
- move operation-instance/buffer-lifetime management behind that contract;
- let the `completion_io` layer be the only caller of `Operator`;
- keep platform completion engines as private backends behind `completion_io`;
- replace duplicated per-platform operator tests with one shared conformance
  suite for the `completion_io` contract.

This is **not** a request to merge the Linux and Windows completion engines into
one implementation. Their kernel models differ and they remain separate platform
backends hidden behind `completion_io`.

### Non-goals

- Do not expose `io_uring` or `iocp` as architectural layer names in the syscall
  chain, `Operator` contract, EventLoop integration, or shared tests. Platform
  engine details stay inside the `completion_io` backend implementation.
- Do not add `compio-driver` or `compio-buf` as a dependency.
- Do not introduce async/await, futures, wakers, `Key<T>`, or a new owned-buffer
  API into the syscall-hook path.
- Do not change the public C syscall ABI or return semantics.
- Do not copy compio's direct WinSock/Win32 imports into OC internals; all hooked
  APIs must keep going through the `constants::unix` / `constants::windows`
  trampolines (see `AGENTS.md`).
- Do not require Linux-only completion operations from the Windows backend.
  Unsupported operations return `ErrorKind::Unsupported` and the chain
  continues to the next layer (`Nio` / `Raw`).

## 2. Current Problems

### 2.1 The chain is split by backend names

The intended chain shape is uniform, but the implementation selects completely
different code paths through cfg and names each path after its platform engine:

- `core/src/io/operator/mod.rs` selects separate `linux` and `windows`
  `Operator` implementations.
- `EventLoop` and `EventLoops` expose duplicate per-platform macro families
  (`impl_io_uring!` and `impl_iocp!`) in `core/src/io/event_loop.rs` and
  `core/src/io/mod.rs`.
- The syscall layer duplicates the suspend/resume/result plumbing across
  `impl_io_uring!` / `impl_io_uring_read!` / `impl_io_uring_write!` in
  `core/src/syscall/unix/mod.rs` and
  `impl_iocp!` / `impl_iocp_read!` / `impl_iocp_write!` plus hand-written impls
  in `core/src/syscall/windows/`.

The two `Operator::select` methods do not even return the same type:

- Linux returns `(usize, CompletionQueue<'_>, Option<Duration>)`.
- Windows returns `(usize, Vec<Overlapped>, Option<Duration>)`.

Consequently `EventLoop::wait_just` has separate `adapt_io_uring` and
`adapt_iocp` branches in `core/src/io/event_loop.rs`, and the `completion_io`
layer leaks its backend type into the layer above.

### 2.2 Missing operation-instance ownership

The current `Operator` implementations do not own an operation's lifetime
coherently:

- Linux `Operator::push_sq` calls `Box::leak` on every `squeue::Entry` so that
  a reference can be stored in `backlog: VecDeque<&'o Entry>`. Successfully
  submitted entries are never reclaimed.
- Linux `Operator::timeout_add` builds an SQE referencing a stack-local
  `Timespec`. The kernel reads the timespec when it processes the SQE —
  after the function has returned and the local has expired (the hazard
  exists with or without SQPOLL; SQPOLL only made it deterministic).
- Windows `Operator::new_overlapped` leaks an `Overlapped` until `select`
  reclaims it; submit-failure rollback, cancellation, and drop cleanup paths all
  have to remember to reclaim it manually.
- Windows global `OVERLAPPED_SOCKETS` and `BOUND_SOCKETS` live in
  `io/operator/windows/mod.rs`, while `syscall/windows/socket.rs`,
  `syscall/windows/WSASocketW.rs`, and `syscall/windows/closesocket.rs` mutate
  them directly. `Operator::drop` only closes the port handle and does not
  clean up in-flight operations or bindings.
- Windows `Operator::async_cancel` returns `Unsupported`; cancellation has no
  unified contract.

This is the class of bugs already seen in the ledger around accept buffers,
`Overlapped` reclamation, wait-table ordering, and socket bookkeeping (see
`BUGS.md` B2-B6, B9, B12, B14, B15). Fix the ownership model rather than adding
more local cleanup patches.

### 2.3 Unsafe early return on timeout

In the syscall `completion_io` layer, `SyscallState::Timeout` currently returns
`-1` / `INVALID_SOCKET` to the caller immediately after waking,
without cancelling or reaping the submitted operation. The backend may still be
in flight, so the kernel can still read or write the caller's buffer after the
hooked syscall has returned. A native blocking syscall guarantees no further
buffer access after a timeout return; `completion_io` must preserve that
guarantee.

Cancellation and completion reaping are therefore part of the buffer lifetime
problem, not an optional optimization.

### 2.4 Duplicated, asymmetric tests

- `core/src/io/operator/linux/tests.rs` and `windows/tests.rs` duplicate the same
  echo client/server scenario because their operator APIs differ.
- The Linux `original` test exercises a raw `IoUring`, not `Operator`.
- Windows tests inspect internal fields and global tables; Linux has no
  equivalent lifecycle coverage.
- There is no shared coverage for sync completion delivery, submit rollback,
  cancel, drop-with-in-flight, timeout safety, or capability fallback.

## 3. Target Architecture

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
|   bypass guard     the only layer        nonblocking original|
|   ReentrantGuard   that calls            + selector  syscall |
|   coroutine state  Operator              fallback    pointers|
|   logging, errno                                             |
|                                                             |
|   (layers are optional per syscall; e.g. Facade -> Nio ->    |
|    Raw, or Facade -> Raw)                                   |
+-------------------------------------------------------------+
        |  completion_io submits Request / waits for Completion
        |  through EventLoop
        v
+-------------------------------------------------------------+
| Operator (service used only by the completion_io layer)      |
|                                                             |
|  Completion { token, result }                               |
|  Request / operation semantics                              |
|  submit / select / cancel / drop / attach                   |
|  OpSlot / in_flight lifecycle/state machine                 |
|                                                             |
|  Platform completion engine (private implementation)        |
|    Linux engine / Windows engine selected at compile time   |
+-------------------------------------------------------------+
```

Key boundaries:

1. **The syscall layer is the core OC interface.** `Facade`, `completion_io`,
   `Nio`, and `Raw` are links in the per-syscall chain. `completion_io` sits
   between `Facade` and `Nio`; it is not a top-level API and not a backend name.
2. **`Nio` and `Raw` stay below `completion_io`.** If `completion_io` does not
   support an operation, returns `Unsupported`, or cannot submit safely, the
   chain falls through to `Nio` and then `Raw`.
3. **`Operator` is not a syscall layer.** It is the synchronous execution
   service used only by the `completion_io` layer. `Facade`, `Nio`, `Raw`, and
   unrelated syscalls never touch `Operator` directly.
4. **Platform completion engines are backend details of `Operator`.** No
   platform engine name or type/macro/feature should appear in the chain
   contract, EventLoop completion path, or shared tests; only the platform
   adapter inside the backend may use native APIs.

## 4. Operator Contract (Service Behind completion_io)

The contract below is normative. All shared tests must assert these rules.

### 4.1 Completion representation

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

Rules:

- `result >= 0`: success value.
  - byte count for read/write/recv/send;
  - new file descriptor/socket for accept;
  - `0` for operations whose successful syscall result is zero
    (`connect`, `shutdown`, `fsync`, `close`, ...).
- `result < 0`: failure encoded as a negative platform error code:
  - Unix: `-errno`;
  - Windows: `-WSA error` (the existing Windows result convention, including
    the existing `-WSAECONNRESET` expectation in the failed-recv test).
- Provide common helper methods (for example `is_ok`, `error_code`,
  `io_kind`) so shared tests assert error categories instead of platform
  numeric values.
- Do not expose completion queue handles, Windows `Overlapped`, or backend
  private fields through the operator API. `Overlapped` is an internal backend
  object only.
- `select` returns owned/common completions and remaining timeout budget. It
  must not borrow from a backend queue or expose a callback-safe handle.

### 4.2 Submit/completion invariants

1. **Exactly one completion per accepted submit.** A successful submit for a
   token produces exactly one completion for that token, even if the underlying
   operation completes synchronously.
   - Linux engine naturally posts a CQE for synchronous completion.
   - Windows engine must either keep completion packets queued for synchronous
     success, or explicitly post a synthetic completion when skipping queued
     completions on success. It must not return the result only through `submit`
     and skip the completion queue.
2. **Zero completions on failed submit.** If submit returns `Err`, no
   completion may later appear for that token, and all internal state/allocated
   control storage/socket side effects must be rolled back before returning.
3. **Token uniqueness while in flight.** A token is unique among in-flight
   operations of one operator. Duplicate submission is an error (or a
   documented `debug_assert` panic if the public facade prevents it; shared
   tests must exercise the chosen behavior). A token may be reused after its
   completion has been delivered.
4. **`select` is a single-consumer harvest point.** It may be called repeatedly
   in batches; `want` limits the batch target and `timeout` bounds waiting. The
   exact `want == 0` semantics differ between the current Linux and Windows
   implementations and must be reconciled and documented before conformance
   tests are enabled (see §8.1).
5. **No hidden eager callbacks into caller state.** `Operator` reports
   completions only through `select`/`Completion`; it does not invoke futures,
   wakers, or syscall callbacks.

### 4.3 Completion result post-processing

Semantic post-processing belongs to the backend/request adapter, not to
platform syscall code:

- Windows accept: after querying the final overlapped status succeeds, update
  accept context (`SO_UPDATE_ACCEPT_CONTEXT`); on failure close the pending
  accepted socket and unregister it. The new socket is returned in
  `Completion.result`.
- Windows recv/send: query final status with `WSAGetOverlappedResult` so failed
  I/O is not mistaken for a zero-byte success.
- Linux engine: preserve raw completion results and negative errno convention.
- Any backend-specific syscall-kind metadata (for example Windows `accept` vs
  `WSAAccept` handling) must live in the per-op slot / request descriptor, not
  in a global or in the public `Completion`.

### 4.4 Operation context and buffer lifetime

OC's syscall hooks receive caller-owned raw pointers; `Operator` must not take
ownership of caller buffers and must not copy user data to fake ownership.

Use a borrowed-descriptor model:

```rust
// Descriptor only; does not own or free caller memory.
struct BufferDesc {
    ptr: *mut u8,
    len: usize,
    writable: bool,
}
```

- `BufferDesc` is stored in the in-flight `OpSlot` as metadata/borrow guard.
  It is not a Rust slice reference held across coroutine suspension; keep raw
  pointers because external threads may access or translate the caller's memory
  concurrently. Document the safety precondition at the single FFI boundary
  where raw syscall arguments become a `BufferDesc`.
- `Operator` owns all *internal* memory the kernel may read asynchronously:
  - Linux engine: queued submission entries, owned `Timespec` for timeouts, any
    copied iovec/buffer descriptors, cancellation metadata;
  - Windows engine: `Overlapped`, `WSABUF`/flags, accept address buffer, accepted
    socket bookkeeping, and any request parameters that must outlive the API
    call.
- Caller buffers remain valid because the coroutine frame stays suspended until
  the operation is quiescent. **The `completion_io` layer must not return to the
  caller (including on timeout, cancellation, or error) while the kernel can
  still access the caller buffer.** If cancellation cannot be guaranteed, the
  operation must not be returned early; either wait for quiescence or do not
  route it through `completion_io`.
- Do not adopt `IoBuf`/`IoBufMut`/`BufResult`, `SharedFd`, or `BufferPool` as
  user-buffer ownership in this layer. `IoBuf`-style ownership is appropriate
  only if OC later grows a separate native async API; internal `OpSlot` reuse
  can use a slab/free-list pool.

### 4.5 Cancellation and drop

- `cancel(token)` is part of the common contract but a backend may return
  `ErrorKind::Unsupported` if it cannot implement it safely. If supported:
  - a cancelled in-flight token still produces exactly one user-visible
    completion (original completion or cancellation error);
  - internal cancellation operations (for example internal cancellation
    entries in the Linux engine) must never leak into the user completion
    stream;
  - cancelling an already-completed token is reported as a defined error (for
    example `NotFound`/`InvalidInput`) and must not create a second completion.
- `drop` uses one shared `CancelOnDrop` policy:
  1. non-blocking reap of already-completed entries;
  2. request cancellation for all remaining in-flight operations;
  3. wait/reap with a bounded timeout;
  4. for entries still referenced by the kernel at timeout, warn and deliberately
     leak their internal backing memory rather than freeing it (no UAF);
  5. clear socket binding/registration state and close the platform completion
     handle/ring after quiescence or the safe-leak boundary.
- Windows socket binding state must be owned by the backend and exposed through
  explicit register/unregister/close lifecycle calls. Do not let syscall modules
  touch backend statics. Do not use a raw port handle address as a permanent
  owner identity without accounting for handle reuse.

## 5. Backend Implementation Notes (Private to Operator)

These are internal platform mechanisms, not architectural layers or public
concepts. Both adapters implement the single `completion_io`/`Operator`
contract from §4.

### 5.1 Linux engine

- Own ring setup (plain `IoUring::builder().build`; SQPOLL was removed —
  lazy `enter` at the select boundary is RFC 0008's Mechanism A) and
  runtime support/probe detection (`support_io_uring`, `Probe`).
- Map common `Request` to submission entries; return `Unsupported` when the
  opcode probe says unsupported.
- Store backlog entries by value in an owned queue or per-op slot; never
  `Box::leak` an entry for a successful submission.
- Store timeout `Timespec` and any other kernel-referenced parameters in the
  operation slot/owned storage until completion.
- Track in-flight slot IDs as completion user_data; reserve internal sentinel
  user_data values for timeout/cancel/notify entries and keep them out of the
  user completion stream.
- Implement async cancellation where supported; cancellation completion is
  internal.
- Keep Linux-only operations (file ops, event control, etc.) only in the common
  request model where they are actually used by OC's syscall dispatch. Audit
  unused operator methods and remove them or mark them as backend extensions
  rather than forcing them into the common contract.

### 5.2 Windows engine

- Isolate completion-port handling in a `CompletionPort` wrapper:
  create/attach/`GetQueuedCompletionStatusEx`/`PostQueuedCompletionStatus` and
  NTSTATUS/error conversion.
- Own one `Overlapped` (and associated buffers) per in-flight slot; reclaim on
  completion, submit failure, cancel/drop cleanup.
- Keep socket overlapped capability and bound-port registries private to the
  backend, with explicit cleanup on close, failed accept, and operator drop.
- Preserve current WinSock result semantics: failed I/O returns negative WSA
  error, synchronous success still yields a completion, accept updates context
  and returns the new socket in `result`.
- Implement cancellation through `CancelIoEx` if feasible; otherwise keep
  `Unsupported` explicit and make timeout paths use a safe non-early-return
  policy.
- Call all hooked syscalls through `common::constants::windows::*` trampolines
  from inside the hook DLL. Confirm whether each WinSock function used by the
  backend is hooked in `hook/src/syscall/windows.rs`; do not introduce a new
  direct named call that re-enters dispatch.

### 5.3 `attach` / handle registration

If the common `Operator` interface exposes handle attachment (the Windows engine
needs completion-port binding; the Linux engine does not), define it as a
backend-neutral optional operation:

- Linux engine: no-op success;
- Windows engine: bind and record ownership; duplicate attach to the same
  operator is idempotent; attaching a socket already bound to a different
  operator returns `WouldBlock` (preserve current behavior, covered by shared
  contract tests as well as engine-specific checks).

## 6. completion_io Layer and Chain Integration

### 6.1 Layer responsibilities

- **Facade**: outermost syscall entry behavior. Handles bypass, dispatch-depth
  guard, coroutine syscall state transitions, logging, and restoring the saved
  error immediately around the call. It knows nothing about `Operator`.
- **Chain composition**: each syscall composes the layers it supports, e.g.
  `Facade<CompletionIo<Nio<Raw>>>` or `Facade<Nio<Raw>>`. Every layer
  implements the same syscall trait; `CompletionIo` tries submission and falls
  through to its inner layer when the operation is unsupported or cannot be
  submitted.
- **CompletionIo**: the only layer that calls `Operator`. It translates the
  syscall call into a common `Request`, registers the wait entry, submits with
  a token, suspends the coroutine, and returns the completion result to the
  syscall caller. It owns the timeout/cancel/reap behavior required by §4.4.
- **Nio**: nonblocking syscall retry plus `EventLoop` selector readiness wait.
  Used when `CompletionIo` is absent/disabled or returns `Unsupported`.
- **Raw**: invokes the original syscall function pointers from
  `constants::unix` / `constants::windows`.

### 6.2 EventLoop integration

- `EventLoop` holds one common `Operator` and one common
  `syscall_wait_table: DashMap<u64, Arc<(Mutex<Option<c_longlong>>, Condvar)>>`.
- `wait_just` has one completion-processing path:
  1. call `Operator::select`;
  2. for each `Completion`, remove the wait-table entry, publish `result`, and
     `resume(token)`;
  3. update the remaining time budget.
- Preserve the ordering invariant from B12: insert into `syscall_wait_table`
  before submitting; remove the entry if submit fails. A completion can arrive
  immediately after submission.
- Remove platform-named `adapt_*` completion branches.
- Collapse the `EventLoops`/`EventLoop` per-platform submit macro families into
  common `completion_io` submission helpers taking a common `Request`.
- Keep platform-specific `extern "C"`/`extern "system"` syscall wrappers in
  `syscall/*/` for ABI fidelity; they translate arguments into `Request`, call
  the common `completion_io` submission path, and retain the existing
  suspend/resume state machine and `ReentrantGuard` behavior. Factor duplicated
  suspend/result plumbing only where platform-specific parts are limited to
  error-domain conversion and result widths.
- Timeout path must cancel/reap before returning to the caller (see §4.4). If a
  backend cannot cancel an operation, the `completion_io` layer must not return
  while the operation still holds caller buffers; define and test the fallback
  policy.

### 6.3 Naming and feature boundary

- The layer, contract, macro families, and shared tests use `completion_io`
  terminology (for example `impl_completion_io!`,
  `impl_completion_io_read!`, `impl_completion_io_write!`,
  `completion_io_supported`/capability checks).
- Legacy `io_uring`/`iocp` names may remain only inside internal platform
  engine configuration/dependencies during migration; they must not name the
  chain layer, `EventLoop` path, operator contract, or shared tests.
- Target CI runs the `completion_io` feature set on both platforms. While
  migrating, preserve the existing per-platform feature rows until the unified
  `completion_io` feature wiring is complete.

## 7. Unified Test Suite

### 7.1 Layout

```text
core/src/io/operator/
  mod.rs                 # common contract + Operator facade
  tests.rs               # shared conformance suite for completion_io/Operator
  tests_support.rs       # thin platform helpers only
  backend/
    linux.rs             # Linux engine-specific tests
    windows.rs           # Windows engine-specific tests
```

The operator is `pub(crate)`, so shared tests live as crate unit tests under
`io/operator`, not under `core/tests`.

Platform helpers are allowed only for:

- extracting the raw handle from `TcpListener`/`TcpStream` (`AsRawFd` vs
  `AsRawSocket`);
- setting `SO_LINGER`/RST fixtures and closing test sockets;
- mapping negative completion codes to `io::ErrorKind`;
- skipping when runtime completion-engine support is unavailable;
- constructing common `Request` values conveniently.

Test case bodies and assertions must be shared; do not duplicate an echo test
per platform. Delete the existing `core/src/io/operator/linux/tests.rs` and
`windows/tests.rs` after migration. Move or delete the raw-`IoUring` `original`
test; it does not test `Operator`.

Gate the shared module by the unified feature/layer cfg (target:
`completion_io`; during migration, union of platform feature cfgs if needed).

### 7.2 Shared conformance cases

Implement these against the common `completion_io`/`Operator`/`Request`
contract. Names and assertions should be identical on both platforms;
capability-dependent cases query support and assert either real behavior or
`Unsupported`.

1. `select_timeout_and_empty`: empty operator `select` honors timeout and
   returns 0 completions with sensible remaining time.
2. `tcp_echo_roundtrip`: shared replacement for both `framework` tests:
   accept -> recv -> partial send/recv -> echo -> EOF close.
3. `failed_completion_reports_negative_error`: RST peer makes recv complete
   with `result < 0` and `ErrorKind::ConnectionReset`.
4. `sync_completion_always_queued`: small operation that completes synchronously
   still yields exactly one completion through `select`.
5. `submit_failure_leaves_no_state`: invalid fd / unsupported overlapped socket
   submit fails; no completion appears and the operator remains usable.
6. `batch_select_and_want`: multiple in-flight operations, batched by `want`,
   no loss/duplication.
7. `token_reuse_after_completion`: token can be reused after completion;
   duplicate in-flight token is rejected per contract.
8. `unsupported_capability_fallback`: unsupported request returns
   `Unsupported`; supported request runs successfully (capability-driven so one
   body runs on both platforms).
9. `cancel_contract`: if supported, cancel leads to exactly one user completion
   for the token; if unsupported, asserts `Unsupported` and the original
   operation still completes normally.
10. `drop_with_inflight`: submit an operation that will not complete, drop the
    operator; must not crash/UAF, must release internal/socket state, and a new
    operator works afterward.
11. `timeout_does_not_release_buffer_early`: with a short socket timeout and a
    pending operation, the caller frame must not return while the backend still
    has the buffer in flight; after timeout return, no later completion mutates
    the caller buffer.
12. `multiple_operator_isolation`: two operators complete only their own
    operations; if common attach is enabled, binding a socket already owned by
    another operator is rejected (`WouldBlock`).
13. `capability_file_io` (optional): if the backend supports file
    `Read/Write/Fsync`, run real file I/O; otherwise assert `Unsupported`.

### 7.3 Platform engine-specific tests only

Keep only real kernel/API quirks in the private engine test modules:

- Linux engine: opcode probe/fallback, SQ full/backlog, `EINTR`/`ETIME`
  handling on `submit_and_wait`, timeout user-data sentinel, internal
  cancellation completion suppression.
- Windows engine: completion port close behavior, reject socket bound to another
  operator, `SO_UPDATE_ACCEPT_CONTEXT` failure cleanup,
  `WSAGetOverlappedResult`/WSA mapping, `CancelIoEx` `ERROR_NOT_FOUND` handling,
  socket registry cleanup on close and drop.

### 7.4 Test-first workflow

Write the shared suite against the contract before swapping implementations.
Run it through a thin adapter over the current backends first; failures are
expected and indicate real contract mismatches (select return type, sync
completion delivery, `want` semantics, timeout early return, drop/cancel
cleanup). Converge backends to green before deleting legacy tests.

CI verification must cover the existing matrix (`AGENTS.md`) and the unified
`completion_io` row once available:

- `--features ci` on both platforms;
- `--no-default-features --features io_uring,ci` on Linux (legacy row);
- `--no-default-features --features iocp,ci` on Windows (legacy row);
- `--no-default-features --features completion_io,ci` as the target row;
- debug and release, single test thread (`RUST_TEST_THREADS=1`).

## 8. Open Decisions to Resolve in Implementation

### 8.1 `want` and `timeout` semantics

Current implementations disagree at the edges: the Linux engine uses
`submit_and_wait(want)` with a separate timeout entry, while the Windows engine
loops over `GetQueuedCompletionStatusEx` until the batch reaches `want` or
timeout. In particular `want == 0` must be defined consistently (drain
available without waiting vs. wait until timeout). Decide, document in the
`completion_io` contract, and cover in
`select_timeout_and_empty`/`batch_select_and_want` before enabling the unified
path.

### 8.2 Timeout behavior when cancellation is unavailable

On Windows, cancellation is currently `Unsupported`. Decide the fallback:

- implement `CancelIoEx` plus completion reaping; or
- do not submit timeout-bearing operations through `completion_io` until
  cancellation can be awaited; or
- another policy that guarantees no kernel buffer access after the hook
  returns.

Returning early with an in-flight operation is not acceptable.

### 8.3 Common request vocabulary granularity

Prefer semantic operations over raw platform structures:
`Accept { fd, addr, addr_len, flags }`,
`Recv { fd, buffers, flags }`, `Send`, `Read`, `Write`, `Connect`, `Close`,
`Shutdown`, `Fsync`, `OpenAt`, `MkdirAt`, `RenameAt`, etc., using opaque
pointers/lengths/flags where platform structs differ. Keep raw platform ABI
types at the syscall wrapper boundary. If a platform needs an operation that
does not fit, return `Unsupported` or add a clearly documented platform
extension instead of leaking `WSABUF`/`iovec` into the common contract.

## 9. Migration Plan

### Phase 0: Contract and shared test skeleton

- Add `Completion`, `SelectResult`, `Request`, common `Operator` facade and
  backend trait/slot types.
- Write `tests_support.rs` and the shared conformance suite (initially behind
  thin adapters around current implementations).
- Resolve `want == 0`, cancellation fallback, and attach semantics.
- Exit: same test names compile on both targets; known contract failures are
  visible and tracked.

### Phase 1: Common completion/select path

- Wrap/move current implementations into platform engine modules behind the
  common `completion_io`/`Operator` contract; remove backend types from
  `Operator::select`.
- Replace per-platform `adapt_*` branches in `EventLoop::wait_just` with one
  completion-processing path; keep the wait-table ordering invariant.
- Delete duplicated operator test files.
- Exit: shared `select`, timeout, sync-completion, and multiple-operator tests
  pass on both platforms.

### Phase 2: Shared lifecycle and ownership

- Introduce `OpSlot`/in-flight table in the shared layer; store all internal
  kernel-referenced parameters in slots.
- Remove Linux leaked entries and stack-referenced timeout parameters; move
  Windows `Overlapped` and socket registries into the Windows engine lifecycle.
- Implement cancel/drop/reap policy; fix timeout early-return buffer hazard.
- Exit: shared submit-rollback, cancel-contract, drop-with-in-flight, timeout
  safety tests pass; engine cleanup tests pass.

### Phase 3: Unified completion_io chain wiring

- Replace `EventLoops`/`EventLoop` and syscall-layer platform-named submit-macro
  families with common `completion_io` helpers taking `Request`.
- Keep platform syscall wrappers as ABI translators; factor duplicate
  suspend/result code where safe while preserving `ReentrantGuard` and error
  domains.
- Exit: no duplicated submit/select plumbing behind platform cfgs; full CI
  feature matrix green.

### Phase 4: Cleanup and documentation

- Audit unused operator methods and remove or isolate platform-specific ones.
- Update `BUGS.md` entries fixed by this work; keep docs as claims with symbol
  anchors.
- Exit: only the shared conformance suite plus genuinely engine-specific tests
  remain; `completion_io` has one documented contract and one caller (`Operator`
  is used only by that layer).

## 10. Acceptance Criteria

- The syscall chain is expressed as `Facade -> completion_io -> Nio -> Raw`
  (with optional layers omitted per syscall), and `Operator` is called only by
  the `completion_io` layer.
- No `io_uring`/`iocp` naming leaks into the `completion_io` contract,
  EventLoop completion path, syscall chain macros, or shared tests; platform
  engine names are private implementation details.
- `Operator::select` returns only common `Completion`/`SelectResult`; no
  backend completion queue or `Overlapped` escapes the operator API.
- Every accepted submit produces exactly one completion; failed submit produces
  none and leaves no residue.
- No per-operation `Box::leak` of submission/overlapped/control storage; no
  pointer to stack-local kernel parameters; in-flight operations are tracked and
  reaped.
- Caller buffers stay caller-owned, are not copied for ownership, and cannot be
  returned to the caller while the kernel may still access them (including
  timeout/cancel paths).
- Windows socket registries and port bindings are engine-owned and cleaned on
  close, failed submit, and operator drop.
- One shared conformance test suite runs on Linux and Windows through the same
  `completion_io`/`Operator` API; engine-only tests cover kernel quirks only.
- All hooked syscalls from inside core/hook still go through
  `constants::{unix,windows}` trampolines.
- CI matrix passes in debug and release with the existing feature sets and the
  unified `completion_io` feature row.
