# open-coroutine `syscall-20261225` vs 当前 master 改动梳理（PR 分组）

> 目的：把 `syscall-20261225` 上**仍然值得搬到 master 的改动**拆成一批互相独立的 PR。
> 范围：当前工作区（`master` = `689c2e4`，外加未提交的 condvar hook 改动）vs `syscall-20261225`（HEAD = `69a35a7`）。
> 差异规模：48 个文件、+2195 / −887——但**大部分已不需要搬**：master 在 `5eb54b5..689c2e4` 四个提交里用另一套实现覆盖了旧版 PR-1~PR-5 的大部分内容（详见 §2）。

---

## 1. 这批改动要解决什么

起因是 CI run `51878913417`（PR 标题 `hook syscall ppoll pselect futex`）的多平台失败：

| 现象 | 根因 | 状态 |
|---|---|---|
| `armv7` / `thumbv7neon`（32 位）编译失败 | `c_long::from(u32)` 在 32 位无 `From`；`SigsetArgpack` 32 位 `dead_code` | ✅ master 已修（`SigsetArgpack` 有 `cfg(target_pointer_width)`；`syscall_futex` 随 futex 一起待重写） |
| macOS `std_condvar_co` 在 `preemptive` 下必失败 | Apple std `Condvar::wait_timeout` 走 `pthread_cond_timedwait_relative_np`（未 hook）+ monitor 无状态打断 → condvar 等待被信号打断返回伪 `0` | 🟡 hook 已补（未提交）；打断问题待 PR-C |
| 协程在 syscall 期间被反复打断 | monitor 发送侧只看时间戳、不看协程状态 | ❌ 未做（PR-C） |
| 独立协程（`Return` 类型与 scheduler 不同）无法被抢占 | handler 把类型无关指针回铸成 `Coroutine<'_, (), (), Option<usize>>`，`CoroutineState<Yield, Return>` 大小随 `Return` 变化 → 布局错配 | ❌ 未做（PR-C） |
| work-steal 后 worker/task 在错误的池/调度器上下文执行 | 旧 `Listener` 机制无法表达「谁在哪个上下文执行」 | ❌ 未做（PR-B） |
| Linux/Android `SYS_futex`（std `Mutex`/`Condvar` 的底层）不可让出 | 无 `futex` dispatch，`syscall()` 未 interpose | ❌ 未做（PR-A，且分支实现有问题需重写） |

台账：分支 `BUGS.md` 新增 B21（futex 绝对/相对超时）、B22（select/poll 负 timeval panic）、B23、B24（work-steal 池归属）、B25（Apple condvar）、B26（32 位交叉编译）、B27（抢占源头状态化 + 类型无关化）。**master 的 BUGS.md 只到 B20，这些都还没登记。**

---

## 2. 现状盘点：master 已有什么（不要重复搬）

`master`（`689c2e4`）相对 merge-base `08937cb` 的四个提交（`5eb54b5`/`f25d255`/`4a54c6b`/`689c2e4`）已落地：

| 旧文档分组 | master 现状 | 说明 |
|---|---|---|
| PR-1 hook 基础设施 | ✅ 已落地，形态不同 | `REAL_SYSCALLS` 注册表（`common/constants/mod.rs`）、`impl_real_syscall!` per-syscall `LazyLock`（`constants/unix.rs`）、`syscall/unix/syscall.rs` 路由器（527 行，ppoll/pselect6 分支）、重入保护**内联**在 `syscall/mod.rs`（`SYSCALL_DEPTH_KEY`/`is_reentrant`/`ReentrantGuard`，无独立 `common/reentrant.rs`）。**`impl_hook!(SYSCALL, ...)` 被注释禁用**（`hook/src/syscall/unix.rs`，注释：`todo 当完成futex部分，才能hook syscall`）→ 路由器目前生产不可达 |
| PR-2 32 位修复 | ✅ 已落地 | `SigsetArgpack` 的 `cfg(target_pointer_width = "64")` 在；`syscall_futex` 待 PR-A 重写时沿用自然 C 类型传参 |
| PR-3 select/poll/ppoll/pselect + 超时辅助 | ✅ 已落地，且更多 | 另有 `epoll_wait`/`epoll_pwait`（**分支反而没有**）；`common/mod.rs` 有 `duration_from_timespec`/`duration_from_timeval`/`duration_into_timeval`/`wait_slices`/`get_timeout_time`。**缺 futex** |
| PR-4 condvar hook | ✅ 基本落地 | `pthread_cond_wait`/`pthread_cond_timedwait` 已 hook（NIO SLICE 分片）；`pthread_cond_timedwait_relative_np` **本次工作区已补**（未提交，含测试） |
| PR-5 signal 能力 | ✅ 能力在、未接线 | `signal/mod.rs`+`unix.rs` 有 `Signal`/`SignalGuard`/`block_internal_signals`，全仓库无调用方 |
| PR-6 EventBus/池/调度器重构 | ❌ 未做 | 见 §3 PR-B |
| PR-7 抢占状态化 + 类型无关化 | ❌ 未做 | 见 §3 PR-C |

**未提交的工作区改动**（即 PR-4 收尾，待提交）：`pthread_cond_timedwait_relative_np` 全链路（`SyscallName` 变体、`impl_real_syscall!`、`syscall_mod!`、`impl_hook!`，均 `#[cfg(target_vendor = "apple")]`）+ `open-coroutine/{examples,tests}/std_condvar_co.rs`（macOS 门控）。实现要点：预算用 `Instant`（monotonic）而非分支版的 `now()`（wall clock）；保留本地 timedwait 的 `preemptive`+`Monitor` early-out。macOS 实测通过（yield 正常、超时精确、真实线程 notify 可唤醒）。

---

## 3. 剩余差异 → 建议的 PR 分组

### PR-A · futex dispatch + `syscall()` interposition（Linux/Android）

**动机**：std `Mutex`/`Condvar` 在 Linux/Android 的底层等待走 `syscall(SYS_futex, FUTEX_WAIT[_BITSET])`，没有 libc 符号，只能经 `syscall()` 到达；目前 `syscall()` 未 interpose，futex 在内核里阻塞线程。

**文件**
- `core/src/syscall/unix/futex.rs`（分支 148 行）：轮询 futex 字 + `EventLoops::wait_event` 分片模拟 `FUTEX_WAIT`/`FUTEX_WAIT_BITSET`；其余 cmd 透传
- `core/src/syscall/unix/syscall.rs`：放开 `SYS_futex` 路由分支（现为注释）
- `core/src/syscall/unix/mod.rs`：`syscall_mod!` 加 `futex`（linux/android 门控）
- `hook/src/syscall/unix.rs`：放开 `impl_hook!(SYSCALL, syscall(number, ...))`
- `open-coroutine/examples/syscall_co.rs` + `tests/syscall_co.rs`（随本 PR）
- `BUGS.md`：登记 B21 相关条目

**⚠️ 重要：不要直接 cherry-pick 分支的 `futex.rs`。** 分支实现被作者判定有问题（`syscall-20261225` 的 `SYS_futex` 路由 + hook 是被主动禁掉的前身；B21 记的 `FUTEX_WAIT_BITSET` 绝对/相对超时混淆虽在分支上"fixed (unverified)"，但 WSL 运行时验证一直 pending）。建议：以分支 `futex.rs` + `syscall.rs` 路由器为底稿**重写/审查**，重点核对 `FUTEX_WAIT_BITSET` 的 `CLOCK_REALTIME`/`CLOCK_MONOTONIC` 绝对 deadline 语义，并在 WSL/Fedora 上跑 `syscall_co` + `std_condvar_co`（后者在分支上就是为这个写的）再合。

**依赖**：无（master 的路由器/注册表已就位，只差放开开关）。

---

## PR-B · EventBus 取代 Listener + 协程上下文注入 + 池/调度器重写

**动机**：work-steal 迁移后 worker/task 在「错误的池/调度器」上下文执行、`running` 计数与 owner 归属错乱（分支 B24 / master B21）；旧 `Listener` 机制无法表达「谁在哪个上下文执行」。

### B1 · 协程上下文注入 —— ✅ 已落地（`52be466`，BUGS.md B21）

只保留 Listener 机制，把「执行上下文指针」注入每个协程的 `CoroutineLocal`：

- `core/src/common/constants/mod.rs`：`CURRENT_SCHEDULER_KEY`/`CURRENT_COROUTINE_POOL_KEY`/`CURRENT_EVENT_LOOP_KEY`/`OWNER_CTX_KEY`（`CURRENT_EVENT_BUS_KEY` 随 bus 再加）
- `core/src/coroutine/local.rs`：`put_ref`/`get_ref`/`get_mut_ref`/`remove_ref`（存引用地址不装箱；`remove` 会 free 故 ptr 条目必须走 `remove_ref`）+ `BindCoroutineContext` trait + `CoroutineLocalGuard`（TLS context 栈，`enter` 压栈/Drop 弹栈，替代参数穿透）
- `core/src/common/macros.rs`：`impl_current_for!` 可选 `local_key`，`current()` 先查协程 local 注入值再回退 TLS
- `core/src/scheduler.rs`：`BindCoroutineContext` impl（bind/unbind 对称）、`submit_co_with_owner<O>(owner_ctx: &O)` 写 `OWNER_CTX_KEY`、`try_timeout_schedule` 内 `CoroutineLocalGuard::enter` + 每次 resume 前 `bind_all`/后 `unbind_all` 注入清理
- `core/src/co_pool/mod.rs`：`bind_context`（只写 POOL key）、`increment/decrement_running`（原子）、`submit_co` 先计数后提交（失败回滚）、`rebind_worker_pool` 所有权随执行池转移、`try_*_schedule_task` 各自 `enter` guard
- `core/src/co_pool/creator.rs`：改从 `local.get_ref` 读 owner/current 池引用做跨池 accounting（零 unsafe）
- `core/src/io/event_loop.rs`：`bind_context`（只写 EVENT_LOOP key）、`wait_event` 调度分支 `enter` guard

### B2 · EventBus 取代 Listener + 池/调度器重写 —— ⬜ 待做

**文件**（沿用分支设计，按上轮融合结论修正）
- `core/src/common/event.rs`（**新增**）：泛型 type-erased bus —— `Event` trait + `EventSubscriber<E>`/`EventFilter<E>`，`type_name::<E>()` 路由；`Rc` 快照分发替代 `dispatching`+`pending_removals`；parent 链 `*const EventBus`；订阅期环检测 + 发布期重入保护；`impl_event_bus_methods!` 宏（借自 part3）
- `core/src/common/constants/mod.rs`：补 `CURRENT_EVENT_BUS_KEY`
- `core/src/coroutine/listener.rs`（**删除**）、`core/src/coroutine/{mod,state,korosensei}.rs`（`change_state` 发布事件、`Coroutine` 持 child bus + parent 指针、移除 Listener）
- `core/src/scheduler.rs`：`events` bus 字段、`subscribe`/`subscribe_filtered`、三队列重构（`check_ready` 已具备基础）
- `core/src/co_pool/{mod,creator,task}.rs`：creator 改 typed `EventSubscriber`、task 结果按 owner 路由（`TaskKey`）
- `core/tests/scheduler.rs`：移植 part3 `scheduler_event_bus*` 三个测试场景（父子作用域/过滤/退订/panic 隔离）
- `core/docs/{cn,en}/{coroutine.md,coroutine-pool.md}`、`BUGS.md`（B22/B23 按实际对应关系登记）

**约束**（已确认）：保留 `Coroutine<'c>` 生命周期；无 `Arc`（单线程 bus，`Rc` 快照即可）；事件可携带真实 `&'a CoroutineLocal<'c>` 借用（`type_name` 不要求 `'static`）；`EventSubscription` 用 RAII Guard（不用 part3 的 drop-不退订 handle）；不引入 `Arc<CoroutineLocal>`/`String` key。

**依赖**：B1 已落地（ctx 注入是 bus 的地基）。**注意**：分支的 `common/mod.rs` 还多了 `pub mod event`/`pub mod reentrant`/`get_slices`——`event` 随本组、`reentrant` 随 PR-D、`get_slices` 若无调用方可不搬。

---

## PR-C · 抢占源头状态化 + 抢占/取消类型无关化

**动机**：(a) monitor 发送侧无状态感知 → 协程在 syscall 期间被每 1ms 一次 SIGURG 打断（macOS condvar 伪唤醒，B25 后半）；(b) 抢占路径绑死 `(Param, Yield) == ((), ())` → 独立协程不能被抢占 + 指针回铸布局错配（B27）。

**文件**
- `core/src/common/constants/mod.rs`：`PREEMPT_THRESHOLD`（10ms）
- `core/src/monitor/{mod,unix,windows}.rs`：per-thread slot 改为「当前 Running 的协程」事实 —— `running_id`/`running_since`/`threshold_ns`/`has_value`（全标量、无协程指针）；`arm`/`disarm`/`publish_span`/`publish_running`/`publish_not_running`/`publish_no_value`；发送条件 = 当前协程 Running **且** 有让出值 **且** 超阈值
- `core/src/coroutine/mod.rs`：模块级线程本地 `RunningCo { id, co, suspend, cancel }`（类型擦除 vtable，在 `resume_with_preempt_after` 单态化处生成）；`resume_with_preempt_after(arg, threshold, value)`；`suspend_current_for_preempt()`/`cancel_current()`
- `core/src/coroutine/korosensei.rs`：`preempt_yield`/`cancel_yield` 两个值槽
- `core/src/coroutine/suspender.rs`：`Suspender::cancel_with(value)`（消除 `suspend_with(zeroed())` UB）、`cancel()` 收窄到 `Yield = ()`
- `core/src/coroutine/state.rs`：`change_state` 在状态替换后发布 running/not_running
- `core/src/scheduler.rs`：池内协程改走 `resume_with_preempt_after((), PREEMPT_THRESHOLD, ())`，创建时写 `cancel_yield = Some(())`
- `core/tests/coroutine.rs`：`coroutine_preemptive`/`coroutine_cancel` 适配
- `core/docs/{cn,en}/monitor.md`、`BUGS.md`（B25 收尾 + B27）

**依赖**：**必须在 PR-B 之后**（`change_state`/`scheduler.rs`/`co_pool` 形状冲突，且 B 的 ctx 注入是 C 的身份校验基础）。

**语义变化（PR 描述需写清）**：普通 `resume()` 不再隐含可抢占 —— 新协程没有让出值 → 不可抢占（安全降级）。

---

## PR-D · `common/reentrant.rs` 泛型化（可选，建议并入 PR-B 或单独小 PR）

分支把重入深度从 `syscall/mod.rs` 内联实现抽成 `common::reentrant::{ReentrantGuard, is_reentrant}`（按 key 参数化）。master 的内联版功能等价（B14 修复已在）。**仅当 PR-B/C 需要在 syscall 之外复用重入保护时才值得搬**；否则跳过，避免无谓 churn。

---

## PR-E · 文档与台账（随对应功能 PR 走，不单独成 PR）

- `AGENTS.md`：分支新增「Tests: ask first」「Reuse existing infrastructure」「`libc::syscall` interposition」三节 —— 前两节是工作规则可随时合，第三节随 PR-A
- `README.md` / `README_ZH.md`：**注意方向**——diff 显示分支的 IOCP 描述比 master 旧，**不要**用分支版回退 master 的
- `BUGS.md`：B21~B27 按 PR-A/B/C 分次登记（注意按 master 实际实现重写描述，别照抄分支文本）
- `core/docs/{cn,en}/monitor.md` → PR-C；`coroutine*.md` → PR-B
- `temp/open-coroutine-branch-vs-master-pr-split.md` 本文件 → 合并 master 时处理

---

## 4. 建议顺序与依赖

```
PR-A (futex + syscall hook)   独立，可先行 —— 但 futex 实现需重写审查
PR-B (EventBus + 池/调度器)   独立，可与 PR-A 并行
PR-C (抢占状态化 + 类型无关)   依赖 PR-B
PR-D (reentrant 泛型化)       可选，并入 PR-B 或跳过
PR-E (文档/台账)              随各 PR 分摊
```

**搬运方式警告**：master 与分支在 `syscall/unix/{syscall,select,pselect,pthread_cond_timedwait}.rs`、`common/{mod.rs,constants/*}`、`hook/src/syscall/unix.rs`、`syscall/mod.rs`、`syscall/unix/write.rs` 上**都有分歧**（重入保护位置、epoll hook、futex 开关、relative_np 实现细节）。这些文件**不要整文件 cherry-pick**，只按 §3 的清单摘需要的 hunk；select.rs/pselect.rs 的差异仅是变量改名/排版，**不值得搬**。

---

## 5. 验证清单（macOS 开发机；每个 PR 都要跑）

> 本节按 **macOS 开发机**实际流程写。Windows 开发机的等价流程见 `agents/skills/oc-selftest/SKILL.md`，两边脚本同名不同驱动方式，别混用。

```bash
# ① 静态检查（宿主机直接跑，所有 PR 必做）
cargo +nightly fmt --all -- --check
cargo +stable clippy --all -- -D warnings
cargo +stable clippy --all --all-features -- -D warnings

# ② 单测（仓库要求串行：共享进程级队列/静态量；RUST_TEST_THREADS=1 或 -- --test-threads=1）
RUST_TEST_THREADS=1 cargo +stable test --workspace --all-features

# ③ macOS 宿主自测 = CI 的 ci.sh + ci-preemptive.sh（aarch64-apple-darwin，stable）
./agents/skills/oc-selftest-macos/oc-macos-selftest.sh
# 日志：log/oc-macos-ci@*.log、log/oc-macos-ci-preemptive@*.log

# ④ Linux 运行时：prlctl 驱动 Fedora VM（aarch64-linux），guest 内跑同一组 ci.sh/ci-preemptive.sh + io_uring 行
./agents/skills/oc-selftest-macos/oc-fedora-selftest.sh
# 日志：log/oc-fedora-ci@*.log、log/oc-fedora-ci-preemptive@*.log

# ⑤ Windows 运行时：prlctl 驱动 Windows 11 VM，guest 内跑 ci.bat/ci-preemptive.bat
./agents/skills/oc-selftest-macos/oc-windows-selftest.sh
# 日志：log/oc-windows-ci@*.log（guest 内经 \\Mac\Home\... 写回）

# ⑥ 一键全量（推荐）：自动起停 VM、严格串行 macos → fedora → windows；
#    同时只允许一台 VM 运行，用完即关。可传子集，如 ./selftest.sh fedora macos
./agents/skills/oc-selftest-macos/selftest.sh
```

**各 PR 的侧重**：

- **PR-A（futex/syscall）**：④ 必跑——futex 是 Linux/Android 路径，macOS/Windows 自测覆盖不到；Fedora VM 是 aarch64-linux，`SYS_futex` 路径与 x86_64 一致可验证。x86_64-linux 的 io_uring 行 CI 独跑，VM 覆盖不到，靠 CI 兜底。
- **PR-B/C（EventBus/抢占）**：③④⑤ 全跑——monitor/preemptive 是 unix+windows 双后端，且 B/C 改的是调度器核心，三端都要过 `ci` + `preemptive,ci` 两套矩阵。
- **PR-D（reentrant，可选）**：①② 即可。

**注意**：

- 三环境**必须串行**，且同一时刻只允许一台 VM 在跑（`selftest.sh` 已编排；手动跑时测完 Fedora 立刻 `prlctl stop "Fedora 36 ARM64"` 再起 Windows，反之亦然）。
- `prlctl` 依赖 `/bin/ps`，在部分沙箱环境会被拒（`Operation not permitted`）——此时 VM 自测需在自己的终端跑，静态检查不受影响。
- 32 位交叉编译（`armv7`/`thumbv7neon`）本机无对应 target/工具链，交给 CI 覆盖；本地如需可 `rustup target add` + clang 包装 `CC_*`，非必需。

---

## 6. 已知遗留 / 坑（别重复踩）

1. **同线程协作式 notify 必然丢失**（已实测确认）：condvar 的 NIO 分片让出期间没有任何线程阻塞在内核 condvar 等待里，同线程协程发的 `pthread_cond_signal`/`notify_one` 按 condvar 语义直接丢弃 —— waiter 协程永远等不到。跨 OS 线程的 notify 不受影响（实测 ~145ms 唤醒）。根治需要 `pthread_cond_signal`/`broadcast` hook + 协程等待队列（不在本批范围）。
2. **全链路类型假设**（PR-C 未覆盖）：`SchedulableCoroutine::current()` 被 25+ 处调用（syscall facade、reentrant 深度、event loop、co_pool…），把类型无关指针回铸成 `Coroutine<'_, (), (), Option<usize>>`；独立协程（`Return != Option<usize>`）在 hook 打开时触发 syscall facade 仍会错位读写 `state`。彻底解决需把「相位」从泛型 `CoroutineState<Yield, Return>` 拆成非泛型存储。
3. **nested resume span**（PR-C 内部曾踩）：monitor 若按「resume span」记账，同线程外层协程的 span 会覆盖内层 → `armed_id` 与「当前 Running 的协程」不一致 → handler 放弃抢占 → 外层忙循环协程永不让出 → 内层等待方永不被调度。最终实现按「当前 Running 的协程」发布事实。
4. **`Monitor::arm` 触发的 `sigaction` 必须发生在 `self.running()` 之后**：否则 facade 状态记账错位，`running()` 变空操作 → 运行状态从未发布 → 抢占彻底失效。
5. **信号打断 condvar**：macOS 上被信号打断的 `pthread_cond_timedwait*` 返回 `0`（不是 EINTR），与真实 `cond_signal` 不可区分 —— PR-C 源头修复后 syscall 期间不再收信号；`pthread_cond_timedwait{,_relative_np}.rs` 里的 `preemptive`+`Monitor` early-out 是过渡兜底（文件里已有 `// todo 完成重构后，这里不会再收到信号`）。
6. **prlctl 沙箱限制**：本机 `prlctl` 依赖 `/bin/ps`，在沙箱内被拒，Fedora/Windows 自测无法代跑。
7. **分支 futex 实现有前科**：`SYS_futex` 路由 + `impl_hook!(SYSCALL)` 在分支上是被禁用状态的产物；B21 的超时语义修复未经运行时验证。PR-A 必须重写审查 + Linux 实测，不能照搬。

---

## 7. 仓库规则提醒（`AGENTS.md`）

- 一次一件事：一个 PR 一个功能；发现别的问题先记录（`BUGS.md` 台账）再单独开 PR。
- **测试需先征得同意**：新增 `#[cfg(test)]`、新测试文件、给既有测试加断言，都要先问过用户。
- 修 bug 同步更新 `BUGS.md` 对应条目（状态/根因/验证方式），同一提交内完成。
- 注释解释「为什么」；`TODO` 必须带 scope 与退出条件。
- 提交信息带 AI 协作声明（`Submitted-By` / `AI-Assisted` / `Coding-Agent` / `Model`），PR 描述需含问题、行为变化、兼容性、验证记录。
