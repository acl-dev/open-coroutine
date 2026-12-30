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
    // The coroutine needs a preemption value to yield when it is preempted.
    assert_eq!(
        CoroutineState::Suspend((), 0),
        coroutine.resume_with_preempt_after((), Duration::from_millis(10), ())?
    );
    // will never reach if the preemptive feature is not enabled
    assert_eq!(CoroutineState::Suspend((), 0), coroutine.state());

    // The preemption threshold defaults to 10ms and can be set per resume.
    let mut coroutine: Coroutine<(), (), ()> = co!(|_, ()| { loop {} })?;
    assert_eq!(
        CoroutineState::Suspend((), 0),
        coroutine.resume_with_preempt_after((), Duration::from_millis(100), ())?
    );
    Ok(())
}
```

### The value yielded when a coroutine is preempted

A preemption needs the coroutine to yield a value: the resumer receives it (`CoroutineState::Suspend(value, _)`), so
the value has to be provided when the coroutine is resumed. `Coroutine::resume_with_preempt_after(arg, threshold,
value)` resumes with a preemption threshold and the value the coroutine yields when it is preempted. A coroutine
resumed through `Coroutine::resume_with` keeps the preemption value it already has and is therefore only preemptible
while that value is not consumed; a fresh coroutine has none and is not preempted.

A coroutine's `Param`, `Yield` and `Return` may be any type — `coroutine::erasure` publishes a type-erased handle
whose suspend/cancel shims are generated in the coroutine's own monomorphization, so no coroutine pointer is ever cast
to a concrete type from the signal handler.

```rust,no_run
use open_coroutine_core::co;
use open_coroutine_core::common::constants::CoroutineState;
use open_coroutine_core::coroutine::Coroutine;
use open_coroutine_core::coroutine::suspender::Suspender;
use std::time::Duration;

fn main() -> std::io::Result<()> {
    // Any yield type: u32 here
    let mut coroutine: Coroutine<(), u32, ()> = co!(|_: &Suspender<(), u32>, ()| { loop {} })?;
    // The coroutine yields 42 when it is preempted, and the resumer gets it
    assert_eq!(
        CoroutineState::Suspend(42, 0),
        coroutine.resume_with_preempt_after((), Duration::from_millis(10), 42u32)?
    );
    Ok(())
}
```

A cancellation needs a value as well, but the resumer never sees it (the coroutine is reported as `Canceled`):
`Suspender::cancel_with(value)` provides it from the coroutine itself; an external cancellation (SIGVTALRM on Unix,
thread hijack on Windows) uses `Coroutine::set_cancel_yield(value)`, written before the coroutine first runs.

## Why preempt?

After a `Coroutine::resume_with`, a coroutine may occupy the scheduling thread for a long time, thereby slowing down
other coroutines scheduled by that scheduling thread. The coroutine occupies scheduling threads for a long time in two
scenarios: getting stuck in heavy computing or syscall. To solve the problem of getting stuck in heavy computing, we
introduce preemptive scheduling, which automatically suspends coroutines that are stuck in long-term execution and
allows other coroutines to execute.

## What is monitor?

The `monitor` is a module of open-coroutine-core that implements the `preemptive` feature, which allows the coroutine to
be preempted when it has been running for a long time.

## How it works

```mermaid
sequenceDiagram
    actor User Thread
    participant Coroutine
    participant Monitor Thread
    User Thread ->>+ Coroutine: Coroutine::resume_with_preempt_after(arg, threshold, value)
    Coroutine ->> Monitor Thread: publish the threshold and whether it can be preempted
    Coroutine ->> Coroutine: The coroutine state changes to Running
    Coroutine ->> Monitor Thread: publish running(coroutine id, the moment it entered Running)
    loop scan every 1ms
        alt The coroutine is Running and exceeded the threshold
            Monitor Thread ->>+ User Thread: send preempt signal (Unix: pthread_kill; Windows: thread hijack)
            User Thread ->>+ User Thread: unblock signal, check should_preempt_now
            User Thread ->>+ Coroutine: suspend via erasure::suspend_current_for_preempt (on_preempt)
            Coroutine ->> User Thread: coroutine has been preempted
        else The coroutine state changes to Syscall/Suspend/Canceled/Complete/Error
            Coroutine ->> Monitor Thread: publish not_running
            Monitor Thread ->> Monitor Thread: no more signals for this thread
        end
    end
```
