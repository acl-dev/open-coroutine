# RFC 0002: FD Kind Table — Extended Kinds, Capability Flags, and First-IO Classification

- Status: draft / design
- Audience: implementation agents and reviewers
- Scope: Unix fd classification and metadata in `core/src/common/fd`
  (replacing the `SOCKETS` cache with a direct-indexed kind/flags table),
  `core/src/syscall/unix`, `hook/src/syscall/unix.rs`; prerequisite for
  file-IO dispatch (fileio-part2)
- Related: AGENTS.md "Operator and hooked Winsock APIs", BUGS.md B19
  (Unix hook coverage / cache-only socket metadata), TODO.md file-io items

## 1. Goal

OC will accelerate IO for two fd classes — **network** (sockets) and
**local disk files** — and must route everything else conservatively. Every
dispatched `read`/`write`/`recv`/`send`/`pread`/`pwrite`-family call needs
to answer two independent questions:

1. **What is this fd?** (intrinsic kind, from `fstat` or a creation hook)
2. **What is true about this fd right now?** (capability / in-flight flags:
   can the current poller monitor it; is an io_uring op in flight; has
   io_uring been proven unsupported for it)

Current master only answers a boolean ("was this fd seen on a hooked socket
creation path?"). This RFC replaces that with one atomic byte per fd:

```text
fd -> { KIND, EVENTABLE, URING, URING_NA }
```

### Non-goals

- **Windows**: HANDLEs are not an fd space; `GetFileType` or creation-time
  tracking is a separate design. Unix-only. The Windows half of
  `core/src/common/fd` (`SystemFd` over `HANDLE`, `DashSet`/`DashMap`
  socket/timeout caches) stays as-is.
- No engine-policy bits in the fd table (ACL's `KEEPIO`/`ONESHOT` are event
  loop configuration, not fd properties).
- No change to dispatch semantics, syscall return values, or the
  Facade -> Iocp -> Nio -> Raw chain shape.
- File-IO acceleration itself (wiring `File` dispatch to io_uring and
  deciding concurrent-op serialization) is fileio-part2's deliverable. This
  RFC lands the table, classification/probing, and the flag API/contract
  those paths consume.

## 2. Current state on master

The current tree (branch `master`) already has a `core/src/common/fd` module,
but its storage and semantics differ from the original draft of this RFC:

- `core/src/common/fd/mod.rs` keeps four independent
  `DashSet`/`DashMap` caches keyed by `SystemFd`:
  `SOCKETS`, `NON_BLOCKING`, `SEND_TIME_LIMIT`, `RECV_TIME_LIMIT`.
  `is_socket(fd)` is a pure cache lookup — it never probes the kernel.
- Socket metadata is populated only by hooked paths:
  `socket`/`socketpair`/`accept`/`accept4` record `set_is_socket`,
  `dup*`/`fcntl(F_DUPFD*)` call `duplicate_fd`, `close` calls `remove_fd`,
  `fcntl(F_GETFL/F_SETFL)` and `ioctl(FIONBIO)` update non-blocking state,
  `setsockopt(SO_*TIMEO)` updates the timeout caches.
- `hook/src/syscall/unix.rs` already interposes `socket`, `socketpair`,
  `accept`/`accept4`, `close`, `dup`/`dup2`/`dup3`, `fcntl`, `ioctl`,
  `connect`, `listen`, `shutdown`, `recv*`/`send*`, `read*`/`write*`,
  `poll`, `stat`/`fstat`/`fstatat`, and the `syscall()` router in
  `core/src/syscall/unix/syscall.rs` routes the corresponding `SYS_*`
  numbers into the same chains. `pipe`/`pipe2`, `eventfd*`, `timerfd_create`,
  `signalfd*`, `inotify_init*`, `epoll_create*`, `open*`, and
  `close_range`/`closefrom` are **not** hooked.
- The NIO macros in `core/src/syscall/unix/mod.rs` gate on
  `common::fd::is_socket(fd)`; non-sockets fall through to Raw.
  `WriteSyscallFacade` in `core/src/syscall/unix/write.rs` explicitly
  bypasses all layers to Raw when `!is_socket(fd)`.
- The io_uring layer (`core/src/io/event_loop.rs::impl_io_uring!` +
  `core/src/io/operator/linux/mod.rs`) has per-op io_uring implementations
  (`read`/`write`/`pread`/`pwrite`/`readv`/`writev`/`fsync`/etc.) and
  process-wide opcode support probes (`PROBE` + `support!`), with
  completion resolution keyed by per-op `token` into `syscall_wait_table`.
  There is no per-fd kind routing, no per-fd unsupported verdict, and no
  in-flight marker.

Consequences:

1. **Cache-only classification is incomplete.** Fds inherited from the
   parent, created by unhooked calls (`open*`, `pipe*`, `eventfd*`,
   `SCM_RIGHTS`, raw `syscall(2)`), or otherwise not observed at creation
   are treated as non-sockets forever — BUGS.md B19 records this.
2. **There is only socket-vs-not-socket.** `is_socket()` cannot tell a
   regular file from a pipe or device, so fileio-part2 has no routing
   decision to consume.
3. **No place for capability state.** `EVENTABLE` is absent; there is no
   per-fd state to express "io_uring op in flight" or "io_uring proven
   unsupported here", and the global opcode probes do not capture
   per-fd/filesystem refusals.

## 3. Design

### 3.1 The table

Direct-indexed, **not** a hash map: fds are dense small integers bounded by
`RLIMIT_NOFILE`.

```rust
// concept
static FD_KINDS: /* growable */ Vec<AtomicU8>   // slot fd -> kind | flags

// u8 layout — kind in low bits, capabilities as orthogonal flags:
//   bits[2:0]  KIND     : 0=Empty  1=Socket  2=File  3=Pipe
//                         4=Char   5=Other   6=Internal  7=reserved
//   bit  3     EVENTABLE: current poller/engine accepts this fd (see §3.7)
//   bit  4     URING    : io_uring op in flight for this fd (see §3.7)
//   bit  5     URING_NA : io_uring not available (unsupported) for this fd;
//                         sticky raw fallback
//   bits[7:6]  reserved
```

Kind values:

| Kind | POSIX source / creation | Routing |
|---|---|---|
| `Empty` | never classified / invalidated | first dispatch IO probes |
| `Socket` | `S_ISSOCK`, `socket`/`socketpair`/`accept`/`accept4` | existing NIO/completion socket path |
| `File` | `S_ISREG \| S_ISDIR \| S_ISBLK` (ACL's seekable `TYPE_FILE`) | file path (fileio-part2); `URING`/`URING_NA` decide io_uring vs Raw |
| `Pipe` | `S_ISFIFO`, `pipe`/`pipe2` | Raw; `EVENTABLE` recorded for future poll support |
| `Char` | `S_ISCHR` (tty, `/dev/null`, ...) | Raw; `EVENTABLE` recorded |
| `Other` | fstat succeeded but none of the above (eventfd/timerfd/signalfd/anon inode/epoll/memfd is `File`) | conservative Raw fallback |
| `Internal` | runtime-owned fd (loop waker, sync primitives), tagged by the runtime | Raw / must not be accelerated |
| reserved | never stored | — |

Kind is a **routing class**, not a full POSIX file-type taxonomy: `File`
keeps ACL's grouping of seekable file-like objects (`REG`/`DIR`/`BLK`) so
one probe permanently settles the path; `Pipe` and `Char` stay distinct
because they are common non-accelerated fds with different eventability
characteristics; `Other` is the determined-other bucket; `Internal` exists
so runtime-owned fds can never be mistaken for user fds.

**`Internal` in detail.** `Internal` is an ownership/routing class, not a
POSIX file type: an `Internal` fd is usually a pipe/eventfd/anon-inode in
`st_mode` terms, but it is created and owned by the runtime (event-loop
wakeup, sync wait/timer notification) and must never be treated as a user
fd or accelerated. ACL carries the equivalent `TYPE_INTERNAL` bit in its
`FILE_EVENT::type` for its sync fds (`sync/sync_waiter.c`,
`sync/sync_timer.c`) to exclude them from user-waiter bookkeeping and hook
paths.

- Populated only by explicit tagging at the runtime's own fd creation site:
  record kind `Internal` (and `EVENTABLE` when the fd is a pollable
  notification fd). Dispatch always routes it to Raw regardless of flags;
  `URING`/`URING_NA` are not meaningful for `Internal` fds.
- `fstat` cannot infer ownership — an eventfd created by user code is user
  `Other` — so tagging is the only producer. A missed tag is not a
  correctness bug; the fd just falls back to the normal `Pipe`/`Other`
  probe path.
- Current master has no OC-owned fd creation site that tags `Internal`
  yet; the kind value is defined so runtime-owned creators can tag going
  forward (see open question 4). Runtime fds created inside dependencies
  (e.g. a selector's internal waker fd) stay `Empty` and classify via the
  normal probe.
- Because kind is mutually exclusive, an `Internal` fd does not retain its
  POSIX subtype; no consumer needs it since `Internal` is never accelerated
  or exposed through routing.

- `Empty(0)` = never classified; distinct from `Other` on purpose: `Other`
  is a *determined* class ("probed, and it is neither socket, file, pipe,
  nor char device"), while `Empty` means "not yet classified". Conflating
  them would either skip probing for `open`-family fds or re-probe pipes
  forever.
- Capability flags are independent bits OR'd alongside the kind. Kind
  transitions never touch flags except on invalidation.
- Grow-on-demand up to a cap; `fd >= cap` or allocation failure -> skip the
  table and classify per-call (same cost as a fresh probe, still correct).
- Lookups are `AtomicU8` load/store — no locks on the read path.
- Transitions: `Empty -> {Socket, File, Pipe, Char, Other, Internal}` on
  classify; `* -> 0` (Empty, all flags cleared) on invalidation — fd reuse
  must re-classify *and* re-prove accelerator eligibility from scratch.
- Windows keeps its existing `common::fd` implementation. The new table and
  its accessors are Unix-only (`#[cfg(unix)]`).

**Per-core-instance caveat**: the hook DLL embeds its own copy of core, so
the DLL's table and the exe's table are distinct. All hooked dispatch runs
inside the DLL's core copy (interposed symbol -> DLL detour -> DLL
`core::syscall`), so producers and consumers are the same instance. The
exe-side copy may stay empty; direct use there resolves by probing and
stays correct. Document in the module comment.

### 3.2 Classification: whitelist first, probe once on first IO

Whitelist-first: creation syscalls that *know* their product's kind write
the table eagerly; everything else starts `Empty` and is classified by a
**single `fstat` on the first dispatched IO** — not on every lookup.

```text
fd_kind(fd):
  slot = table[fd] (if fd in range)
  kind = slot.kind()
  if kind != Empty -> return kind              // determined: zero syscalls
  fstat(fd):
    ok && S_ISSOCK                      -> store Socket (+ EVENTABLE)
    ok && (S_ISREG|S_ISDIR|S_ISBLK)     -> store File   (+ EVENTABLE iff io_uring backend)
    ok && S_ISFIFO                      -> store Pipe   (+ EVENTABLE)
    ok && S_ISCHR                       -> store Char   (+ EVENTABLE)
    ok (anything else, e.g. anon inode) -> store Other  (+ EVENTABLE iff empirical probe succeeds)
    error (EBADF)                       -> return Other (not stored; fd may be reused)
```

Why the probe exists at all: `open`/`openat`/`openat2`/`creat` are the
*only* creators of most `File` fds, but they can also produce FIFOs and
devices; the creator genuinely cannot know. `fstat` is the unambiguous
classifier. One probe per fd lifetime is the entire steady-state cost and it
only runs on the dispatch path.

Storing `Other` results matters: without it every `read`/`write` on a pipe
or eventfd would re-`fstat` forever. `Empty` vs `Other` (§3.1) is what makes
"probe once" possible.

Notes carried over from ACL lib_fiber (`event.c::event_checkfd`):

- The probe classifies a **tri-state result**: determined route
  (`Socket`/`File`/`Pipe`/`Char`/`Other`), invalid fd (`EBADF` — not
  stored), and the empirical capability verdict (`EVENTABLE`). The tri-state
  is an internal detail of classification; `fd_kind()` exposes the kind.
- **`EVENTABLE` is engine-relative**, not purely a function of `st_mode`:
  - `Socket`, `Pipe`, `Char`: eventable (ACL's `S_ISCHR | S_ISFIFO |
    S_ISSOCK -> TYPE_SPIPE | TYPE_EVENTABLE` branch).
  - `File`: eventable only when the completion-capable io_uring backend is
    active (ACL: `TYPE_FILE | TYPE_EVENTABLE` under io_uring); not eventable
    under epoll/selector-only builds.
  - `Other`: empirical probe — try to register the fd with a poller and
    remove it; success -> set `EVENTABLE`, failure -> leave clear.
- The empirical probe must not disturb or suspend the coroutine event loop
  and must not call hooked names by name. Implement it in
  `core/src/common/fd/unix.rs` over the original syscall statics in
  `core/src/common/constants/unix.rs` (add `epoll_ctl` / kqueue statics as
  needed): a lazily created, process-private probe poller (epoll fd on
  Linux; kqueue on macOS/BSD) with ADD-then-DEL on the target fd, not the
  coroutine `EventLoop`'s selector. The probe is idempotent and only runs
  on the first IO of an `Other` fd that was not created by a whitelisted
  hook.
- Backend stability: in OC the completion backend is process-global and
  chosen by build feature + kernel version (`completion_io` on Linux, then
  `io::operator::support_io_uring()`); `EventLoop::adapt_io_uring` always
  uses io_uring when that is true. So a per-process `EVENTABLE` verdict is
  stable for the process lifetime. If backend selection ever becomes
  per-loop/per-thread, `EVENTABLE` must become engine-tagged or be probed
  per engine.
- ACL resets its cached type to `NONE` after 50 consecutive `EAGAIN`
  retries to self-heal a wrong `File` (non-eventable) verdict. Our fstat
  classification is unambiguous, so that retry mechanism is not part of
  this RFC; hook coverage + invalidation is the correctness guarantee.

### 3.3 Creation hooks — whitelist

Only creators whose product kind is *statically known* write the table on
success (`ret >= 0`):

- `Socket`: `socket`, `socketpair` (both fds), `accept`, `accept4`.
  (Already populate `set_is_socket` on master; switch those call sites to
  record kind `Socket` + `EVENTABLE`.)
- `Pipe`: `pipe`, `pipe2` (both fds) -> `Pipe | EVENTABLE`. These need new
  detours/chains (listed in `hook/src/syscall/unix.rs` and routed via
  `syscall()` where a `SYS_pipe*` arm exists).
- `Other`: `eventfd`, `eventfd2`, `timerfd_create`, `signalfd`,
  `inotify_init*` -> `Other | EVENTABLE` (known pollable);
  `epoll_create*` -> `Other` without `EVENTABLE`. Also need new detours.
- `Internal`: runtime-owned fd creation sites tag `Internal | EVENTABLE`
  where the runtime creates a loop waker / sync notification fd. The kind
  value is defined now; sites that do not tag stay `Empty` and probe.
- Ambiguous creators write **nothing** (stay `Empty`):
  - `open`, `openat`, `openat2`, `creat` — may yield file/fifo/device;
    resolved by the first-IO probe.
  - `memfd_create` — produces `S_ISREG`, so the probe classifies it
    `File`.
  - `dup`/`dup2`/`dup3`/`fcntl(F_DUPFD*)` are not creators — they copy
    the source slot verbatim (§3.4).
- `SCM_RIGHTS`-received fds, `syscall(2)` products, and io_uring-internal
  fds need no special handling — all start `Empty` and resolve via the
  first-IO probe.

NIO macros (`impl_nio_read!` etc.) and `WriteSyscallFacade` should continue
to gate on `is_socket(fd)`, which becomes `fd_kind(fd) == Socket`; on a
cache miss of a previously unrecognized socket, the first dispatched IO now
classifies it as `Socket` and takes the socket path instead of silently
falling back to Raw forever. For the pre-existing hooked creation paths the
responsibility moves to the unified slot write.

### 3.4 Invalidation hooks (correctness-critical)

Without these the table goes stale on fd reuse and is *worse* than probing:

- **`close(fd)`**: reset slot to `Empty` (whole byte 0) — the fd number may
  be reused by an unrelated creator, so the next tenant must classify and
  re-prove flags from scratch. Already detoured on master
  (`NioCloseSyscall` calls `remove_fd`); `remove_fd` must clear the unified
  slot (and still drop the other caches).
- **`dup`, `dup2`, `dup3`**: new fd shares the open file description ->
  copy source slot verbatim (including `Empty` and all flags).
  `dup2`/`dup3` first reset the *target* fd's slot to `Empty` (the call
  closes it). Already wired via `duplicate_fd`/`remove_fd`.
- **`fcntl(fd, F_DUPFD | F_DUPFD_CLOEXEC, ...)`**: same copy semantics
  (already wired).
- **`close_range` / `closefrom` / `pidfd_getfd` (linux)**: rare; either
  hook them or explicitly document as unsupported-under-OC. A missed
  invalidation is a correctness bug, so "defer" means "declare".

### 3.5 Consumers

- `is_socket(fd)` -> `fd_kind(fd) == Socket`; identical contract (false on
  invalid fd, but now also true for sockets that were never seen by a
  creation hook, after first dispatched IO).
- New accessors for fileio-part2 and future poll work:
  - `fd_kind(fd) -> FdKind` (kind bits)
  - `fd_caps(fd) -> FdCaps` / `fd_has_cap(fd, cap)` (flag bits)
  - set/clear helpers for `URING` / `URING_NA` (and `EVENTABLE` on probe)
  - `pub(crate)` suffices for the accessors (fileio-part2 lives in the same
    crate); `is_socket` stays as-is.
- Routing contract:
  - `Socket` -> existing NIO/completion path.
  - `File` -> file path (io_uring vs Raw decided by `URING`/`URING_NA`
    per §3.7).
  - `Pipe`/`Char`/`Other`/`Internal` -> conservative Raw fallback
    (unchanged behavior for non-sockets today).
  - `EVENTABLE` records whether the current poller/engine accepts the fd;
    it is populated for all classified fds and exposed through
    `fd_has_cap`, ready for a future poll/eventable integration. It does
    not by itself change dispatch in this RFC.
- `is_blocking`/`set_non_blocking`/`send_time_limit`/`recv_time_limit`:
  unchanged — they query flags/options, not kind; remain in their existing
  caches (`NON_BLOCKING`, `SEND_TIME_LIMIT`, `RECV_TIME_LIMIT`).

### 3.6 Threading / reentrancy

- Table access is atomic load/store only — safe inside dispatch, inside
  `ReentrantGuard` windows, and from signal-adjacent contexts.
- No allocation on lookup; table growth allocates only on the
  creation-hook/lazy-fill path, never per-IO.
- The classification probe (first IO on an `Empty` fd, or the empirical
  `Other` poller probe) uses the original syscall entry points from
  `common::constants::unix` — never the hooked symbols - and does not
  enter the syscall facade, so it is safe under the dispatch path's
  reentrancy guards.
- The consumer thread (if the log RFC's lands first) is irrelevant here;
  this table is only touched from syscall dispatch paths.

### 3.7 Capability flags

Flag bits record **per-fd capability and per-operation state**, not general
metadata:

- **`EVENTABLE` (bit 3)** — populated at classification (§3.2): static for
  `Socket`/`Pipe`/`Char`; backend-dependent for `File` (set only when the
  io_uring backend is active); empirical for `Other` via the poller
  ADD/DEL probe. Sticky for the fd's lifetime and cleared only by
  invalidation. No dispatch behavior changes on this bit in this RFC; it
  is the flag future poll support and `Unknown`-split work will consume.
- **`URING` (bit 4) — single in-flight marker for the File path.**
  - Lifecycle:
    1. Dispatch on a `File` fd checks `URING_NA` first (set -> Raw), then
       atomically tests-and-sets `URING`. If it was clear, submit the SQE
       (read/write/fsync/... depending on the dispatched op) and wait for
       completion as the file path requires. If `URING` is already set, do
       not submit a second accelerated op; the concurrent-op policy
       (queue, serialize, or fall back to Raw) is fileio-part2's decision.
    2. On CQE delivery for that fd, the completion callback clears `URING`
       before handing the result back; an unsupported-class error also sets
       `URING_NA` (below). Success (`res >= 0`, byte count) or ordinary
       `-errno` resumes the waiting coroutine with raw-syscall return
       semantics.
  - Not used by the existing socket io_uring path in this RFC: socket
    dispatch continues through the per-op token/`syscall_wait_table`
    mechanism in `EventLoop::impl_io_uring!`; `URING` is a file-path flag.
    Completion identification is still by per-op token, not by this bit —
    the bit's job is per-fd in-flight exclusion/dispatch state shared
    between dispatch and completion.
  - Single-bit consequences: simultaneous read+write or two writes on the
    same fd cannot both be marked in flight; the second dispatch sees
    `URING` set and must take fileio-part2's policy. ACL instead keeps
    separate reader/writer contexts and busy bits
    (`FILE_EVENT::reader_ctx`/`writer_ctx`, `EVENT_BUSY_READ`/`WRITE`) and
    can allocate an extra `FILE_EVENT`; we deliberately chose one bit for
    now.
  - Failure modes: a lost CQE leaves `URING` stuck — a cancellation/loss bug
    to fix at the io_uring layer, not something this table papers over. A
    `close`/invalidation while an op is in flight resets the byte to 0; a
    late CQE for the old open file description must not clear/set flags on
    a new tenant that received the same fd number — fileio-part2 must
    cancel or track in-flight ops across close/reuse (e.g. cancel on close
    or a generation check), otherwise a stale completion can clobber the
    new tenant's `URING`/`URING_NA`.
- **`URING_NA` (bit 5, "NA" = not available) — sticky per-fd
  disqualification.**
  - Set only from completion feedback: when a CQE for this fd reports
    `-EINVAL` or `-EOPNOTSUPP` (the "op/filesystem unsupported for this
    fd" class). Ordinary IO errors — `-EAGAIN`, `-EIO`, `-EINTR`,
    `-EPIPE`, `-ENOSPC`, `-EBADF`, short counts — are real operation
    outcomes and must NOT set it; otherwise one transient error would
    disable acceleration forever.
  - `-EINVAL` is overloaded (also returned for bad arguments such as an
    invalid buffer or flag); treating it as unsupported assumes the
    dispatch path submits only validated arguments. `-EOPNOTSUPP` is
    unambiguous; the trigger classification stays centralized in the file
    path so `-EINVAL` can be narrowed later if needed.
  - Precedence/lifecycle: dispatch checks `URING_NA` before `URING`; once
    set, no SQE is submitted and the fd goes Raw permanently. It is sticky
    across raw operations and `dup*` copies (same open file description /
    filesystem), cleared only by invalidation (`close` -> whole byte 0) or
    an explicit reset API. Kind transitions never set or clear it.
  - Relationship to `EVENTABLE`: orthogonal — `EVENTABLE` says the poller
    accepts the fd; `URING_NA` says io_uring op submission is unsupported
    for that fd. A `File` can be `EVENTABLE` under the io_uring backend yet
    become `URING_NA` after a specific unsupported op. Both are sticky
    lifetime verdicts and both reset on `close`.
  - The existing global opcode probes (`operator::linux::PROBE` /
    `support!`) stay as a coarse initialization gate; `URING_NA` captures
    per-fd or per-filesystem refusals the global probe cannot see.
- **Kind transitions never touch flags** except invalidation: fd reuse
  resets the whole byte to 0, so a recycled fd number starts with no
  in-flight state and no disqualification.

### 3.8 Prior art: ACL lib_fiber

The extended layout follows lessons from ACL's `lib_fiber` (`event.h`,
`event.c::event_checkfd`, `event.c::event_add_read`/`event_add_write`):

- ACL stores kind and capability in one bitmask on `FILE_EVENT::type`:
  `TYPE_SPIPE`/`TYPE_FILE`/`TYPE_BADFD` (kind), `TYPE_EVENTABLE`
  (capability), `TYPE_INTERNAL` (runtime marker),
  `TYPE_KEEPIO`/`TYPE_ONESHOT` (engine policy). OC keeps the kind +
  capability split, extends kind granularity (OC must distinguish `Socket`
  from `Pipe`/`Char`/`Other`, which ACL merges into `SPIPE`), keeps
  `Internal` as a kind, and deliberately drops engine-policy bits from the
  fd table.
- ACL probes lazily on first wait (`type == TYPE_NONE`), caches the
  result, returns a tri-state (eventable / non-eventable direct-IO / bad
  fd), and uses an empirical poller add/del probe for anonymous fd types
  that `fstat` cannot settle. OC adopts the same lazy-probe + empirical
  `EVENTABLE` approach, with `fstat` as the primary classifier.
- ACL's `TYPE_FILE` is also used by its io_uring completion handler to
  advance file offsets on read/write CQEs; that file-IO semantics work is
  out of scope here and belongs to fileio-part2.

## 4. Testing

- Unit (unix):
  - Creation hooks: `socket`/`accept`/`accept4`/`socketpair` (both fds) ->
    `Socket` immediately; `pipe`/`pipe2` (both ends) -> `Pipe`; `eventfd*`/
    `timerfd_create`/`signalfd`/`inotify_init*` -> `Other` with
    `EVENTABLE`; `epoll_create*` -> `Other` without `EVENTABLE`.
  - Lazy probe: `open` a regular file -> slot stays `Empty` until first
    dispatched IO, then `File`; pipe/FIFO created via unhooked path ->
    `Pipe`; `/dev/null` -> `Char`; unhooked `eventfd`/`epoll_create` via
    raw syscall -> `Other` (empirical probe sets/clears `EVENTABLE`
    accordingly); EBADF fd -> returns `Other` and slot remains `Empty`.
  - Invalidation/copy: `dup*` and `fcntl(F_DUPFD*)` copy the whole slot
    (kind + flags verbatim); `dup2`/`dup3` reset the target slot first;
    `close` resets to 0 and reusing the fd number reclassifies from
    `Empty` with no stale flags.
  - Flags: API set/clear for `URING`/`URING_NA`; unsupported errno sets
    `URING_NA`, `EAGAIN`/`EIO` do not; `URING_NA` stays sticky across
    reads/writes and clears on close+reuse; `EVENTABLE` for `File` is set
    under the io_uring backend and clear under selector-only builds.
  - Concurrency/stress: parallel create/close churn asserting no stale
    kind or flags survive fd reuse.
- Regression: `socket_co_*`/`select_co`/file tests unchanged
  (`is_socket` semantics preserved); a socket fd that bypassed creation
  hooks becomes `Socket` on first dispatched IO (improves BUGS.md B19).
- Feature matrix: Linux `completion_io` and default selector-only feature
  sets (differ in `File` + `EVENTABLE`), macOS local check; Windows
  unaffected. WSL Linux per `oc-selftest`.

## 5. Open questions

1. Table sizing: grow to `min(RLIMIT_NOFILE, hard_cap)` lazily vs fixed
   cap with fstat fallback beyond it. Proposal: grow on demand, hard cap
   4 Mi slots (~4 MB of atomics; u8 slots).
2. `close_range`/`closefrom`/`pidfd_getfd`: hook now, or declare
   unsupported under OC? Recommendation: hook `close_range`/`closefrom`
   (one detour each); `pidfd_getfd` can defer with a doc note.
3. API surface: `fd_kind()`/`fd_caps()`/`fd_has_cap()` `pub(crate)` or
   `pub`? `pub(crate)` suffices unless external users need them.
4. `Internal` kind population: which runtime-owned fd creation sites
   (loop waker, sync primitives) will tag it in this round vs. leave the
   kind value unused until a later change? Sites that do not tag simply
   resolve through the probe.
5. macOS/BSD `EVENTABLE` empirical probe: confirm the kqueue-based
   ADD/DEL probe is in scope for this RFC (Linux `epoll_ctl` probe is the
   primary implementation).
