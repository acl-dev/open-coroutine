# open-coroutine `syscall-20261225` vs `master` 改动梳理（已提交部分）

> 目的：给下一次会话把这一坨改动**拆成一批互相独立的 PR**。
> 范围：`master...syscall-20261225`（HEAD = `a15e64c`），16 个提交、51 个文件、+3238 / −660。
> **不包含**工作区未提交的改动（当前仅有 `agents/skills/oc-selftest-macos/oc-windows-selftest.{sh,bat}` 两个文件，与本次功能无关）。

---

## 1. 这批改动要解决什么

起因是 CI run `51878913417`（PR 标题 `hook syscall ppoll pselect futex`）的多平台失败：

| 现象 | 根因 | 对应分组 |
|---|---|---|
| `armv7` / `thumbv7neon`（32 位）编译失败 | `c_long::from(u32)` 在 32 位无 `From` 实现；`as c_int` 退化成 `i32 as i32` 触发 `trivial_numeric_casts`；`SigsetArgpack` 在 32 位下 `dead_code` | PR-2 |
| macOS `std_condvar_co` 在 `preemptive` 下必失败 | Apple 的 std `Condvar::wait_timeout` 走 `pthread_cond_timedwait_relative_np`（未被 hook）→ 协程在内核阻塞时被 monitor 每 1ms 一次 SIGURG 打断 → macOS 上被信号打断的 condvar 等待返回 `0`（伪唤醒）→ std 判定「已唤醒」，`timed_out()` 为 false | PR-4 + PR-7 |
| 协程在 syscall 期间被反复打断 | monitor 发送侧只看时间戳、不看协程状态 | PR-7 |
| 独立协程（`Return` 类型与 scheduler 不同）无法被抢占 | handler 把类型无关指针回铸成 `Coroutine<'_, (), (), Option<usize>>`，而 `CoroutineState<Yield, Return>` 大小随 `Return` 变化 → 布局错配 | PR-7 |

台账见仓库 `BUGS.md`：**B21**（futex 绝对/相对超时）、**B25**（Apple condvar）、**B26**（32 位交叉编译）、**B27**（抢占源头状态化 + 类型无关化，本次新增）。

---

## 2. 提交序列（master → HEAD）

| # | commit | 主题 | 主要文件 |
|---|---|---|---|
| 1 | `1100c1d` | add more syscall hook：hook 基础设施 + futex/select/poll/ppoll/pselect | `core/src/common/constants/*`、`core/src/common/mod.rs`、`core/src/syscall/unix/{syscall,futex,select,poll,ppoll,pselect}.rs`、`hook/src/syscall/unix.rs` |
| 2 | `2221093` | syscall 示例/测试 | `open-coroutine/examples/syscall_co.rs`、`open-coroutine/tests/syscall_co.rs` |
| 3 | `d242696` | 小修（creator/常量/状态机/调度器对齐） | `core/src/co_pool/creator.rs`、`core/src/coroutine/{korosensei,state}.rs`、`core/src/scheduler.rs` |
| 4 | `eec6689` | 调度器/事件总线重构（新增 `common/event.rs`） | `core/src/common/event.rs`(新 520行)、`core/src/co_pool/{mod,creator,task}.rs`、`core/src/scheduler.rs`、`core/src/coroutine/state.rs` |
| 5 | `e461611` | 删除旧 `Listener` 机制 + 文档 | `core/src/coroutine/listener.rs`(删)、`core/src/common/event.rs`、`core/src/coroutine/{mod,state}.rs`、`core/docs/**` |
| 6 | `a97b8d3` | 重入保护（`common/reentrant.rs` 新增） | `core/src/common/reentrant.rs`(新)、`core/src/syscall/mod.rs`、`core/src/syscall/unix/{syscall,write}.rs` |
| 7 | `69ecfd0` | event.rs / 池精简 | `core/src/common/event.rs`、`core/src/co_pool/*`、`core/src/scheduler.rs` |
| 8 | `bdbb0dd` | event.rs / scheduler 再精简 | `core/src/common/event.rs`、`core/src/scheduler.rs` |
| 9 | `e47dd71` | 台账 | `BUGS.md` |
| 10 | `69cc308` | 协程上下文注入（scheduler/event bus/pool/event loop/owner ctx 注入协程 local） | `core/src/coroutine/local.rs`、`core/src/common/{constants/mod.rs,event.rs,macros.rs}`、`core/src/co_pool/{mod,creator}.rs`、`core/src/scheduler.rs`、`core/src/io/event_loop.rs` |
| 11 | `15bc75e` | 池/调度器/event loop 继续调整 | `core/src/co_pool/mod.rs`、`core/src/coroutine/local.rs`、`core/src/io/event_loop.rs`、`core/src/scheduler.rs` |
| 12 | `ddb7c20` | Apple condvar：`pthread_cond_timedwait_relative_np` hook + signal 屏蔽能力 + 32 位修复 | `core/src/syscall/unix/pthread_cond_timedwait_relative_np.rs`(新)、`core/src/signal/{mod,unix}.rs`、`core/src/common/constants/{mod,unix}.rs`、`core/src/syscall/unix/{mod,syscall}.rs`、`hook/src/syscall/unix.rs` |
| 13 | `ad00916` | `pthread_cond_wait` hook + `pthread_cond_timedwait` 调整 | `core/src/syscall/unix/{pthread_cond_wait.rs,pthread_cond_timedwait.rs}`、`hook/src/syscall/unix.rs` |
| 14 | `6268c2d` | 抢占源头状态化（monitor 按「当前 Running 的协程」判定） | `core/src/monitor/{mod,unix,windows}.rs`、`core/src/coroutine/{mod,state}.rs`、`core/src/common/constants/mod.rs`、`core/docs/**` |
| 15 | `a15e64c` | 抢占/取消类型无关化（`RunningCo` vtable + 两个让出值槽） | `core/src/coroutine/{mod,korosensei,suspender}.rs`、`core/src/monitor/*`、`core/src/scheduler.rs`、`core/tests/coroutine.rs` |
| 16 | （含在 #12 `ddb7c20` 内） | 32 位交叉编译修复 | `core/src/common/constants/unix.rs`、`core/src/syscall/unix/syscall.rs` |

> ⚠️ 这些提交是**重构中间态**：逐个 cherry-pick 到 master 往往编译不过（例如 #4 依赖 #10 的上下文注入、#15 依赖 #6/#7 的池形状）。
> **建议按「最终文件状态」整体搬运**：用 `git diff master...HEAD -- <路径集>` 生成补丁，或先在分支上 squash，再 cherry-pick。

---

## 3. 功能分组（建议的 PR 单元）

### PR-1 · syscall hook 基础设施（真实入口注册表 + `libc::syscall` 路由 + 重入保护）

**动机**：被 hook 的 libc 入口需要拿到「真实入口」而不是再次进 dispatch；同时 `futex` 没有 libc 符号，只能通过 `syscall(SYS_futex, …)` 到达，因此需要一层可按 `SYS_*` 路由的 interpose。

**文件**
- `core/src/common/constants/mod.rs`：`SyscallName` 枚举扩展、`REAL_SYSCALLS` 数组（按枚举下标索引）、`register_real_syscall()` / `real_syscall_ptr()`
- `core/src/common/constants/unix.rs`：`impl_real_syscall!` 宏 + 每个 syscall 的真实入口 `LazyLock`（hook 注册优先 → `dlsym(RTLD_NEXT)` → 直接 import）
- `core/src/syscall/unix/syscall.rs`（**新增 ~529 行**）：`Syscall` trait、`SyscallFacade`、`SyscallRouter`（`SYS_ppoll` / `SYS_pselect6` / `SYS_futex` 等分支，`VaList` 参数搬运，`sigset_argpack` 处理）
- `core/src/common/reentrant.rs`（**新增 ~128 行**）：`ReentrantGuard` / `depth()` / `is_reentrant()`（按 key 的线程/协程级重入深度）
- `core/src/syscall/mod.rs`：`SYSCALL_DEPTH_KEY`、`impl_facade!` 接入 `ReentrantGuard`（修 B14：日志 `write` → hook → 递归 dispatch 打乱外层 syscall 状态）
- `core/src/syscall/unix/write.rs`：write 走统一 dispatch
- `hook/src/syscall/unix.rs`：`impl_hook!(SYSCALL, syscall(number, ...))`

**风险**：`syscall.rs` 的路由表很大且用 `VaList` 搬参数，容易出错；`SA_RESTART`/errno 语义要保持。

---

### PR-2 · 32 位交叉编译修复（可独立先合）

**动机**：`armv7` / `thumbv7neon` CI 编译失败。

**文件**
- `core/src/common/constants/unix.rs`：`syscall_futex` 改为按自然 C 类型传六个参数（`ptr`/`c_int`/`u32`…），返回值保留 `c_long → c_int` 收窄并 `#[allow(trivial_numeric_casts)]`
- `core/src/syscall/unix/syscall.rs`：`SigsetArgpack` 加 `#[cfg(target_pointer_width = "64")]`（只在 `SYS_pselect6` 分支构造）

**依赖**：只依赖 PR-1 的常量定义，可与 PR-1 一起走。

---

### PR-3 · 新增 unix IO syscall hook：futex / select / poll / ppoll / pselect

**动机**：让 std 的 `Mutex`/`Condvar`/IO 在协程里可让出、可抢占；顺带修 `select` 的 timeval 单位（1000× 膨胀，B8）。

**文件**
- `core/src/syscall/unix/futex.rs`（新）：`FUTEX_WAIT` 相对超时 / `FUTEX_WAIT_BITSET` 绝对超时（`CLOCK_REALTIME` / `CLOCK_MONOTONIC`）语义；用「轮询 futex 字 + `EventLoops::wait_event` 分片」模拟等待（内核无等待队列，避免 `Syscall(Executing)` 死锁）
- `core/src/syscall/unix/select.rs`、`poll.rs`、`ppoll.rs`、`pselect.rs`：统一超时解析/校验（`EINVAL`）、`wait_slices` 分片、剩余时间回写
- `core/src/common/mod.rs`：`duration_from_timespec` / `duration_from_timeval` / `duration_into_timeval` / `wait_slices` / `get_timeout_time`
- `core/src/common/constants/{mod,unix}.rs`、`core/src/syscall/unix/mod.rs`（`syscall_mod!` 注册）、`hook/src/syscall/unix.rs`

**依赖**：PR-1（真实入口/路由）、PR-2。

---

### PR-4 · condvar hook：pthread_cond_timedwait / pthread_cond_timedwait_relative_np / pthread_cond_wait

**动机**：Apple 的 std `Condvar::wait_timeout` 走 `pthread_cond_timedwait_relative_np`（**相对**单调超时），此前完全未 hook → 协程直接阻塞在内核、且被 SIGURG 打断后返回伪 `0`。

**文件**
- `core/src/syscall/unix/pthread_cond_timedwait_relative_np.rs`（新，Apple 专用）：绝对 deadline + `SLICE` 分片（内层真实等待 + `EventLoops::wait_event`），到期返回 `ETIMEDOUT`
- `core/src/syscall/unix/pthread_cond_wait.rs`（新）：无超时版本 → 无穷 deadline 复用同一分片逻辑
- `core/src/syscall/unix/pthread_cond_timedwait.rs`：改为复用同一分片逻辑（绝对 `abstime`）
- `core/src/syscall/unix/mod.rs`、`hook/src/syscall/unix.rs`（对应 `impl_hook!`）

**依赖**：PR-1/PR-2。

**已知问题（下一批再修）**：这两个 NIO 层在「协程让出期间仍持有 mutex」，`pthread_cond_signal` 又未被 hook → **无界等待会丢通知**（join 场景会挂死）。根治需要 `pthread_cond_signal`/`broadcast` hook + 协程等待队列。

---

### PR-5 · 运行时自身信号屏蔽能力（signal 模块）

**动机**：屏蔽 runtime 自己的 `SIGURG`/`SIGVTALRM`，避免它们打断 condvar 等待。

**文件**
- `core/src/signal/mod.rs`：`Signal` 枚举（`Preempt`=SIGURG / `Cancel`=SIGVTALRM）、`unblock_signal()`
- `core/src/signal/unix.rs`：`register_handler`（`SA_SIGINFO|SA_RESTART`）、`send_to_thread`（`pthread_kill`）、`unblock_signal`

**状态**：当前分支里 `block_signals` / `block_internal_signals` 已具备但**未被 condvar 路径调用**（架构调整中，见 B25/B27）。建议与 PR-4 合并，或作为独立小 PR 保留能力。

---

### PR-6 · 调度器 / 事件总线重构（EventBus 取代 Listener）+ 协程池修正

**动机**：`work-steal` 迁移后 worker/task 会在「错误的池」下执行、`running` 计数与 owner 归属错乱；旧 `Listener` 机制无法表达「谁在哪个上下文执行」。

**文件**
- `core/src/common/event.rs`（**新增 ~465 行**）：per-Scheduler 同步 EventBus —— `EventKind` 位掩码、`StateTag`、`CoIdFilter`/`Filter`、`Event { kind, co_id, old, new, local, owner }`、`Subscriber`、`SubscriptionGuard`、订阅环检测、发布重入保护
- `core/src/coroutine/listener.rs`（**删除**，旧机制）
- `core/src/coroutine/local.rs`：新增 `set_ptr` / `get_ptr` / `remove_ptr`（裸指针，零分配地存上下文指针）
- `core/src/common/macros.rs`：`impl_current_for!` 增加可选 `local_key` —— 协程 local 里的指针优先于线程本地回退
- `core/src/common/constants/mod.rs`：`CURRENT_SCHEDULER_KEY` / `CURRENT_EVENT_BUS_KEY` / `CURRENT_COROUTINE_POOL_KEY` / `CURRENT_EVENT_LOOP_KEY` / `OWNER_CTX_KEY`
- `core/src/scheduler.rs`：调度器重写（`ContextPtr`、ready/suspend/syscall 三队列、`check_ready`、协程上下文注入）
- `core/src/co_pool/{mod,creator,task}.rs`：池重写（`running` 计数、owner 绑定、`try_grow`/`try_run`、task 结果按 `(owner, task_id)` 路由）
- `core/src/coroutine/{mod,state,korosensei}.rs`：`change_state` 发布状态事件、移除 Listener
- `core/src/io/event_loop.rs`：`BindCoroutineContext` 注入、`try_schedule_task_with`
- `core/tests/scheduler.rs`（**删除**旧 listener 测试）

**依赖**：PR-1（`impl_current_for` / 常量）。

---

### PR-7 · 抢占源头状态化 + 抢占/取消类型无关化

**动机**：(a) monitor 发送侧无状态感知 → 协程在 syscall 期间被每 1ms 一次 SIGURG 打断（macOS condvar 伪唤醒）；(b) 抢占路径绑死 `(Param, Yield) == ((), ())` → 独立协程不能被抢占、且存在指针回铸的布局错配。

**文件**
- `core/src/monitor/mod.rs`：per-thread slot 语义改为「当前 Running 的协程」的事实 —— `running_id` / `running_since` / `threshold_ns` / `has_value`（全标量、无协程指针）；`arm`/`disarm`/`publish_span`/`publish_running`/`publish_not_running`/`publish_no_value`；发送条件 = 当前协程 Running **且** 有让出值 **且** 超阈值
- `core/src/monitor/unix.rs`、`core/src/monitor/windows.rs`：handler 改为「读 slot + 线程本地协程 id 校验身份」→ 完全类型无关
- `core/src/coroutine/mod.rs`：模块级线程本地 `RunningCo { id, co, suspend, cancel }`（类型擦除 vtable，在 `resume_with_preempt_after` 单态化处生成 → 回铸在同单态化内完成）；`resume_with_preempt_after(arg, threshold, value)`；`suspend_current_for_preempt()` / `cancel_current()`
- `core/src/coroutine/korosensei.rs`：`Coroutine` 新增 `preempt_yield` / `cancel_yield` 两个值槽
- `core/src/coroutine/suspender.rs`：`Suspender::cancel_with(value)`（去掉 `suspend_with(zeroed())` 的 UB）、`cancel()` 收窄到 `Yield = ()`、`on_cancel` 走类型无关入口
- `core/src/coroutine/state.rs`：`change_state` 在状态替换后发布 running / not_running
- `core/src/scheduler.rs`：池内协程改走 `resume_with_preempt_after((), PREEMPT_THRESHOLD, ())`，创建时写 `cancel_yield = Some(())`
- `core/src/common/constants/mod.rs`：`PREEMPT_THRESHOLD`（10ms）
- `core/tests/coroutine.rs`：`coroutine_preemptive` 改走抢占入口、`coroutine_cancel` 先写取消让出值

**依赖**：PR-4（condvar hook，否则 syscall 期间仍会被打断）、PR-6（`change_state` / `scheduler.rs` 形状冲突，建议在 PR-6 之后做）。

**语义变化（需在 PR 描述里写清）**：普通 `resume()` **不再隐含可抢占** —— 新协程没有让出值 → 不可抢占（安全降级，不会退化成无效 SIGURG 风暴）。

---

### PR-8 · 测试 / 示例 / 文档（随对应功能 PR 走，不要单独成 PR）

- `open-coroutine/examples/std_condvar_co.rs` + `open-coroutine/tests/std_condvar_co.rs` → 随 PR-4/PR-7
- `open-coroutine/examples/syscall_co.rs` + `open-coroutine/tests/syscall_co.rs` → 随 PR-3
- `core/docs/{cn,en}/monitor.md`（抢占策略、让出值说明、流程图） → 随 PR-5/PR-7
- `core/docs/{cn,en}/{coroutine.md,coroutine-pool.md}` → 随 PR-6
- `BUGS.md`（B21 / B25 / B26 / B27） → 随对应 PR 分次追加
- `AGENTS.md`、`README.md`、`.devin/config.local.json` → 随 PR-1

---

## 4. 建议的 PR 顺序与依赖

```
PR-1 (hook 基础设施 + 重入) ──┬─> PR-2 (32 位修复)
                             ├─> PR-3 (futex/select/poll/ppoll/pselect) ──> PR-8a(示例)
                             └─> PR-4 (condvar hook) ──> PR-5 (signal 能力)
PR-6 (EventBus + 池/调度器) ──────────────> PR-7 (抢占源头状态化 + 类型无关化) ──> PR-8b(文档)
```

- PR-1 必须最先（其它都依赖真实入口表与路由）。
- PR-6 体量最大、且与 PR-7 在 `core/src/coroutine/state.rs`、`core/src/scheduler.rs`、`core/src/co_pool/*` 有重叠 → **PR-6 先合，PR-7 再基于它**。
- PR-4 的「无界 condvar 丢通知」问题留给下一批（需要 `pthread_cond_signal`/`broadcast` hook + 协程等待队列），不要和 PR-4 混在一起。

---

## 5. 通用验证清单（每个 PR 都要跑）

```bash
# 静态检查
cargo +nightly fmt --all -- --check
cargo +stable clippy --all -- -D warnings
cargo +stable clippy --all --all-features -- -D warnings

# 单测（仓库要求串行：共享进程级队列/静态量）
RUST_TEST_THREADS=1 cargo +stable test --workspace --all-features

# macOS 本机自测（= CI 的 ci.sh + ci-preemptive.sh，debug + release）
./agents/skills/oc-selftest-macos/oc-macos-selftest.sh
# 日志：log/oc-macos-ci@*.log、log/oc-macos-ci-preemptive@*.log

# 32 位交叉编译（CI 会在 armv7/thumbv7neon 上编译）
cargo +stable check -p open-coroutine-core \
  --target armv7-unknown-linux-gnueabihf --features preemptive,ci --all-targets
# 需要 arm 交叉 gcc；没有时可用 clang 包装：
#   CC_armv7_unknown_linux_gnueabihf="clang --target=arm-linux-gnueabihf" AR_...=ar

# Windows / Fedora 环境（需本机 prlctl；CodeBuddy 沙箱内 /bin/ps 被拦，无法代跑）
./agents/skills/oc-selftest-macos/oc-windows-selftest.sh
./agents/skills/oc-selftest-macos/oc-fedora-selftest.sh
```

CI 矩阵见 `.github/workflows/ci.yml`（stable / nightly / MSRV 1.99 × 多架构交叉，含 `x86_64-apple-darwin`、`aarch64-apple-darwin`）。

---

## 6. 已知遗留 / 坑（别重复踩）

1. **无界 condvar 丢通知**（PR-4）：NIO 层在让出期间仍持有 mutex，且 `pthread_cond_signal`/`broadcast` 未 hook → 无界等待可能永久挂死（join 场景）。根治需要 condvar 的协程等待队列 + signal/broadcast hook。
2. **全链路类型假设**（PR-7 未覆盖）：`SchedulableCoroutine::current()` 被 25+ 处调用（syscall facade、reentrant 深度、event loop、co_pool…），它把类型无关指针回铸成 `Coroutine<'_, (), (), Option<usize>>`；独立协程（`Return != Option<usize>`）在 hook 打开时触发 syscall facade 仍会错位读写 `state`。彻底解决需把「相位」从泛型 `CoroutineState<Yield, Return>` 拆成非泛型存储，并让全链路类型无关可达。
3. **nested resume span**（PR-7 内部曾踩）：monitor 若按「resume span」记账（armed/armed_id），同一线程上外层协程的 span 会覆盖内层，导致 `armed_id` 与「当前 Running 的协程」不一致 → handler 放弃抢占 → 外层忙循环协程永不让出 → 内层等待方永不被调度。最终实现按「当前 Running 的协程」发布事实。
4. **`Monitor::arm` 触发的 `sigaction` 必须发生在 `self.running()` 之后**：否则 facade 的状态记账错位（`change to syscall failed`），`running()` 变空操作 → 运行状态从未发布 → 抢占彻底失效。
5. **信号打断 condvar**：macOS 上被信号打断的 `pthread_cond_timedwait*` 返回 `0`（不是 EINTR），与真实 `cond_signal` 不可区分 —— 这正是 PR-4/PR-7 要解决的根因。
6. **prlctl 沙箱限制**：本机 `prlctl` 依赖 `/bin/ps`，在 CodeBuddy 沙箱内被拒（`Operation not permitted`），Fedora/Windows 自测无法代跑，需用户在自己终端执行。

---

## 7. 仓库规则提醒（`AGENTS.md`）

- 一次一件事：一个 PR 一个功能；发现别的问题先记录（`BUGS.md` 台账）再单独开 PR。
- **测试需先征得同意**：新增 `#[cfg(test)]`、新测试文件、给既有测试加断言，都要先问过用户。
- 修 bug 同步更新 `BUGS.md` 对应条目（状态/根因/验证方式），同一提交内完成。
- 注释解释「为什么」；`TODO` 必须带 scope 与退出条件。
- 提交信息带 AI 协作声明（`Submitted-By` / `AI-Assisted` / `Coding-Agent` / `Model`），PR 描述需含问题、行为变化、兼容性、验证记录。
