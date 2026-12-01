# TODO.md — open-coroutine 待办（中文）

> 本文件记录待办事项，跟随项目走。bug 级已知问题另见 `BUGS.md`（英文台账）。
> 最后更新：2026-11-28

## 一、核心缺陷（优先级最高）

- [x] **notify_queue 无锁数据竞争**（`core/src/monitor.rs`）：`UnsafeCell<HashSet>` 多线程并发访问是 UB。改法：每线程一槽的 lock-free 原子表。注意 Mutex/RwLock/DashMap 都证明会死锁——listener 在协程线程上同步广播，信号可打断持锁窗口。已实现为懒加载分块槽位表（`notify_chunks`，CAS 发布、TLS 认领、`remove` 用 CAS 防 stale node 误清），见 BUGS.md B10。
- [ ] **绑核目标与线程数来源错误**（`core/src/net/event_loop.rs` + `common/constants.rs::cpu_count`）：`num_cpus::get()` 数的是在线 CPU 总数，不感知 cgroup quota/cpuset/affinity mask；`CoreId{id: loop_index}` 假设可用核是 0..n-1 连续编号，容器里 cpuset 为 8-15 时 `sched_setaffinity` 全部失败且 `set_for_current` 返回值被忽略（只 log false，线程静默漂浮）。修法：线程数默认 `core_affinity::get_core_ids().len()`（或 `available_parallelism()`），绑核目标直接取枚举列表第 i 项，绑定失败至少 `warn!`；`cpu_count()` 的其他调用点（work_steal 队列大小等）需统一语义。`event_loop_size` 配置项保留为"降档覆盖"（少用核给其他进程），缺省走自动探测。
- [ ] **facade 状态机不支持嵌套不同 syscall**：`NioPthreadMutexLock` 内调 `trylock` 导致外层 `Syscall(lock,Executing)` 被 trylock 的 `co.running()` 销毁 + 每次调用至少一次 spurious `error!` 日志。修法：Nio impl 持真实 trylock fn_ptr 绕过 interpose，或 facade 加嵌套 syscall 守卫。
- [ ] **FUTEX_WAIT 未 hook**：std Mutex/Condvar 竞争路径仍走真阻塞，可把调度线程拖回内核。**同时是接入 nydus 等混合 sync/async 架构的前置条件**（tokio `block_on`/`blocking_recv` 的 park 底层就是 futex）。
- [ ] **NotifyNode 按 pthread 记账而非协程 + 墙钟计时**（A/B）：线程切换协程间 timestamp 不清零会误伤接班者；改用 `CLOCK_THREAD_CPUTIME_ID`。
- [ ] **SIGURG 与 TCP urgent data 信号复用冲突**（D）：考虑换 `SIGRTMIN+N`（避开 NPTL 占用的 RTMIN/RTMIN+1）。
- [ ] **惊群/抢占粒度**（E）：过期节点集中 `pthread_kill` → 批量 resume 惊群；10ms 量子对延迟敏感任务偏粗。
- [ ] **pthread_mutex_trylock 轮询开销**：每次 EBUSY 走完整 interpose+facade+MonitorListener submit/remove 链路（SLICE=10ms/轮），重竞争下开销可观——与嵌套 syscall 修复一并处理。
- [ ] **PR#444 Windows WaitOnAddress 透传残留**：协程内 INFINITE 等待会冻住 event loop 线程，同线程互斥 std::Mutex 竞争即死锁——注释"µs 级可接受"偏乐观，可在 PR 中加强说明。
- [ ] **hook dispatch 上下文感知豁免**（`hook/src/syscall/{unix,windows}.rs` 判定入口 + `core/src/syscall/`）：解锁 poll/epoll_wait/pthread_mutex_lock/unlock/WaitOnAddress 等当前 unhook 项的前置基础。机制：hook 入口判定"当前是否处于 scheduler/event loop 自身的等待路径"（unix 侧是 mio poller 的 poll/epoll_wait，Windows 侧是 IOCP operator/同步原语的内部等待），是则直接走 `REAL_SYSCALLS` 原始指针放行、不进入协程 dispatch。难点：协程就跑在 event loop 线程上，"event loop 等待窗口"与"协程执行窗口"同线程交错，需用 TLS 标记精确包住 selector/operator 的等待调用；且 mio/std/parking_lot 等第三方按名调用不经过我们的代码，`REAL_SYSCALLS` registry 对其不可见，豁免只能发生在 dispatch 判定处。退出条件：上述 syscall 可 hook 且 event loop 不自死锁，unix+windows 双端测试通过。

## 二、PR #444 评审遗留

- [ ] `#[cfg(not(macos))]` 覆盖面过宽：收窄到已验证平台（linux/android）。BSD/Solaris/musl 未验证 dlsym 内部锁类型与 once_cell/std::sync::Once 实现。
- [ ] `scheduler_pthread_mutex_lock` 测试绕过 interpose 直连 core，且 `fetch_add` 原子操作无法验证互斥性——需在 hook/open-coroutine crate 写走 libc 符号的真实测试。

## 三、外部集成评估（远期，OC 成熟后再动）

### nydus v3（CNCF Dragonfly sub-project，已拉取至 `~/Desktop/nydus`）

**现状评估**：
- FUSE worker 线程 4-16 个是并发上限（`nydus/src/bin/nydus/fuse.rs:139` `default_parallelism(4,16)`）
- stalled read 占线程是项目自己注释承认的（`nydus-config/src/lib.rs:65-68`）
- `read_at` 全同步：`backend.get()` → `block_on` 桥接共享 tokio runtime → mpsc `blocking_recv` → zstd 解压
- Registry backend 在 `nydus-backend/src/registry/`；Local backend 的 `pread_exact` 是真 syscall 路径

**接入前置条件**：
1. FUTEX_WAIT hook（见核心缺陷第 3 条）——`block_on`/`blocking_recv` 的 park 底层就是 futex
2. fuser worker 线程模型需改为每线程跑 OC scheduler（侵入式改造）
3. 收益是省线程/内存而非吞吐——benchmark 必须打"高并发冷启动 read"场景

**切入策略**：
- 先做 read 路径 PoC benchmark（OC vs 现版比线程数/内存/p99）
- 最小侵入试验田：Local backend 的 `pread_exact` 真 syscall 路径，不动 tokio bridge
- 切入点是"一线程一等待"的税，不是推销协程概念

## 四、已完成

- [x] `remaining_stack` 修复：SP 反查 StackInfo + `saturating_sub`（`core/src/coroutine/mod.rs` + `korosensei.rs` 线程侧同款），`cargo test -p open-coroutine-core` 全绿
