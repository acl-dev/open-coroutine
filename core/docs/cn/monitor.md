---
title: Monitor总览
date: 2025-01-02 08:35:00
author: loongs-zhang
---

# Monitor总览

[English](../en/monitor.md) | 中文

## 支持范围

`preemptive`特性目前支持以下targets：

|               | ELF (Linux, BSD, bare metal, etc) | Darwin (macOS, iOS, etc) | Windows |
|---------------|-----------------------------------|--------------------------|---------|
| `x86_64`      | ✅                                | ✅                       | ✅     |
| `x86`         | ✅                                | ❌                       | ✅     |
| `AArch64`     | ✅                                | ✅                       | ❌     |
| `ARM`         | ✅                                | ❌                       | ❌     |
| `RISC-V`      | ✅                                | ❌                       | ❌     |
| `LoongArch64` | ✅                                | ❌                       | ❌     |

✅ 已测试且稳定；⚠️ 已测试但不稳定；❌ 不支持。

⚠️ 如果你想直接在`open-coroutine-core`中使用`preemptive`特性，你必须学习[Hook总览](../../../hook/docs/cn/hook.md)。

## 使用方法

```rust,no_run
use open_coroutine_core::co;
use open_coroutine_core::common::constants::CoroutineState;
use open_coroutine_core::coroutine::Coroutine;
use std::time::Duration;

fn main() -> std::io::Result<()> {
    // 模拟最极端的死循环，如果未启用preemptive特性，协程恢复后将一直卡在死循环中
    let mut coroutine: Coroutine<(), (), ()> = co!(|_, ()| { loop {} })?;
    assert_eq!(CoroutineState::Suspend((), 0), coroutine.resume()?);
    // 如果未启用抢占特性，将永远不会到达此处
    assert_eq!(CoroutineState::Suspend((), 0), coroutine.state());

    // 抢占阈值默认10ms，也可以按次恢复指定
    let mut coroutine: Coroutine<(), (), ()> = co!(|_, ()| { loop {} })?;
    assert_eq!(
        CoroutineState::Suspend((), 0),
        coroutine.resume_with_preempt_after((), Duration::from_millis(100))?
    );
    Ok(())
}
```

`preemptive`特性下，只有协程的恢复参数与让出值都是`()`时才会参与抢占——只有这类协程的`suspender`能被抢占信号安全地读回并挂起。`resume_with_preempt_after`可以按次恢复指定抢占阈值，未指定时为10ms。

## 为什么需要抢占？

在调用`Coroutine::resume_with`后，协程可能会长时间占用调度线程，从而拖慢由该调度线程调度的其他协程。协程在两种情况下会长时间占用调度线程：陷入重度计算或系统调用。为了解决陷入重度计算的问题，我们引入抢占式调度，它会自动挂起长时间执行的协程，并允许其他协程执行。

## 什么是monitor？

`monitor`是open-coroutine-core的一个模块，它实现了`preemptive`特性，这允许协程在长时间运行后被抢占。

## 工作原理

```mermaid
sequenceDiagram
    actor 用户线程
    participant 协程
    participant Monitor线程
    用户线程 ->>+ 协程: Coroutine::resume_with(阈值)
    协程 ->> Monitor线程: 发布当前协程的阈值与是否可抢占
    协程 ->> 协程: 状态变为Running
    协程 ->> Monitor线程: 发布running(协程id, 进入Running的时刻)
    loop 每1ms扫描一次
        alt 协程处于Running且已超过阈值
            Monitor线程 ->>+ 用户线程: libc::pthread_kill
            用户线程 ->>+ 用户线程: libc::pthread_sigmask
            用户线程 ->>+ 协程: 挂起协程，具体实现可查看on_preempt
            协程 ->> 用户线程: 协程已被抢占
        else 协程进入Syscall/Suspend/Complete/Error
            协程 ->> Monitor线程: 发布not_running
            Monitor线程 ->> Monitor线程: 不再对该线程发信号
        end
    end
```
