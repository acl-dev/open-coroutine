---
title: 系统调用分发
date: 2026-11-28 00:00:00
author: loongs-zhang
---

# 系统调用分发

[English](../en/syscall.md) | 中文

## 概述

`open-coroutine-hook` 使用 [minhook](https://github.com/TsudaKageyu/minhook) 拦截一组固定的慢系统调用（socket IO、sleep、文件 IO，
见 [unix](https://github.com/acl-dev/open-coroutine/blob/master/hook/src/syscall/unix.rs)/
[windows](https://github.com/acl-dev/open-coroutine/blob/master/hook/src/syscall/windows.rs)）。每个被拦截的调用都会转发到
`open_coroutine_core::syscall::<name>(args...)`。原始入口由Raw层通过`REAL_SYSCALLS`注册表解析（hook注册minhook trampoline/`dlsym`结果），未加载hook时回退到直接FFI导入。

> **注意：** hook cdylib静态链接了自己的一份`open-coroutine-core`，所以下文的分发链运行在DLL内嵌core实例中——线程本地状态与可执行文件的core不共享。

## 分发链

每个被hook的系统调用都经过四层链分发（平台后端禁用时为三层）：

```text
Facade -> Iocp -> Nio -> Raw        (windows + iocp)
Facade -> Nio   -> Raw              (其他情况)
```

| 层      | 职责 |
| ------- | ---- |
| Facade  | 协程状态机流转（`Running -> Syscall(Executing)`）、进入/退出日志、errno保存与恢复 |
| Iocp    | 通过`io::EventLoops` -> `EventLoop` -> `io::operator`提交overlapped IO，挂起协程，等待IOCP完成事件 |
| Nio     | 非阻塞模拟：`set_non_blocking` + 事件循环等待 + 重试循环 |
| Raw     | 通过`REAL_SYSCALLS`（hook注册的原始入口）调用真实函数；未加载hook时走FFI导入 |

`Iocp`层仅在Windows且`feature = "iocp"`时存在。socket数据面已接通：`accept`/`WSAAccept`/`recv`/`send`/`WSARecv`/`WSASend`走`Facade -> Iocp -> Nio -> Raw`；
`socket`/`WSASocketW`创建`WSA_FLAG_OVERLAPPED` socket并登记到`io::operator::OVERLAPPED_SOCKETS`，`Iocp`层按绝对超时时间（`recv`/`send`超时）挂起，超时返回`WSAETIMEDOUT`。
仍走NIO的：`connect`、`select`/`WSAPoll`、文件IO（`CreateFileW`/`SetFilePointerEx`）以及`async_cancel`（`CancelIoEx`未实现）。
Linux上对应的是`io_uring`（`feature = "io_uring"`）；其他平台链路退化为`Facade -> Nio -> Raw`。

## 平台后端

- **Linux `io_uring`**：文件与socket系统调用以SQE形式提交，完成事件从CQ ring收割。
- **Windows `IOCP`**：overlapped socket提交绑定到每个事件循环的完成端口，覆盖socket数据面（`accept`/`WSAAccept`/`recv`/`send`/`WSARecv`/`WSASend`）。`Operator::wsarecv`/`wsasend`通过`constants::windows`静态量（由`REAL_SYSCALLS`支撑）提交，因此到达的是原始`WSARecv`/`WSASend`入口而非重新进入detour。`closesocket`成功后会清理`OVERLAPPED_SOCKETS`/`BOUND_SOCKETS`记录。见[BUGS.md](../../../BUGS.md) B7/B9。
- **NIO回退**：没有`Iocp`实现的所有系统调用、完成后端不可用、或调用方自带`lpoverlapped`/`lpcompletionroutine`时使用。

## 返回值语义

hook不得改变系统调用语义：

- `recv`/`send`返回传输字节数；`WSARecv`/`WSASend`成功返回0并把字节数写入`lpnumberofbytesrecvd`/`lpnumberofbytessent`；`accept`/`WSAAccept`返回新socket或`INVALID_SOCKET`。
- 错误返回平台错误哨兵值（`-1`/`SOCKET_ERROR`/`INVALID_SOCKET`）并设置errno。
- overlapped提交对调用方透明：不返回`SOCKET_ERROR + WSA_IO_PENDING`，而是挂起协程并在最终完成后返回结果——与io_uring后端提供的契约一致。

成功返回值不是字节数的系统调用需要手写`Iocp*`实现，而不是`impl_iocp_read!`/`impl_iocp_write!`。手写实现有：`accept.rs`中的`IocpAcceptSyscall`（返回socket句柄），以及`WSARecv.rs`/`WSASend.rs`中的`IocpWSARecvSyscall`/`IocpWSASendSyscall`（返回0，字节数通过出参写回）。

## 已hook的系统调用（Windows）

`Sleep`、`CreateFileW`、`SetFilePointerEx`、`accept`、`WSAAccept`、`connect`、`ioctlsocket`、`listen`、`recv`、
`send`、`shutdown`、`socket`、`setsockopt`、`WSARecv`、`WSASend`、`WSASocketW`、`WSASocketA`、`WSAJoinLeaf`、`select`、`WSAPoll`。

socket创建类detour（`socket`/`WSASocketW`/`WSASocketA`/`WSAJoinLeaf`/`accept`/`WSAAccept`）在成功返回时经`fd_info::mark_socket`登记到socket表；`fd_info::is_socket`优先查表，未命中时用一次`getsockopt(SO_TYPE)`探测并缓存正结果，`closesocket`成功后由`fd_info::remove_fd`移除记录。Windows NIO层宏与unix一致，以`!is_socket(fd)`作为旁路条件。

## 已知限制

- `connect`、`select`/`WSAPoll`以及文件IO（`CreateFileW`/`SetFilePointerEx`）即使开启`feature = "iocp"`也仍走NIO后端。
- `Operator::async_cancel`返回`ErrorKind::Unsupported`（`CancelIoEx`未实现）。
- `connect`超时把`WSAETIMEDOUT`映射回`WSAEINPROGRESS`——见BUGS.md B7。
- `WSAPoll`与NIO模拟的边界情况尚未完整验证——见BUGS.md B8。
