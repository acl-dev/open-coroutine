---
title: Monitor Overview
date: 2025-01-02 08:35:00
author: loongs-zhang
---

# Monitor Overview

English | [中文](../cn/monitor.md)

## Supported Targets

The `preemptive` feature currently supports the following targets:

|               | ELF (Linux, BSD, bare metal, etc) | Darwin (macOS, iOS, etc) | Windows |
|---------------|-----------------------------------|--------------------------|---------|
| `x86_64`      | ✅                                | ✅                       | ✅     |
| `x86`         | ✅                                | ❌                       | ✅     |
| `AArch64`     | ✅                                | ✅                       | ❌     |
| `ARM`         | ✅                                | ❌                       | ❌     |
| `RISC-V`      | ✅                                | ❌                       | ❌     |
| `LoongArch64` | ✅                                | ❌                       | ❌     |

✅ Tested and stable; ⚠️ Tested but unstable; ❌ Not supported.

⚠️ If you want to use `preemptive` feature directly in `open-coroutine-core`, you must learn
[Hook Overview](../../../hook/docs/en/hook.md).

## Usage

```rust,no_run
use open_coroutine_core::co;
use open_coroutine_core::common::constants::CoroutineState;
use open_coroutine_core::coroutine::Coroutine;
use std::time::Duration;

fn main() -> std::io::Result<()> {
    // Simulate the most extreme dead loop, if the preemptive feature is not enabled,
    // coroutine will remain stuck in a dead loop after resume.
    let mut coroutine: Coroutine<(), (), ()> = co!(|_, ()| { loop {} })?;
    assert_eq!(CoroutineState::Suspend((), 0), coroutine.resume()?);
    // will never reach if the preemptive feature is not enabled
    assert_eq!(CoroutineState::Suspend((), 0), coroutine.state());

    // The preemption threshold defaults to 10ms and can be set per resume.
    let mut coroutine: Coroutine<(), (), ()> = co!(|_, ()| { loop {} })?;
    assert_eq!(
        CoroutineState::Suspend((), 0),
        coroutine.resume_with_preempt_after((), Duration::from_millis(100))?
    );
    Ok(())
}
```

With the `preemptive` feature only coroutines whose resume argument and yield value are both `()` take part in
preemption — only for those the `suspender` can be read back safely by the preempt signal and used to suspend the
coroutine. `resume_with_preempt_after` sets the preemption threshold for a single resume; it defaults to 10ms.

## Why preempt?

After a `Coroutine::resume_with`, a coroutine may occupy the scheduling thread for a long time, thereby slowing down
other coroutines scheduled by that scheduling thread. The coroutine occupies scheduling threads for a long time in two
scenarios: getting stuck in heavy computing or syscall. To solve the problem of getting stuck in heavy computing, we
introduce preemptive scheduling, which automatically suspends coroutines that are stuck in long-term execution and
allows other coroutines to execute.

## What is monitor?

The `monitor` is a module of open-routine-core that implements the `preemptive` feature, which allows the coroutine to
be preempted when it has been running for a long time.

## How it works

```mermaid
sequenceDiagram
    actor User Thread
    participant Coroutine
    participant Monitor Thread
    User Thread ->>+ Coroutine: Coroutine::resume_with(threshold)
    Coroutine ->> Monitor Thread: publish the threshold and whether it can be preempted
    Coroutine ->> Coroutine: The coroutine state changes to Running
    Coroutine ->> Monitor Thread: publish running(coroutine id, the moment it entered Running)
    loop scan every 1ms
        alt The coroutine is Running and exceeded the threshold
            Monitor Thread ->>+ User Thread: libc::pthread_kill
            User Thread ->>+ User Thread: libc::pthread_sigmask
            User Thread ->>+ Coroutine: suspend the coroutine, see on_preempt
            Coroutine ->> User Thread: coroutine has been preempted
        else The coroutine state changes to Syscall/Suspend/Complete/Error
            Coroutine ->> Monitor Thread: publish not_running
            Monitor Thread ->> Monitor Thread: no more signals for this thread
        end
    end
```
