---
name: oc-selftest
description: open-coroutine 仓库的自测流程（Windows 开发机专用）—— 本地 CI 矩阵复刻 + WSL Linux 侧验证
triggers:
  - user
  - model
---

# open-coroutine 自测流程（Windows 开发机专用）

> 本 skill 记录的是**本机（Windows + WSL）环境**的自测方法，绑定当前开发机的路径与工具链。其他机器/CI 环境请直接看 `.github/workflows/ci.yml` + `ci.sh`/`ci-preemptive.sh`。

## 何时用

- 改动触及 `core/`、`hook/`、`open-coroutine/` 任一 crate 后，自测前调用。
- **unix 路径（linux/macos）的运行时验证只能走 WSL** —— Windows 无法原生跑；macOS 完全无法本地验证，只能等 CI。

## Windows 侧（本机直接跑）

严格复刻 `.github/workflows/ci.yml` + `ci.sh` / `ci-preemptive.sh`，不要自创命令：

- Lint/doc：`cargo fmt --all -- --check`、`cargo clippy --all -- -D warnings`、`cargo clippy --all --all-features -- -D warnings`、`cargo doc --all`
- 测试矩阵（`RUST_TEST_THREADS=1`，debug + `--release`）：
  - `core`/`open-coroutine`：`--features ci`
  - `core`/`open-coroutine` no-default：`--no-default-features --features iocp,ci`
  - preemptive 版：上述加 `preemptive`
- 传 `-- --test-threads=1` 或导出 `RUST_TEST_THREADS=1`；**不要并行跑测试套件**（全局队列共享会互相干扰 flake）。
- facade 的 `build.rs` 会内嵌 `cargo build` hook DLL 并拷贝；两个 facade build 并行会撞 DLL 文件锁（os error 32）—— 串行跑。
- 改了 `core/src` 或 `hook/src` 后若测试表现像旧代码，DLL 可能 stale：`touch open-coroutine/build.rs` 或删 `target/debug/{,deps/}open_coroutine_hook.dll` 重编。

## WSL 侧（Linux 运行时验证）

WSL 里有一份**独立拷贝**的仓库（不是 symlink，不会自动同步）：

- **入口**：`wsl -d podman-machine-default -- bash -lc '<cmd>'`（Fedora 43 / WSL2）。输出开头的 podman `RunRoot`/`mkdir /run/user/1000` 报错是噪音，忽略；podman 容器不可用，直接用发行版 shell。
- **布局**：workspace 根 `~/oc`（含 `core/`、`hook/`、`macros/`、`open-coroutine/`）；facade 成员目录 `~/oc/open-coroutine`（**不是** `~/oc/open-coroutine/open-coroutine`）。target 在 `~/oc/target`。
- **同步改动**：Windows 侧改完 `cp` 过去，Windows 路径在 WSL 为 `/mnt/c/Users/loongs-zhang/Desktop/projects/open-coroutine/...`。**core 真实路径是 `~/oc/core/`** —— 拷进 `~/oc/open-coroutine/core/` 是错的（facade 目录里没有 core/，会静默建出假目录且 cargo 不重编）。
- **跑测试**：`cd ~/oc/open-coroutine && cargo test --features ci`（debug；`--release` 跑 release）。输出含大量 tracing INFO 日志，建议 `> /tmp/x.log 2>&1` 后 `grep -a "test result\|CARGO_EXIT"` 确认。
- **工具链**：rustup stable 已装；`sudo -n` 免密；`gdb` 已装。
- **改完必须重新 cp + 重跑**才算验证过。

## 挂死诊断（WSL）

测试二进制在 `~/oc/target/debug/build/open-coroutine/*/out/`：

```bash
ps aux | grep open_coroutine | grep -v grep        # 找 PID
sudo cat /proc/<pid>/stack                          # 内核栈（看 futex/epoll 等）
sudo gdb -p <pid> -batch -ex 'thread apply all bt'  # 用户栈 —— once_cell 死锁这类一击必杀
```

已踩过的坑：hook `Lazy` init → registry init → `DashMap::new` → `available_parallelism` → cgroup `read()` → 重入同一 OnceCell → 同线程 park 死锁（已由 `699abc5` 修复，registry 现为 const-init `RwLock<BTreeMap>`）。**今后任何"解析路径上的惰性初始化"都要检查是否会调用被 hook 的符号。**
