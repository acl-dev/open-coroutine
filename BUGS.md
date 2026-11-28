# BUGS.md — open-coroutine bug & known-issue ledger

> Bugs and known gaps only. Features/design ideas go elsewhere.
> Statuses: **open** / **reproducing** / **fixed (unverified)** / **fixed (verified)** / **wontfix**.
> Update this file in the same commit that fixes an entry.
> Locations use `Type::method` / `module::function` anchors, never bare line numbers.

## Open

| # | Severity | Status | Location | Symptom / impact | Notes / fix direction |
|---|----------|--------|----------|------------------|-----------------------|
| B1 | medium | reproducing | `core/src/monitor.rs` Windows preemption (`preempt_thread` / `do_preempt` / `preempt_asm`) | Flaky: `preemptive.rs` `join.timeout_join(3s)` times out → `open-coroutine stop timeout` (30s) + `std::io::stdio RefCell already borrowed` panic on the hijacked thread. Reproduces locally ~1/15 after fixes (was ~1/3); **also fails on master CI** — pre-existing, not branch-introduced. | Root cause confirmed via backtrace: arbitrary-point `SuspendThread` hijack lands inside `println!` while it holds stdout's `RefCell`; the suspended coroutine keeps the borrow, the next coroutine's `println!` panics → `catch_unwind` → `CoroutineState::Error` → `TEST_FLAG1` never cleared → join/stop timeouts. `iocp,preemptive,ci` lacks `syscall` feature so `Sleep` is unhooked — stack hijack is the only scheduling mechanism. Fixes applied: `notify_queue` `UnsafeCell`→`Mutex` (real cross-thread data race), `PREEMPT_PENDING` reset on cooperative yield (`suspender::suspend_with` → `monitor::clear_preempt_pending`), stack-remaining guard before forced suspend (`do_preempt` → `remaining_stack` < `default_red_zone` skip). **Residual (inherent)**: no safepoints in Rust — any non-reentrant state (stdio `RefCell`, user locks) can be interrupted; same hazard class as Go async preemption. Options: make test avoid `println!` in hot loop, accept documented flake, or design safepoint mechanism (large). |
| B2 | low | open | `core/src/syscall/windows/` IOCP layer | `async_cancel` on IOCP returns `Unsupported` — explicit, not silent. | Implement or document as permanent limitation. |
| B3 | low | open | `core/src/syscall/windows/connect.rs` | `connect` timeout maps `WSAETIMEDOUT` back to `WSAEINPROGRESS` — pre-existing behavior, not introduced by IOCP work. | Verify whether the mapping is intentional; if so document it in syscall docs. |
| B4 | low | open | `core/src/syscall/windows/` `select`/`WSAPoll` NIO emulation | Edge cases not exhaustively verified (nfds truncation, revents writeback). | Audit against real `select`/`WSAPoll` semantics; fix implementation, not tests. |
| B5 | info | open | `core/src/syscall/windows/` `WSARecv`/`WSASend` | Caller-supplied `lpoverlapped`/`lpcompletionroutine` falls back to NIO → real async path returns `WSA_IO_PENDING`. Semantics preserved but pays a non-blocking poll round-trip. | Enhancement, not a bug: could teach operator to adopt caller overlapped. |

## Fixed

| # | Severity | Status | Location | Symptom / impact | Notes |
|---|----------|--------|----------|------------------|-------|
| — | high | fixed (verified) | `core/src/net/operator/windows/mod.rs` + `core/src/common/constants.rs` + `hook/src/syscall/windows.rs` | Operator calling hooked `WSARecv`/`WSASend` re-entered the syscall layer inside the hook DLL → nested state machine corruption + null-deref on empty `lpnumberofbytesrecvd`. | Fixed via `REAL_SYSCALLS` registry: `impl_hook!` registers the minhook trampoline per `SyscallName`; operator resolves real fn pointers (`real_wsarecv`/`real_wsasend`/`real_wsasocketw`/`real_setsockopt`) with fallback to direct imports when no DLL is loaded (core unit tests). `WSARecvFrom`/`WSASendTo` detour was tried and abandoned — ws2_32 forwards internally back to the hooked entry points. |
| — | high | fixed (verified) | `core/src/syscall/windows/{WSARecv,WSASend}.rs` | `impl_iocp_read!`/`impl_iocp_write!` returned transferred byte count for `WSARecv`/`WSASend`, but their contract is return-0 + write out-param → vectored std IO failed with `26+997`. | Hand-written `Iocp*` impls aligned to real syscall semantics (same pattern as `accept.rs`). |
| — | medium | fixed (verified) | `core/src/net/operator/windows/mod.rs` `acceptex` | `while AcceptEx(...) == FALSE` retried forever on non-`WSA_IO_PENDING` errors; leaked `Overlapped` on failure. | Call once; on error reclaim and return. |
| — | medium | fixed (verified) | `core/src/net/event_loop.rs` `token()` | `GetCurrentThread()` pseudo-handle (-2, shared) made per-thread syscall tokens collide across threads → `syscall_wait_table` insert panic under `--all-features` bare-thread tests. | Use `GetCurrentThreadId()`. |
| — | low | fixed (verified) | `core/src/net/operator/windows/mod.rs` | `WSABUF`/`lpflags`/AcceptEx address buffers could point at stack/temporary memory that died before IOCP completion. | Buffers now owned by the leaked `Overlapped` struct, reclaimed via `Box::from_raw` on completion. |

## Triage notes

- **Preemptive (B1)** is the only entry currently blocking Windows CI
  (`ci-preemptive.sh` step fails on master too). Everything else is edge-case
  or enhancement-level.
- When fixing B1, check whether the stdio `RefCell` panic is a symptom
  (hijacked thread interrupted mid-`println!`) or an independent bug in the
  preempt path's own logging — fix the latter at its own layer per the
  root-cause rule.
