# TODO.md — open-coroutine 待办（中文）

> 本文件记录待办事项，跟随项目走。bug 级已知问题另见 `BUGS.md`（英文台账）。
> 最后更新：2026-12-09

## 一、核心缺陷（优先级最高）

- [x] **notify_queue 无锁数据竞争**（`core/src/monitor.rs`）：`UnsafeCell<HashSet>` 多线程并发访问是 UB。改法：每线程一槽的 lock-free 原子表。注意 Mutex/RwLock/DashMap 都证明会死锁——listener 在协程线程上同步广播，信号可打断持锁窗口。已实现为懒加载分块槽位表（`notify_chunks`，CAS 发布、TLS 认领、`remove` 用 CAS 防 stale node 误清），见 BUGS.md B10。
- [ ] **绑核目标与线程数来源错误**（`core/src/net/event_loop.rs` + `common/constants.rs::cpu_count`）：`num_cpus::get()` 数的是在线 CPU 总数，不感知 cgroup quota/cpuset/affinity mask；`CoreId{id: loop_index}` 假设可用核是 0..n-1 连续编号，容器里 cpuset 为 8-15 时 `sched_setaffinity` 全部失败且 `set_for_current` 返回值被忽略（只 log false，线程静默漂浮）。修法：线程数默认 `core_affinity::get_core_ids().len()`（或 `available_parallelism()`），绑核目标直接取枚举列表第 i 项，绑定失败至少 `warn!`；`cpu_count()` 的其他调用点（work_steal 队列大小等）需统一语义。`event_loop_size` 配置项保留为"降档覆盖"（少用核给其他进程），缺省走自动探测。
- [x] **facade 状态机不支持嵌套不同 syscall**：`NioPthreadMutexLock` 内调 `trylock` 导致外层 `Syscall(lock,Executing)` 被 trylock 的 `co.running()` 销毁 + 每次调用至少一次 spurious `error!` 日志。**已解决**：dispatch 深度机制（`core::syscall::should_dispatch()`/`ReentrantGuard`，BUGS.md B14）使 dispatch 内的 hooked 调用直走真实入口，内调不再到达 facade；Nio impl 同时改持 `constants::unix::pthread_mutex_trylock` 真实 fn_ptr。
- [ ] **FUTEX_WAIT 未 hook**：std Mutex/Condvar 竞争路径仍走真阻塞，可把调度线程拖回内核。**同时是接入 nydus 等混合 sync/async 架构的前置条件**（tokio `block_on`/`blocking_recv` 的 park 底层就是 futex）。
- [ ] **NotifyNode 按 pthread 记账而非协程 + 墙钟计时**（A/B）：线程切换协程间 timestamp 不清零会误伤接班者；改用 `CLOCK_THREAD_CPUTIME_ID`。
- [ ] **SIGURG 与 TCP urgent data 信号复用冲突**（D）：考虑换 `SIGRTMIN+N`（避开 NPTL 占用的 RTMIN/RTMIN+1）。
- [ ] **惊群/抢占粒度**（E）：过期节点集中 `pthread_kill` → 批量 resume 惊群；10ms 量子对延迟敏感任务偏粗。
- [ ] **pthread_mutex_trylock 轮询开销**：每次 EBUSY 仍要经 `EventLoops::wait_event(SLICE)` 走协程挂起/定时器/唤醒（SLICE=10ms/轮）与 MonitorListener submit/remove 链路，重竞争下开销可观；内调已改走 `constants::unix::pthread_mutex_trylock` 真实 fn_ptr 绕行 dispatch，剩余开销与协程锁模块一并评估是否需要事件驱动等待。
- [ ] **PR#444 Windows WaitOnAddress 透传残留**：协程内 INFINITE 等待会冻住 event loop 线程，同线程互斥 std::Mutex 竞争即死锁——注释"µs 级可接受"偏乐观，可在 PR 中加强说明。
- [ ] **hook dispatch 上下文感知豁免**（`hook/src/syscall/{unix,windows}.rs` 判定入口 + `core/src/syscall/`）：解锁 poll/epoll_wait/pthread_mutex_lock/unlock/WaitOnAddress 等当前 unhook 项的前置基础。机制：hook 入口判定"当前是否处于 scheduler/event loop 自身的等待路径"（unix 侧是 mio poller 的 poll/epoll_wait，Windows 侧是 IOCP operator/同步原语的内部等待），是则直接走 `REAL_SYSCALLS` 原始指针放行、不进入协程 dispatch。难点：协程就跑在 event loop 线程上，"event loop 等待窗口"与"协程执行窗口"同线程交错，需用 TLS 标记精确包住 selector/operator 的等待调用；且 mio/std/parking_lot 等第三方按名调用不经过我们的代码，`REAL_SYSCALLS` registry 对其不可见，豁免只能发生在 dispatch 判定处。退出条件：上述 syscall 可 hook 且 event loop 不自死锁，unix+windows 双端测试通过。

## 二、PR #444 评审遗留

- [ ] `#[cfg(not(macos))]` 覆盖面过宽：收窄到已验证平台（linux/android）。BSD/Solaris/musl 未验证 dlsym 内部锁类型与 once_cell/std::sync::Once 实现。
- [x] `scheduler_pthread_mutex_lock` 测试绕过 interpose 直连 core，且 `fetch_add` 原子操作无法验证互斥性——**已补** `open-coroutine/examples/pthread_mutex_co.rs` + `tests/pthread_mutex_co.rs`：直接调 `libc::pthread_mutex_lock/unlock` 走完整 interpose 链路，持锁协程 `usleep` 让出后，竞争协程验证锁让出协程而非阻塞 event loop 线程。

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

## 四、锁与日志演进（B 方向，系统性需求，待排期）

> 方向定为 **B**：框架自建锁 / 日志模块，从结构上避免「透明 interpose 自身内部原语」导致递归；但**仍然 hook `pthread_mutex_lock` / `pthread_mutex_unlock` / `pthread_mutex_trylock`**，作为 std/第三方无法改写调用的兼容层。这是一项庞大且系统性的工程，分阶段落地。

- [ ] **协程锁模块（高性能 + 跨线程兜底）**：新增框架自有锁 API（对标 coost `co::mutex` / acl `acl_fiber_mutex_*`）。同线程竞争走纯原子 CAS + 协程等待队列（零系统调用、零 hook 重入、零线程阻塞），这是性能主路径。**只有 owner 与 waiter 确实跨线程时**才降级为真正的线程阻塞/唤醒（`pthread_mutex` / futex / `WaitOnAddress`）作为兜底。等待表需同时记录「协程 id + event loop 线程」与「纯线程」身份，避免把同线程协程误判为跨线程而走慢路径。
- [ ] **保留透明 `pthread_mutex_lock/unlock/trylock` interpose**：作为兼容层覆盖标准库/第三方按名调用。框架自身（日志、调度器、等待表、EventLoop 内部）必须走自有锁或 `constants::*` 真实 fn_ptr，不得再进入 interpose 递归；`syscall::ReentrantGuard`/`dispatch_depth`（BUGS.md B14）作为最后防线。
- [ ] **自有日志库（排在 B9 完成之后）**：日志接入依赖文件 IO 数据面；等 **B9 的 io_uring / IOCP 文件 IO 彻底支持后**，再考虑对接/自建日志库（自有 sink + 自有锁，必要时可重入，参考 acl `acl_mylog.c::init_log_mutex` 的 `PTHREAD_MUTEX_RECURSIVE`）。在此之前继续用 `tracing` + 防重入 guard。
- [ ] **日志分级 / debug 探针特性**：现状是打日志非常随意，很多探针日志在真实使用中并不需要。新增 `debug` feature（默认关闭），开启后分级输出：
  - **全局探针**（facade / syscall / event-loop 等系统级轨迹）；
  - **co 级探针**（单个协程的生命周期 / 状态迁移轨迹，可按协程开关）。
  分级建议：`off / global / global + co`（支持 env 过滤），生产默认 `off`，避免日志本身成为性能开销与递归来源。

## 五、已完成

- [x] `remaining_stack` 修复：SP 反查 StackInfo + `saturating_sub`（`core/src/coroutine/mod.rs` + `korosensei.rs` 线程侧同款），`cargo test -p open-coroutine-core` 全绿
