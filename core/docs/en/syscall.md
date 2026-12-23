---
title: Syscall Dispatch
date: 2026-11-28 00:00:00
author: loongs-zhang
---

# Syscall Dispatch

English | [中文](../cn/syscall.md)

## Overview

`open-coroutine-hook` uses [minhook](https://github.com/TsudaKageyu/minhook) to intercept a fixed set of
slow syscalls (socket IO, sleep, file IO, see
[unix](https://github.com/acl-dev/open-coroutine/blob/master/hook/src/syscall/unix.rs)/
[windows](https://github.com/acl-dev/open-coroutine/blob/master/hook/src/syscall/windows.rs)). Each intercepted call
is forwarded to `open_coroutine_core::syscall::<name>(args...)`. The original entry point is resolved inside the
Raw layer through the `REAL_SYSCALLS` registry (populated by the hook with the minhook trampoline / `dlsym`
result), falling back to the direct import when no hook is installed.

> **Note:** the hook cdylib statically links its own copy of `open-coroutine-core`, so the dispatch chain below runs
> inside the DLL's core instance — thread-local state is not shared with the executable's core.

## Dispatch chain

Every hooked syscall is dispatched through a four-layer chain (three layers when the platform backend is disabled):

```text
Facade -> Iocp -> Nio -> Raw        (windows + iocp)
Facade -> Nio   -> Raw              (otherwise)
```

| layer   | responsibility |
| ------- | -------------- |
| Facade  | coroutine state machine transitions (`Running -> Syscall(Executing)`), enter/exit logging, errno save/restore |
| Iocp    | submits overlapped I/O through `io::EventLoops` -> `EventLoop` -> `io::operator`, suspends the coroutine, waits for the IOCP completion |
| Nio     | non-blocking emulation: `set_non_blocking` + event-loop wait + retry loop |
| Raw     | invokes the real function resolved from `REAL_SYSCALLS` (hook-registered original entry point), or the FFI import when no hook is loaded |

The `Iocp` layer exists only on Windows with `feature = "iocp"`. The socket data plane is
wired: `accept`/`WSAAccept`/`recv`/`send`/`WSARecv`/`WSASend` use `Facade -> Iocp -> Nio -> Raw`;
`socket`/`WSASocketW` create `WSA_FLAG_OVERLAPPED` sockets tracked in
`io::operator::OVERLAPPED_SOCKETS`, and the `Iocp` layer suspends on an absolute deadline
(`recv`/`send` timeout), returning `WSAETIMEDOUT` on timeout. Still NIO: `connect`,
`select`/`WSAPoll`, file IO (`CreateFileW`/`SetFilePointerEx`), and `async_cancel`
(`CancelIoEx` is unimplemented). On Linux the equivalent slot is `io_uring`
(`feature = "io_uring"`); on other platforms the chain degrades to `Facade -> Nio -> Raw`.

## Platform backends

- **Linux `io_uring`**: file and socket syscalls are submitted as SQEs; completions are reaped from the CQ ring.
- **Windows `IOCP`**: overlapped socket submissions are bound to a per-event-loop completion
  port; the socket data plane (`accept`/`WSAAccept`/`recv`/`send`/`WSARecv`/`WSASend`) is
  covered. `Operator::wsarecv`/`wsasend` submit through the `constants::windows` statics
  backed by `REAL_SYSCALLS`, so they reach the original `WSARecv`/`WSASend` entry points
  instead of re-entering the detour. `OVERLAPPED_SOCKETS`/`BOUND_SOCKETS` bookkeeping is
  cleared on successful `closesocket`. See [BUGS.md](../../../BUGS.md) B7/B9.
- **NIO fallback**: used for every syscall without an `Iocp` impl, when the
  completion backend is unavailable, or when the caller supplies its own
  `lpoverlapped`/`lpcompletionroutine`.

## Return-value semantics

The hook must not change syscall semantics:

- `recv`/`send` return the transferred byte count; `WSARecv`/`WSASend` return 0 on success and write the byte count
  to `lpnumberofbytesrecvd`/`lpnumberofbytessent`; `accept`/`WSAAccept` return the new socket or `INVALID_SOCKET`.
- Errors return the platform's error sentinel (`-1`/`SOCKET_ERROR`/`INVALID_SOCKET`) with errno set.
- Overlapped submissions are transparent to the caller: instead of returning `SOCKET_ERROR + WSA_IO_PENDING`, the
  coroutine suspends and the final result is returned — the same contract the io_uring backend provides.

Syscalls whose success return is not a byte count need a hand-written `Iocp*` impl rather
than `impl_iocp_read!`/`impl_iocp_write!`. The hand-written impls are `IocpAcceptSyscall`
(`accept.rs`, returns a socket handle) and `IocpWSARecvSyscall`/`IocpWSASendSyscall`
(`WSARecv.rs`/`WSASend.rs`, return 0 and write the byte count through the out parameter).

## Hooked syscalls (Windows)

`Sleep`, `CreateFileW`, `SetFilePointerEx`, `accept`, `WSAAccept`, `connect`, `ioctlsocket`, `listen`, `recv`,
`send`, `shutdown`, `socket`, `setsockopt`, `WSARecv`, `WSASend`, `WSASocketW`, `WSASocketA`, `WSAJoinLeaf`, `select`, `WSAPoll`.

Socket-creating detours (`socket`/`WSASocketW`/`WSASocketA`/`WSAJoinLeaf`/`accept`/`WSAAccept`)
record successful `SOCKET` returns via `fd_info::mark_socket`. `fd_info::is_socket` consults
the table first and falls back to a single `getsockopt(SO_TYPE)` probe (cached on success);
`fd_info::remove_fd` drops the entry on `closesocket`. The Windows NIO layer macros gate on
`!is_socket(fd)` exactly like the unix ones.

## Known limitations

- `connect`, `select`/`WSAPoll`, and file IO (`CreateFileW`/`SetFilePointerEx`) still use the
  NIO backend even with `feature = "iocp"`.
- `Operator::async_cancel` returns `ErrorKind::Unsupported` (`CancelIoEx` is unimplemented).
- `connect` maps `WSAETIMEDOUT` back to `WSAEINPROGRESS` on timeout — see BUGS.md B7.
- `WSAPoll` and NIO emulation edge cases are not exhaustively verified — see BUGS.md B8.
