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
    // 协程被抢占时需要让出一个值
    assert_eq!(
        CoroutineState::Suspend((), 0),
        coroutine.resume_with_preempt_after((), Duration::from_millis(10), ())?
    );
    // 如果未启用抢占特性，将永远不会到达此处
    assert_eq!(CoroutineState::Suspend((), 0), coroutine.state());

    // 抢占阈值默认10ms，也可以按次恢复指定
    let mut coroutine: Coroutine<(), (), ()> = co!(|_, ()| { loop {} })?;
    assert_eq!(
        CoroutineState::Suspend((), 0),
        coroutine.resume_with_preempt_after((), Duration::from_millis(100), ())?
    );
    Ok(())
}
```

### 抢占时的让出值

抢占需要协程让出一个值：恢复方会收到它（`CoroutineState::Suspend(value, _)`），因此恢复协程时要提供这个值。
`Coroutine::resume_with_preempt_after(arg, threshold, value)`按次恢复并指定抢占阈值，`value`就是被抢占时让出的值。
通过`Coroutine::resume_with`恢复的协程会保留已有的让出值，因此只有在让出值未被消费时才可被抢占；新协程没有让出值，不会被抢占。

协程的`Param`/`Yield`/`Return`可以是任意类型——`coroutine::erasure`发布类型擦除句柄，其挂起/取消入口在协程自身单态化时生成，信号处理函数不会把协程指针强转成某个具体类型。

```rust,no_run
use open_coroutine_core::co;
use open_coroutine_core::common::constants::CoroutineState;
use open_coroutine_core::coroutine::Coroutine;
use open_coroutine_core::coroutine::suspender::Suspender;
use std::time::Duration;

fn main() -> std::io::Result<()> {
    // 让出值类型任意：这里是 u32
    let mut coroutine: Coroutine<(), u32, ()> = co!(|_: &Suspender<(), u32>, ()| { loop {} })?;
    // 被抢占时协程让出 42，恢复方收到它
    assert_eq!(
        CoroutineState::Suspend(42, 0),
        coroutine.resume_with_preempt_after((), Duration::from_millis(10), 42u32)?
    );
    Ok(())
}
```

取消同理需要让出值，但取消的值恢复方看不到（协程会被标记为`Canceled`）：
`Suspender::cancel_with(value)`由协程自己提供；外部取消（Unix 为SIGVTALRM，Windows 为线程劫持）则在协程首次恢复前用
`Coroutine::set_cancel_yield(value)`写入。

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
    用户线程 ->>+ 协程: Coroutine::resume_with_preempt_after(arg, threshold, value)
    协程 ->> Monitor线程: 发布当前协程的阈值与是否可抢占
    协程 ->> 协程: 状态变为Running
    协程 ->> Monitor线程: 发布running(协程id, 进入Running的时刻)
    loop 每1ms扫描一次
        alt 协程处于Running且已超过阈值
            Monitor线程 ->>+ 用户线程: 发送抢占信号（Unix为pthread_kill，Windows为线程劫持）
            用户线程 ->>+ 用户线程: 解除信号屏蔽，检查should_preempt_now
            用户线程 ->>+ 协程: 通过erasure::suspend_current_for_preempt挂起协程（on_preempt）
            协程 ->> 用户线程: 协程已被抢占
        else 协程进入Syscall/Suspend/Canceled/Complete/Error
            协程 ->> Monitor线程: 发布not_running
            Monitor线程 ->> Monitor线程: 不再对该线程发信号
        end
    end
```
