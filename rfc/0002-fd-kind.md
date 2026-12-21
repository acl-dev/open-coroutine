# RFC 0002: FD Kind Table — Socket / File / Unknown Classification

- Status: draft / design
- Audience: implementation agents and reviewers
- Scope: `core/src/syscall/unix` fd classification (`is_socket` and callers),
  `hook/src/syscall/unix.rs` (socket-family detour coverage), fd-lifecycle
  hooks (`close`, `dup*`, `fcntl`), prerequisite for file-IO dispatch
  (fileio-part2)
- Related: AGENTS.md "Operator and hooked Winsock APIs", BUGS.md B9
  (IOCP data plane), TODO.md file-io items

## 1. Goal

OC accelerates IO for exactly two fd classes: **network** (sockets) and
**local disk files**. Every dispatched `read`/`write`/`recv`/`send`/
`pread`/`pwrite`-family call must first answer: *which path does this fd
take?*

Today that answer costs a syscall: `is_socket()` (`syscall/unix/mod.rs`)
runs `fstat` + `S_ISSOCK` on **every** NIO-layer IO operation. This RFC
replaces it with a process-wide fd→kind table:

```text
fd -> { Unknown, Socket, File }
```

Three real classes, not a transient state:

- `Socket` -> network path: coroutine NIO / completion-IO (event loop,
  io_uring/IOCP socket ops)
- `File`   -> local-disk-file path: file-IO dispatch (io_uring / IOCP file
  ops, per fileio-part2)
- `Unknown`-> everything else: pipes, FIFOs, devices, eventfd/timerfd/
  signalfd, epoll fds, memfd, and anything not positively classified.
  Conservative fallback — same treatment non-sockets get today (Raw
  layer), i.e. OC does not accelerate these.

`is_socket(fd)` keeps its exact current semantics (false on invalid fd);
only the mechanism changes.

### Non-goals

- **Windows**: HANDLEs are not an fd space; `GetFileType` or
  creation-time tracking is a separate design. Unix-only.
- No finer kinds (no `Pollable`/`EventFd`/`Pipe` split). `Unknown` is the
  deliberate "not accelerated" bucket.
- No change to dispatch semantics, syscall return values, or the
  Facade -> Iocp -> Nio -> Raw chain shape.

## 2. Current problems

1. **Per-call `fstat` in the hot path.** `is_socket` runs inside
   `impl_nio_read!`/`impl_nio_write_buf!`/etc. on every dispatched IO —
   one extra syscall per user IO call, purely for classification.
2. **fileio-part2 needs the same decision anyway.** Routing fds to
   socket-NIO vs file-completion requires exactly this classification;
   building it as a one-shot boolean fstat does not scale.
3. `send_time_limit`/`recv_time_limit` already cache per-fd data in
   `DashMap`s (`SEND_TIME_LIMIT`/`RECV_TIME_LIMIT`) — fd-keyed caching
   is an established pattern in this codebase.

## 3. Design

### 3.1 The table

Direct-indexed, **not** a hash map: fds are dense small integers bounded
by `RLIMIT_NOFILE`.

```rust
// concept
static FD_KINDS: /* growable */ Vec<AtomicU8>   // slot fd -> kind | flags

// u8 layout — kind in low bits, capabilities as orthogonal flags:
//   bits[1:0]  KIND     : 0=Empty 1=Socket 2=File 3=Unknown
//   bit  2     URING    : io_uring op in flight for this fd (see §3.7)
//   bit  3     EVENTABLE: reserved — empirical "poller accepts this fd"
//   bit  4     URING_NA : io_uring proven unsupported; sticky raw fallback
//   bits[7:5]  reserved
```

Kind is a 2-bit field with four states; capabilities are independent
flag bits OR'd alongside it — the table answers "which path" (kind) and
"which accelerators are proven to work" (flags) in one atomic byte.

- `Empty(0)` = never classified; distinct from `Unknown` on purpose:
  `Unknown` is a *real, determined* class ("probed, and it is neither
  socket nor regular file"), while `Empty` means "not yet classified".
  Conflating them would either skip probing for `open`-family fds or
  re-probe pipes forever.
- `Unknown(3)` = determined-other: pipes, FIFOs, devices, eventfd/
  timerfd/signalfd, epoll fds — the conservative Raw-fallback bucket.
- Flag bits record live per-fd state (§3.7): `URING` marks an in-flight
  io_uring op; `URING_NA`/`EVENTABLE` are sticky capability verdicts.
  Kind transitions never touch them except on invalidation.
- Grow-on-demand up to a cap; `fd >= cap` or alloc failure -> skip the
  table and classify per-call (same cost as today, still correct).
- Lookups are `AtomicU8` load/store — no locks on the read path.
- Transitions: `Empty -> {Socket, File, Unknown}` on classify;
  `* -> 0` (Empty, all flags cleared) on invalidation — fd reuse must
  re-classify *and* re-prove accelerator eligibility from scratch.

**Per-core-instance caveat**: the hook DLL embeds its own copy of core, so
the DLL's table and the exe's table are distinct. All hooked dispatch runs
inside the DLL's core copy (interposed symbol -> DLL detour -> DLL
`core::syscall`), so producers and consumers are the same instance. The
exe-side copy may stay empty; direct use there resolves per-call and stays
correct. Document in the module comment.

### 3.2 Classification: whitelist first, probe once on first IO

The design is whitelist-first: creation syscalls that *know* their
product's kind write the table eagerly; everything else starts `Empty`
and is classified by a **single `fstat` on the first dispatched IO** —
not on every lookup.

```text
fd_kind(fd):                       // called from dispatch paths
  kind = table[fd]  (if fd in range)
  Socket|File|Unknown -> return kind        // determined: zero syscalls
  Empty/out-of-range ->
      fstat(fd):
        ok && S_ISSOCK -> store Socket, return Socket
        ok && S_ISREG  -> store File,   return File
        otherwise      -> store Unknown, return Unknown
        error (EBADF)  -> return Unknown (not stored; fd may be reused)
```

Why the probe exists at all: `open`/`openat`/`openat2`/`creat` are the
*only* creators of `File` fds, but they can also produce FIFOs and
devices — the creator genuinely cannot know. `fstat` is the only
unambiguous classifier. One probe per fd lifetime is the entire
steady-state cost, and it only ever runs on the dispatch path (already a
slow path relative to a table hit).

Storing `Unknown` results matters: without it every `read`/`write` on a
pipe would re-`fstat` forever. `Empty` vs `Unknown` (§3.1) is what makes
"probe once" possible.

### 3.3 Creation hooks — whitelist

Only creators whose product kind is *statically known* write the table on
success (`ret >= 0`):

- `Socket`: `socket`, `socketpair` (both fds), `accept`, `accept4`
- `Unknown`: `pipe`, `pipe2` (both fds), `eventfd`, `eventfd2`,
  `timerfd_create`, `signalfd`, `inotify_init*`, `epoll_create*`,
  `memfd_create` is *not* here — it produces `S_ISREG`, leave it `Empty`
  and let the probe classify it `File` if ever dispatched.

Ambiguous creators write **nothing** (stay `Empty`):

- `open`, `openat`, `openat2`, `creat` — may yield file/fifo/device;
  resolved by the first-IO probe.
- `dup`/`dup2`/`dup3`/`fcntl(F_DUPFD*)` are not creators — they copy the
  source slot verbatim (§3.4).

`SCM_RIGHTS`-received fds, `syscall(2)` products, and io_uring-internal
fds need no special handling — all start `Empty` and resolve via the
first-IO probe.

**Opportunistic fill (optional, cheap)**: any already-hooked syscall
that reveals kind as a side effect may record it — e.g. a successful
`getsockopt`/`getsockname`/`getpeername` on an `Empty` fd proves
`Socket`; a user-called `fstat`/`newfstatat` reveals `st_mode` directly.
This is white-box filling only: it must never add a syscall to a hot
path that does not already make one.

### 3.4 Invalidation hooks (correctness-critical)

Without these the table goes stale on fd reuse and is *worse* than
`fstat`:

- **`close(fd)`**: reset slot to `Empty` — the fd number may be reused by
  an unrelated creator, so the next tenant must classify from scratch.
  `close` has a `SyscallName` variant and a `constants::unix::close`
  static but is **not currently hooked** — this RFC adds the detour.
  (If fileio-part2 lands first and adds it, reuse that.)
- **`dup`, `dup2`, `dup3`**: new fd shares the open file description ->
  copy source slot verbatim (including `Empty`). `dup2`/`dup3` first
  reset the *target* fd's slot to `Empty` (the call closes it).
- **`fcntl(fd, F_DUPFD | F_DUPFD_CLOEXEC, ...)`**: same copy semantics.
- **`close_range` / `closefrom` / `pidfd_getfd` (linux)**: rare; either
  hook them or explicitly document as unsupported-under-OC. A missed
  invalidation is a correctness bug, so "defer" means "declare".

### 3.5 Consumers

- `is_socket(fd)` -> `fd_kind(fd) == Socket`; identical contract.
- New accessors for fileio-part2: `fd_kind(fd) -> FdKind` (kind bits)
  and `fd_caps(fd) -> FdCaps`/`fd_has_cap(fd, cap)` (flag bits). Routing:
  `Socket` -> existing NIO/completion path; `File` -> file path
  (io_uring vs Raw decided by `URING`/`URING_NA` per §3.7); `Unknown` ->
  conservative Raw fallback (unchanged behavior).
- `is_blocking`/`set_non_blocking`/`send_time_limit`/`recv_time_limit`:
  unchanged — they query flags/options, not kind.

### 3.6 Threading / reentrancy

- Table access is atomic load/store only — safe inside dispatch,
  inside `ReentrantGuard` windows, and from signal-adjacent contexts.
- No allocation on lookup; table growth allocates only on the
  creation-hook/lazy-fill path, never per-IO.
- The consumer thread (if the log RFC's lands first) is irrelevant here;
  this table is only touched from syscall dispatch paths.

### 3.7 Capability flags: in-flight op markers

Flag bits record **per-operation state**, not per-fd eligibility cache —
the byte answers "what is true right now about this fd", and dispatch +
completion callbacks cooperate through it.

Motivating case — `File` fd + `write` (completion IO). io_uring is
completion-based: dispatch submits an SQE, the **kernel** performs the
real write, and the result returns via CQE -> event loop callback. The
`URING` bit is the in-flight marker that lets the completion path
recognize "this callback is my io_uring write finishing":

```text
dispatch(write, fd), File kind:
  URING clear -> set URING, submit SQE(IORING_OP_WRITE)
  URING set   -> an op is already in flight for this fd
                 (concurrent-op policy is fileio-part2's concern:
                 queue it, serialize it, or fall back — TBD there)

kernel completes write -> CQE -> event loop callback:
  sees URING set -> this is the io_uring completion:
    deliver res to the coroutine exactly like a raw write(2)
    return value (res >= 0 byte count / res < 0 errno)
    clear URING
next write on same fd -> URING clear again -> repeat the cycle
```

Every accelerated `File` write goes through io_uring; the flag lives
only for the duration of one op and is cleared when its CQE is
delivered. It is not an eligibility cache — nothing is "proven once,
benefit forever".

Sticky disqualification is a separate, coarser concern: if the CQE
reports the op type as unsupported (`-EINVAL`/`-EOPNOTSUPP` class —
filesystem or fd io_uring cannot serve), retrying io_uring on every
subsequent write is pure waste. Recommend a second sticky bit
(`URING_NA`, bit 4 — within §3.1's reserved space) set on disproof and
cleared only by invalidation: `URING_NA` set -> Raw `write(2)` forever.
Ordinary IO errors (`-EAGAIN`, `-EIO`) must NOT set it — only
"unsupported" does. Whether fileio-part2 wants this bit or handles
fallback at a different layer is its call; the table has room either
way.

Properties:

- **The flag is correctness-relevant, not an optimization.** Without it
  the completion callback cannot distinguish an io_uring write CQE from
  other fd events; with it, completion delivery reuses the raw-write
  return path unchanged.
- **Set on submit, clear on CQE delivery** — the bit's lifetime is one
  op, bounded by the completion itself. If a CQE is ever lost the fd is
  stuck with `URING` set; that is a cancellation/loss bug to fix at the
  io_uring layer, not something this table papers over.
- **fd reuse resets everything**: `close` -> byte 0, so a recycled fd
  number starts with no in-flight state and no disqualification.

`EVENTABLE` (bit 3) is reserved, not implemented here: it exists so a
future RFC can split the `Unknown` bucket into "pollable-but-not-
accelerated" (pipes, eventfd — worth revisiting) vs "truly opaque"
without changing the table layout. Populating it would use ACL's
empirical `epoll_ctl(ADD)/DEL` probe or an io_uring poll op.

## 4. Testing

- Unit: `socket`/`accept` -> `Socket` at creation; `open` regular file ->
  `File` after first dispatched IO; `pipe`/`eventfd`/`timerfd` ->
  `Unknown` at creation, zero probes on subsequent IO; `dup*`/`fcntl`
  copy kind verbatim; `close` + fd reuse reclassifies from `Empty`;
  EBADF fd -> `Unknown` without storing.
- Flags: `File` write sets `URING` on SQE submit and clears it when the
  CQE is delivered; a second write while `URING` is set exercises
  fileio-part2's concurrent-op policy; an unsupported-op CQE sets
  `URING_NA` and subsequent writes go Raw; `close`+reuse clears all
  flags so the new fd starts clean.
- Regression: `socket_co_*`/`select_co`/file tests unchanged
  (`is_socket` semantics preserved).
- Stress: parallel create/close churn asserting no stale kind survives fd
  reuse — the invalidation hooks' whole point.
- WSL Linux per `oc-selftest`; Windows unaffected.

## 5. Open questions

1. Table sizing: grow to `min(RLIMIT_NOFILE, hard_cap)` lazily vs fixed
   cap with fstat fallback beyond it. Proposal: grow on demand, hard cap
   4 Mi slots (~4 MB of atomics — revisit if too fat; u8 slots make it
   ~4 MB).
2. `close_range`/`closefrom`/`pidfd_getfd`: hook now, or declare
   unsupported under OC? Recommendation: hook `close_range`/`closefrom`
   (they are one detour each); `pidfd_getfd` can defer with a doc note.
3. API surface: `fd_kind()`/`fd_caps()` pub or pub(crate)? fileio-part2
   lives in the same crate, so `pub(crate)` suffices unless external
   users need it.
