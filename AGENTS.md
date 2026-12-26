# AGENTS.md

Guidance for AI agents working in this repository.

## Toolchain & verification

- The workspace builds on **stable** Rust (verified: `cargo +stable check
  --workspace --all-features`, `cargo +stable test --workspace --no-run`);
  no `#![feature]` gates exist. Nightly is used locally to reproduce and
  fix CI failures — CI itself runs both stable and nightly channels.
- Workspace is **edition 2024** with `rust-version = "1.99"` (MSRV; the floor
  is set by dependency MSRVs — educe/enum-ordinalize/uuid need 1.89 — not by
  language features, which only need 1.88). Edition
  2024 specifics: `unsafe extern` blocks, `#[unsafe(no_mangle)]`,
  `unsafe_op_in_unsafe_fn` (deny via `warnings`), let-chains (`collapsible_if`
  fires on nested `if let` — merge with `&&`).
- **Self-test before declaring work done.** Never hand off unverified changes;
  run the relevant tests yourself and report actual results.
- Standard local verification:
  - `cargo +nightly fmt --all -- --check`
  - `cargo +nightly clippy --all --all-features -- -D warnings` (CI gates on
    this — plain clippy without `-D warnings` misses what CI rejects)
  - `cargo +nightly test --all --all-features`
  - `cargo +nightly test -p open-coroutine-core --features iocp` (core unit tests)
- Feature flags: `io_uring` (Linux), `iocp` (Windows), `completion_io` (both), `ci` (CI test mode), `io`, `preemptive`, `log`, `syscall`, `korosensei` (internal).

### CI test matrix (`.github/workflows/ci.sh`, `ci-preemptive.sh`)

CI does **not** use `--all-features`. Per target it runs, in both debug and
`--release`, with `RUST_TEST_THREADS=1` and `RUST_BACKTRACE=1`:

- `core` and `open-coroutine`: `--features ci`
- Linux `x86_64-unknown-linux-gnu` additionally: `--no-default-features --features io_uring,ci`
- Windows additionally: `--no-default-features --features iocp,ci`

`ci-preemptive.sh` repeats the same matrix with `preemptive` added to the
feature set (e.g. `--no-default-features --features iocp,preemptive,ci` on
Windows). This is the step that currently fails on master — see BUGS.md B1.

When touching platform backends, replicate the matching row locally — e.g. on
Windows run `cargo +nightly test --no-default-features --features iocp,ci`
for both `core` and `open-coroutine` packages, debug and release.

Locally, either export `RUST_TEST_THREADS=1` or pass `-- --test-threads=1`.
Do **not** run the test suite in parallel: `CoroutinePool` instances share a
process-global task queue (`TASK_GLOBAL_QUEUE_BEAN`) plus global
`RUNNING_TASKS`/`CANCEL_TASKS` statics, so `core/tests/co_pool.rs` tests
interfere with each other and flake (e.g. `pool.is_empty()` assertion).
This is a test-isolation limitation, not a `try_cancel_task` race — the
cancel path itself uses `DashMap`/`DashSet` and is thread-safe.

> **Local self-test runbook**: the `oc-selftest` skill
> (`agents/skills/oc-selftest/SKILL.md`) documents this machine's full
> verification flow — replicating the CI matrix locally on Windows plus
> Linux-side runtime tests via WSL. Invoke it before self-testing changes
> that touch `core/`, `hook/`, or `open-coroutine/`. It is specific to the
> Windows dev machine; on other machines use the CI workflow directly.
> On the macOS dev machine, `agents/skills/oc-selftest-macos/SKILL.md`
> documents driving the Parallels Fedora/Windows VMs via `prlctl` for
> Linux/Windows runtime verification.

## Working rules (ported from ModularComponents6 conventions)

These are behavioral rules, not project facts. They apply to every change.

### Tests: ask first (highest priority)

- Do NOT add tests unless the user explicitly asks for tests or explicitly
  approves a test you proposed. This covers new `#[cfg(test)] mod tests`
  blocks, new test files, new assertions in existing tests/examples, new
  test fixtures, and extra coverage bundled into a bug fix.
- A bug fix does not imply permission to add tests. This does not cancel
  test-first: when a test is warranted, propose it first (what it covers and
  how it reproduces the root cause) and let the user decide whether the test
  is worth writing. After approval, follow red → fix → green; if the user
  declines, verify with existing checks/tests only.
- If you think a test is needed, ask once. You may ask at most twice in
  total; if the user has not answered after two asks, assume no and proceed
  without adding tests.
- OC core's syscall implementations do not carry tests (project rule). Do
  not add `#[cfg(test)]` there, and do not extract syscall-local helper
  functions just to make them testable — keep that logic inline.
- Do not extract trivial single-caller helper functions solely for testing;
  extract only when the logic is genuinely shared infrastructure or already
  required by existing tests.

### Reuse existing infrastructure

- Reuse existing building blocks before writing new code: search
  `core/src/common` (e.g. `get_timeout_time`, `wait_slices`/`get_slices`, the
  `Duration` ↔ `timespec`/`timeval` conversions) and the existing syscall /
  macro layers (dispatch chains, `REAL_SYSCALLS`, `ReentrantGuard`, ...).
  Do not hand-roll a parallel utility.
- When logic is shared (or clearly reusable) across syscalls, modules, or
  platforms, factor it out into shared infrastructure instead of duplicating
  it, following existing conventions (free helpers in `common`, no
  gratuitous new traits/newtypes).

### Ask before guessing

If anything is uncertain — an API's contract, a feature interaction, a design
trade-off that affects safety/compatibility — stop and ask. Do not write code
on "probably". When asking, state: the uncertain point, your preferred option,
the alternative, and the impact of each. Read-only investigation and anything
verifiable from the source/docs does not need approval.

### Bugs outrank features

- Report a bug the moment you find one — do not batch it into a final summary.
- Fix at the root cause. No exit-point patches: no added null-checks, retries,
  swallowed errors, or special cases that hide the symptom. Check sibling call
  paths of the same root cause too.
- Test-first for bug fixes and behavior changes when the user approves a
  test: propose the failing test that reproduces the root cause, confirm it
  is red for the right reason, then fix and watch it go green. Do not write
  tests before the user agrees (see Tests: ask first).
- Report locations as `Type::method` / `module::function` anchors — **never
  bare line numbers** (they rot under parallel edits). File links are fine as
  supplementary pointers.
- One bug = one commit/PR. Do not mix an unrelated fix into the same change.

### One thing at a time

A round of work does one thing: one bug fix, one feature, one refactor. You
may *propose* a batch ("these share a root cause, suggest fixing together")
but must not execute it without explicit approval. Group candidates before
acting: (1) changes observable behavior, (2) robustness/defensive only,
(3) diagnostics/logging — only group 1 may proceed unprompted.

"One thing" is defined by **acceptance criteria and dependency**, not by
file boundaries. A fix that is a correctness prerequisite of the feature
belongs in the same change — e.g. operator lifetime/loop fixes were required
for the IOCP wiring to be *correct*, not merely to pass tests ("it happens
to run" ≠ "it is handled"). Conversely, never pad a change with unrelated
work that shares only a file or a session.

### Comments & TODOs

- Comments explain *why* / invariants / ordering constraints, not what the
  code does. If deleting a comment loses nothing, delete it.
- `TODO`s must carry scope and an exit condition (`TODO(iocp): ...`); bare
  `// todo` / `// fix later` without an owner path are not allowed.
- Files past ~800 lines deserve a layering review note to the user — a
  reminder, not an automatic split.

### Document philosophy

Docs in this repo are **falsifiable claims, not answers**. When a doc
contradicts the code, report the contradiction — do not edit code to match
the doc, and do not cite the doc as evidence without `file::symbol` proof.
Ledger-style docs (bug lists, audit trails) are not preloaded; open them
only when the task points there.

## Architecture facts that will bite you

### The hook DLL embeds its own copy of open-coroutine-core

`open-coroutine-hook` is a `cdylib` that **statically links its own copy of
`open-coroutine-core`**. Intercepted syscalls execute inside the DLL's core
instance (its own scheduler TLS, EventLoops, IOCP operator, wait tables), not
the executable's. Consequences:

- Thread-local state is **not shared** between the exe's core and the DLL's
  core. Do not design cross-boundary TLS flags (a bypass flag set by the exe
  is invisible inside the DLL).
- `open-coroutine/build.rs` shells out to `cargo build` for the hook and
  copies `open_coroutine_hook.dll` into the target profile/deps dirs. It
  declares `cargo:rerun-if-changed` for `../hook/src` and `../core/src` in the
  workspace layout, so editing those sources retriggers the DLL rebuild.
  **If tests behave as if recent core/hook changes had no effect, the DLL is
  stale — force a rebuild** (e.g. `touch open-coroutine/build.rs` or delete
  `target/debug/{,deps/}open_coroutine_hook.dll` and rebuild).

### Syscall dispatch chain (Windows)

`impl_syscall!` in `core/src/syscall/windows/mod.rs` comes in two forms:

- 3-arg: `Facade -> Nio -> Raw`
- 4-arg: `Facade -> Iocp -> Nio -> Raw` (only compiled under
  `all(windows, feature = "completion_io")`)

With `feature = "completion_io"` the socket data plane is wired: `accept`/`WSAAccept`
(`impl_iocp_read!`), `recv`/`send` (`impl_iocp_read!`/`impl_iocp_write!`),
and `WSARecv`/`WSASend` (hand-written `Iocp*` impls — their success return is
0 with the byte count written through `lpnumberofbytes*`, not the transferred
count the macros return). `connect`, `select`, `WSAPoll`, file IO, etc. remain
`Facade -> Nio -> Raw`. `socket`/`WSASocketW` create `WSA_FLAG_OVERLAPPED`
sockets tracked in `io::operator::windows::OVERLAPPED_SOCKETS`; overlapped
ops on untracked sockets are rejected so the caller falls back to NIO
(BUGS.md B9).

- `Facade` (`impl_facade!`): coroutine state transitions + enter/exit logging.
- `Iocp`: overlapped submission via the completion port, coroutine suspend,
  wait for completion.
- `Nio`: non-blocking emulation fallback (set_non_blocking + event wait).
- `Raw`: calls the real function through the per-syscall `Lazy` statics in
  `constants::unix`/`constants::windows`
  (`core/src/common/constants/`), resolved once from the private
  `REAL_SYSCALLS` registry — the hook-registered original entry point —
  falling back to the direct import when no hook is installed.

### `libc::syscall` interposition (Linux/Android)

`hook/src/syscall/unix.rs` exports a variadic `extern "C-unwind" fn syscall`
detour that forwards the caller's `VaList` unchanged to
`core::syscall::unix::syscall::syscall` (`core/src/syscall/unix/syscall.rs`).
That module is **hand-written, not `impl_unpreemptive_syscall!`**: trait
methods cannot be variadic, and a `VaList` passed into a `...` parameter is
not forwarded (it arrives as a single argument — verified experimentally),
so it cannot flow through the macro-generated `impl_raw!`. The chain is
`SyscallFacade -> RouteSyscall`; `RouteSyscall` consumes `va_arg` slots per
arm matching each routed dispatch's signature, and its `_` fallback reads
the six kernel-ABI slots and calls the real `constants::unix::syscall`.

Two semantics the router must preserve:

- Dispatch entries return libc-style `-1` + `errno`; raw `syscall` returns
  `-errno`. `RouteSyscall` reports libc style on every path (its `_`
  fallback normalizes the raw `-errno` back to `-1` + errno), and
  `SyscallFacade` translates `-1` to `-errno` once at its exit — bypassed
  calls included — or `syscall(SYS_x, ...)` callers see wrong values.
- Arm coverage is `#[cfg]`-gated per arch (generic-syscall-table arches
  lack legacy `poll`/`select`/`mkdir` numbers; `stat`-family layout only
  matches on x86_64). A missing arm passes through raw — never incorrect.

### Operator and hooked Winsock APIs — known hazard

The hook patches `WSARecv`, `WSASend`, `WSASocketW`, `setsockopt`, `accept`,
`WSAAccept`, `connect`, `ioctlsocket`, `listen`, `recv`, `send`, `shutdown`,
`socket`, `select`, `WSAPoll`, `Sleep`, `CreateFileW`, `SetFilePointerEx`
(see `hook/src/syscall/windows.rs`). Inside the hook DLL, calls to these
names resolve to the **hooked** entry points.

Hooked names must never be called by name from inside core — inside the hook
DLL they resolve to the **hooked** entry points and re-enter the syscall
dispatch. Originals are exposed as `Lazy` fn-pointer statics in
`constants::unix` / `constants::windows` (`core/src/common/constants/`), one
per hooked syscall, resolved once from `REAL_SYSCALLS` with a direct-import
fallback when unhooked — call them as `(*constants::windows::WSARecv)(...)`.
The Raw layer resolves through `REAL_SYSCALLS` itself; internal callers
(`Operator::wsarecv`/`wsasend`/`acceptex`/`do_select`,
`set_non_blocking_flag`) use the statics. `AcceptEx`, `getsockopt`,
`CreateIoCompletionPort`, `GetQueuedCompletionStatusEx` are not hooked and
safe to call directly.

### Known IOCP operator defects

Fixed on `bugfix20261201`/`iocp20261202` — see BUGS.md for status. Remaining:

- `Operator::async_cancel` returns `Unsupported`; `CancelIoEx` is
  unimplemented (B2).
- `connect` timeout still maps `WSAETIMEDOUT` back to `WSAEINPROGRESS`
  (B7); `connect` itself stays on the NIO path.
- `OVERLAPPED_SOCKETS` entries are never removed on `closesocket` — a
  recycled fd could pass the overlapped check for a non-overlapped socket.

### Return-value semantics must match the real syscall

The hook must NOT change syscall semantics. `accept`/`WSAAccept` return the
new socket or `INVALID_SOCKET`; `recv`/`send` return the byte count;
`WSARecv`/`WSASend` return 0 on success and write the byte count to
`lpnumberofbytesrecvd`/`lpnumberofbytessent`. If a test seems to require
different semantics, fix the implementation — do not bend tests to fit.

The hand-written `Iocp*` impls are `IocpAcceptSyscall` (`accept.rs`, success
return is a socket handle), `IocpWSARecvSyscall` and `IocpWSASendSyscall`
(success return is 0; the byte count goes to `lpnumberofbytesrecvd`/
`lpnumberofbytessent`) — none can use the `impl_iocp_read!`/
`impl_iocp_write!` macros, which always return the transferred count. Any
future `Iocp*` impl for a syscall whose success return is not a byte count
needs the same hand-written pattern.

## Pitfalls already hit (do not repeat)

Live IOCP operator bugs are tracked in [BUGS.md](BUGS.md) (B2–B6) — do not
re-derive them. General pitfalls:

- **`Vec::from_raw_parts` on caller WSABUF arrays** (NIO iovec path) must be
  paired with `mem::forget` — it takes ownership of memory it does not own.
- **Git Bash `> nul` creates a real file** named `nul` in the repo root
  (Windows `nul` device semantics only apply in cmd). Use `> /dev/null`.
- **Do not assume ws2_32 forwards between entry points**: `WSARecvFrom` /
  `WSASendTo` were tried as unhooked variants for operator overlapped I/O and
  abandoned — ws2_32 forwards internally back to the hooked `WSARecv`/
  `WSASend`. Verify any "unhooked variant" trick empirically.
- **`error!`/`info!`/`warn!` expand to nothing without the `log` feature** —
  bindings used only inside them become `unused_variables` under
  `deny(warnings)` in `--no-default-features` builds. `_`-prefixing is not
  the fix: pedantic clippy rejects `used_underscore_binding` when `log` IS
  enabled. Keep the plain name and put `#[allow(unused_variables)]` on the
  match arm / statement instead.
- **TLS flags cannot cross the exe/DLL boundary** (see architecture facts) —
  a thread-local "inside operator" marker set by the exe's core is invisible
  to the hook DLL's core copy.

## Known gaps / quirks

The authoritative ledger is [BUGS.md](BUGS.md) — check it before starting
work in an area and update it in the same commit as any fix. Headline items
on master:

- Windows preemptive mode is flaky (arbitrary-point stack hijack vs
  non-reentrant stdio; fails on master CI) — BUGS.md B1.
- IOCP backend covers the socket data plane (`accept`/`WSAAccept`/`recv`/
  `send`/`WSARecv`/`WSASend`); `connect`, file IO, `select`/`WSAPoll` stay
  NIO — BUGS.md B9.
- `connect` maps `WSAETIMEDOUT` back to `WSAEINPROGRESS` on timeout
  (`core/src/syscall/windows/connect.rs`, BUGS.md B7).
- `select`/`WSAPoll` NIO emulation edge cases are not exhaustively verified
  (BUGS.md B8).

## Git conventions

- Commit messages: single concise line matching repo style; **no AI/agent
  attribution or trailers**.
