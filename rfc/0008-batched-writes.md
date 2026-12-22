# RFC 0008: Batched Write Facility — Syscall-Layer Write Coalescing

- Status: draft / design
- Audience: implementation agents and reviewers
- Scope: `core/src/syscall` (unix + windows write dispatch),
  `core/src/io/operator` submission paths, a new opt-in batching
  facility in core; candidate consumer: RFC 0009 `trace!` log flush
  (deferred / low priority; not a dependency of this RFC)
- Related: RFC 0002 (fd-kind table), RFC 0009 (logging — optional future
  consumer, not subject; RFC 0009 may not be scheduled after this RFC),
  RFC 0007 (operator unification — **prerequisite**: this RFC builds on
  the unified `completion_io`/`Operator` contract and lands after it),
  fileio-part2 (file-IO dispatch this builds on)

## 1. Goal

OC accelerates net io and fs io by dispatching syscalls through
`Facade -> CompletionIO -> Nio -> Raw`. Every dispatched write-family
call pays a fixed cost: facade state transitions, SQE allocation +
`io_uring_enter` (or overlapped submission), coroutine suspend/resume,
CQE processing. For workloads that emit many small writes — logging
probes today, potentially file-io patterns tomorrow — that per-write
fixed cost dominates the bytes moved.

This RFC defines a **batching facility at the syscall layer** that
amortizes that cost, for **all write-capable paths OC controls or can
intercept**:

- unix: `write`, `pwrite`, `writev`, `pwritev`, `send`, `sendto`,
  `sendmsg` and their `_IOUring*` dispatch variants;
- windows: `WriteFile`, `WSASend`, and the hooked Winsock send family
  once fileio-part2 lands;
- OC-internal writers (log sinks, diagnostics, metrics) that never
  pass through the hooked symbol at all.

The log module (RFC 0009) is a **candidate consumer**, not the subject
and not a dependency: its `trace!` flush is the motivating workload for
this facility, but RFC 0009 is deferred/low-priority and may not be
scheduled after this RFC. This RFC must be useful and testable without
it.

### Non-goals

- **No transparent rewriting of arbitrary `write(2)` semantics.** A
  user-visible `write` must keep its return contract (byte count,
  errno, ordering vs. subsequent reads on the same fd). Batching is
  only legal where the caller opts in or where completion-before-
  return is preserved — §3 derives the constraint precisely.
- No dedicated consumer thread, no producer ring visible to callers,
  no fire-and-forget SQE lifetime management.
- No change to read paths, no changes to syscall return values, no
  public coroutine API changes.

## 2. The semantic constraint (why this needs a facility, not a hook)

A dispatched write is coroutine-synchronous: the caller resumes only
after the CQE delivers the real result. That contract is what makes
batching hard to do transparently:

- `write(fd, A)` must return its byte count before the program can
  issue `write(fd, B)` — sequential coroutine code cannot have two
  writes in flight *from the same coroutine* unless the first has
  already returned.
- Deferring *submission* is fine (the SQE can sit in the ring while
  the coroutine does other work); deferring *completion* is not —
  the return value depends on it.
- Ordering vs. other operations on the same fd matters: a `read` or
  `lseek` submitted after a still-pending write must not overtake it
  in the kernel. io_uring completes SQEs in submission order per
  ring, but only once submitted — an unsubmitted write is invisible
  to ordering.

So there are exactly two legal places to batch:

1. **Submission batching** — many already-committed operations share
   fewer `io_uring_enter` calls. Semantics untouched: every op still
   gets its own SQE, its own CQE, its own coroutine resume.
2. **Caller-side coalescing** — a producer that owns its bytes (log
   records, internal diagnostics) buffers them and issues *one*
   larger write per flush. Semantics are the caller's responsibility:
   it opted in, it defined the flush points.

This RFC provides both; they are complementary and share flush
machinery.

## 3. Design

### 3.1 Mechanism A — lazy `enter` at the select boundary

SQPOLL has been removed from `Operator::new` (plain
`IoUring::builder().build(1024)`), so every `push_sq` now ends in
`self.inner.submit()` — **one `io_uring_enter` per operation**. That
per-op enter is the cost Mechanism A removes, and the removal is much
simpler than a pending-submission queue because of OC's topology:

- **Submissions are single-producer per event loop.** Coroutines run
  on their loop thread. Foreign threads (`is_bypass()`) and nested
  dispatch frames (`is_reentrant()`) skip facade/completion dispatch,
  so they never submit SQEs; `is_bypass()` calls still traverse
  `NIO -> Raw` but the NIO data-plane wait is skipped for them. Every
  SQE is pushed by the same thread that will next call
  `select -> do_select -> submit_and_wait`.
- **The SQ itself is already the pending queue.** `sq.push` is a
  lock-free ring write; nothing reaches the kernel until `enter`.
- **`do_select` already submits and waits in one enter**
  (`submit_and_wait(want)`), which is exactly the compio/monoio shape.

Design: `push_sq` pushes the SQE and returns **without entering**.
`io_uring_enter` happens only at existing batch points:

```text
dispatch(op):
  sq.push(entry)                      // memory only, no syscall
  ... coroutine suspends, waits its own CQE ...

enter() triggers (all pre-existing points):
  - do_select's submit_and_wait(want) // submits all pending SQEs +
                                      // waits CQEs in ONE enter
  - SQ full / backlog pressure        // submit to reclaim space
                                      // (monoio flush_space analogue)
  - before any op on an fd that has unsubmitted writes (§3.4 ordering)
  - explicit flush before ops that must observe prior writes
    (fsync/fdatasync/sendfile/copy_file_range src+dst)
```

- Every SQE keeps its own `user_data` → CQE → coroutine mapping;
  completion delivery is unchanged. `io_uring_enter` calls drop from
  O(ops) to O(loop iterations).
- **No cross-thread notifier needed for v1**: compio/monoio needed an
  eventfd wake because they accept cross-thread submissions to one
  driver. OC does not — foreign threads and reentrant frames skip
  submission dispatch — so the only producer is the thread that owns the
  select loop. If cross-thread submission
  is ever added, monoio's ring-resident eventfd `Read` op
  (`install_eventfd`) is the reference design.
- Submit-error timing changes: errors that `submit()` used to surface
  at push time now surface at the next enter. Failed-enter handling
  must mark affected backlog/SQ state rather than assume per-op
  results (the `backlog` mutex already exists for SQ-full overflow).

Prior art: compio (`submit_auto`/`submit_and_wait` at driver `poll`)
and monoio (`inner_park` -> `submit_and_wait(1)`) both run without
SQPOLL and batch at the park/poll boundary; OC's `do_select` is the
same boundary.

### 3.2 Mechanism B — caller-side coalescing buffer (opt-in facility)

For producers that generate many small records and control their own
flush semantics, core provides a **write-combining buffer**:

```text
core::io::batch (name TBD):
  per-owner buffer (per-coroutine TLS for log; explicit object for
  other callers) of formatted bytes
  append(bytes) -> maybe_full
  flush() -> issues the buffered bytes as write/writev/sendmsg through
             the normal dispatch chain, then suspends the caller
             coroutine until completion (io_uring) or blocks
             (NIO/Raw fallback); when dispatch is bypassed or reentrant
             it falls back to the fn-pointer Raw write instead
```

- The flush is an ordinary dispatched write of N records' worth of
  bytes — one SQE, one CQE, one suspend/resume for the whole batch.
- Context rules match the dispatch layer's two predicates: a flush on a
  foreign thread (`is_bypass()`) skips facade/completion dispatch and
  goes through NIO to Raw without suspending; a flush issued while
  `is_reentrant()` (nested inside an active dispatch frame) must not
  re-enter dispatch and uses the fn-pointer `write_all` fallback.
  Neither case may submit an SQE from outside the loop-owning coroutine
  dispatch path.
- `writev`/`sendmsg` is used when buffered segments are non-contiguous;
  contiguous append buffers collapse to a single `write`.
- Flush triggers are the caller's contract, but the facility provides
  the standard set: buffer-full, pre-suspend (before the owner's next
  unrelated suspension), owner-termination, explicit `flush()`.
- **Opt-in only**: arbitrary `write(2)` callers cannot be transparently
  buffered (§2). The facility is an API producers call, not a detour
  the hook installs.

### 3.3 Platform coverage

- **Linux + io_uring**: both mechanisms apply. Mechanism A is pure
  submission-path work in `core/src/io/operator/linux`; Mechanism B
  flushes through the existing `impl_io_uring_write!` family.
- **Linux without io_uring**: Mechanism A is moot (NIO has no submit
  batch). Mechanism B still pays off — one `write(2)` per batch
  instead of per record — with the flush degrading to a synchronous
  NIO/Raw write.
- **Windows**: Mechanism A analogue is batching `WriteFile`/
  `WSASend` overlapped submissions onto fewer `GetQueuedCompletionStatus`
  wakeups — lower value, deferred. Mechanism B works today over
  `WriteFile` fn-pointers (synchronous, per RFC 0009 §3.7) and upgrades
  to IOCP-overlapped writes when fileio-part2's Windows half lands.
- **Unhooked syscalls**: cannot be intercepted, so they participate
  only through Mechanism B's explicit API — which is fine, because the
  producers that benefit (OC-internal writers like log) are exactly
  the ones that can call it.

### 3.4 Ordering and correctness rules

- Mechanism A never reorders: SQEs enter the ring in dispatch order;
  per-fd kernel ordering is preserved because submission order is
  preserved.
- Mechanism B callers must flush before any operation that could
  observe the pending bytes on the same fd: reads, `lseek`+read,
  `sendfile`/`copy_file_range`, `fsync`, `mmap`-visible writes are the
  standard hazard list. The facility documents this; per-fd pending
  state can enforce it mechanically (flush-on-conflicting-op) as a
  follow-up.
- Partial writes: flush loops remaining bytes through the same
  dispatch path (bounded, same discipline as RFC 0009 §3.8); the
  fn-pointer fallback uses the same bounded `write_all` continuation.
- Loss semantics: buffered bytes not yet flushed are the producer's
  responsibility — for log, RFC 0009's "only `trace!`-class records
  may be buffered" rule bounds the blast radius; `error!` and above
  bypass the buffer entirely.

### 3.5 Candidate consumer (deferred): RFC 0009 `trace!` flush

RFC 0008's Mechanism B is motivated by one concrete workload: with
`debug` enabled, per-syscall facade `trace!` lines and entity probes
emit records at rates where per-record `write(2)` dominates. RFC 0009
is deferred/low-priority and may not be scheduled after this RFC; if
it is, the log module would use the facility as follows (details live
in the log RFCs, not here):

- `trace!` records append to a per-coroutine buffer (TLS, lazily
  allocated, ~8 KiB proposed);
- flush triggers: buffer full, pre-suspend, coroutine termination, plus
  explicit flush;
- each safe-point flush is one dispatched write of the whole batch —
  suspending under io_uring so sibling coroutines run, or one blocking
  `write(2)` without it; a buffer-full flush while `is_reentrant()` is
  true uses the fn-pointer `write_all` fallback and never dispatches, and
  a flush on a foreign thread (`is_bypass()`) skips facade/completion
  layers and lands on the NIO/Raw path;
- `error!`/`warn!`/`info!` never buffer (RFC 0009 §3.6/§3.8 rationale:
  steady-state channel must stay synchronous and crash-visible).

Any future high-volume internal writer (metrics dumps, diagnostics,
structured event logs) gets the same amortization by calling the same
facility — that is the point of putting it in `core::io`/`core::syscall`
rather than inside `core::log`.

### 3.6 Testing

- Mechanism A: multi-coroutine write storm asserting `io_uring_enter`
  count ≪ op count (strace or enter-count instrumentation); per-op CQE
  delivery unchanged; ordering vs. same-fd reads preserved; submit
  errors surfacing at enter time handled per §3.1.
- Mechanism B: buffer append/flush boundaries, oversized record,
  partial-write continuation, flush-on-conflicting-op, degradation when
  `is_reentrant()` (fn-pointer fallback, no dispatch) or `is_bypass()`
  (foreign thread, NIO/Raw, no SQE).
- Mechanism B tests use a synthetic writer so they do not depend on
  RFC 0009. If RFC 0009 is later scheduled: `trace!` flood under io_uring
  shows batched SQEs and coroutine progress during flush; without
  io_uring shows single `write(2)` per batch.
- `RUST_TEST_THREADS=1` per repo rules.

## 4. Open questions

1. **Mechanism A priority**: with SQPOLL removed, lazy `enter` is no
   longer an optimization but a correction — every op currently pays a
   syscall it does not need. Proposal: land A first (it is a small,
   well-understood change: drop the per-op `submit()`, keep enter at
   the existing `do_select`/SQ-full/ordering-flush points), then B.
2. **Flush-on-conflicting-op enforcement**: documentation-only for v1,
   or per-fd pending-write tracking that auto-flushes before reads/
   lseek/fsync on the same fd? The latter is more code but removes a
   footgun for future consumers.
3. **API shape**: free functions in `core::io`, a `BatchWriter` object
   owning its buffer, or both (TLS shortcut + explicit object)?
4. **Windows Mechanism A**: worth doing at all, or is B + IOCP file
   writes sufficient?
5. **Buffer sizing/location**: facility-owned default (8 KiB?) vs
   caller-configurable; whether the buffer lives in TLS or is
   explicitly owned changes the API surface.
