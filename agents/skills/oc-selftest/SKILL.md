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

## 脚本（随仓库走）

一键全量自测直接跑入口脚本，不要手工复刻矩阵：

| 入口 | 位置 | 实际执行 |
|---|---|---|
| `selftest.bat` | 本目录 | **总控**：顺序跑 windows → wsl 两个入口（`selftest.bat windows` 可选子集），写汇总日志 `log/oc-selftest-summary@*.log` |
| `oc-windows-selftest.bat` | 本目录 | Windows 宿主：lint/doc 门禁 → `.github/workflows/ci.bat` + `ci-preemptive.bat`（Windows 矩阵） |
| `oc-wsl-selftest.bat` | 本目录 | WSL 入口的 cmd 包装：`wslpath` 解析路径 → `tr -d '\r'` 管道调 `oc-wsl-selftest.sh` |
| `oc-wsl-selftest.sh` | 本目录 | 同步 `~/oc` ← `/mnt/c` 工作区 → `ci.sh` + `ci-preemptive.sh`（`PROJECT_DIR=~/oc`，TARGET 按 `uname -m` 自动选） |

调用：`agents\skills\oc-selftest\selftest.bat`（cmd.exe 双击或命令行均可）。
串行执行：windows 入口（lint → Windows debug/release 全矩阵 → preemptive 全矩阵）→ wsl 入口（同步+全矩阵）。
参数：不带参数跑 windows + wsl；也可显式指定子集/顺序，如 `selftest.bat wsl`。
日志：全部写到仓库根 `log/`（不存在自动创建，不入库见 `.gitignore`），文件名
带时间戳后缀 `@{yyyyMMdd-HHmmss}` 防覆盖（Windows 文件名不能含冒号，
全程用 `-`）——`log/oc-windows-ci@*.log`、`log/oc-windows-ci-preemptive@*.log`
（ci*.bat 写）、`log/oc-wsl-ci@*.log / oc-wsl-ci-preemptive@*.log`（WSL 经 `/mnt/c` 写同一目录）、
`log/oc-selftest-summary@*.log`（总控汇总）。
**console 同步实时输出**
（ci*.bat 用 PowerShell `Tee-Object`，WSL 脚本用 `tee`）。结束标志：脚本尾部
`SELF-TEST ALL DONE`；ci*.bat 各自尾部有 `ALL DONE`，失败会留
`FAIL <pkg> <feat> <rel>` 行。双击运行时结尾有 `pause` 不会闪退；
设 `OC_SELFTEST_NO_PAUSE=1` 可跳过（供脚本调用）。

注意：

- `oc-windows-selftest.bat` 把 `CARGO_TARGET_DIR` 指到仓库 `target/`（ci.bat 默认
  `%USERPROFILE%\oc-target` 会全量重编）；`.bat`/`.sh` 脚本改完若换行符变
  CRLF 无妨——cmd 侧经 `tr -d '\r'` 传给 bash。
- **不要并发跑两个自测**（DLL 文件锁 + 全局队列 flake，见下文）。
- WSL 侧只同步 `core/ hook/ open-coroutine/ macros/ .cargo/` + `Cargo.toml`/
  `Cargo.lock`；`~/oc/target` 保留做增量编译。`.github/` 不同步——ci*.sh 直接
  从 `/mnt/c` 原路径执行，只用 `PROJECT_DIR` 环境变量。

## Windows 侧（本机直接跑）

严格复刻 `.github/workflows/ci.yml` + `ci.sh` / `ci-preemptive.sh`，不要自创命令：

- Lint/doc：`cargo fmt --all -- --check`、`cargo clippy --all -- -D warnings`、`cargo clippy --all --all-features -- -D warnings`、`cargo doc --all`
- 测试矩阵（`RUST_TEST_THREADS=1`，debug + `--release`）：
  - `core`/`open-coroutine`：`--features ci`
  - `core`/`open-coroutine` no-default：`--no-default-features --features completion_io,ci`
  - preemptive 版：上述加 `preemptive`
- 传 `-- --test-threads=1` 或导出 `RUST_TEST_THREADS=1`；**不要并行跑测试套件**（全局队列共享会互相干扰 flake）。
- facade 的 `build.rs` 会内嵌 `cargo build` hook DLL 并拷贝；两个 facade build 并行会撞 DLL 文件锁（os error 32）—— 串行跑。
- 改了 `core/src` 或 `hook/src` 后若测试表现像旧代码，DLL 可能 stale：`touch open-coroutine/build.rs` 或删 `target/debug/{,deps/}open_coroutine_hook.dll` 重编。

## WSL 侧（Linux 运行时验证）

WSL 里有一份**独立拷贝**的仓库（不是 symlink，不会自动同步）：

- **入口**：`wsl -d podman-machine-default -- bash -lc '<cmd>'`（Fedora 43 / WSL2）。输出开头的 podman `RunRoot`/`mkdir /run/user/1000` 报错是噪音，忽略；podman 容器不可用，直接用发行版 shell。
- **布局**：workspace 根 `~/oc`（含 `core/`、`hook/`、`macros/`、`open-coroutine/`）；facade 成员目录 `~/oc/open-coroutine`（**不是** `~/oc/open-coroutine/open-coroutine`）。target 在 `~/oc/target`。
- **同步改动**：`oc-wsl-selftest.sh` 已封装好（rm -rf 指定子目录 + cp -r，不动 `~/oc` 根）。手工同步时同样只碰 `core/ hook/ open-coroutine/ macros/ .cargo/` + manifests——**绝不要 `rm -rf ~/oc` 整目录**（2026-12-19 事故：wsl 单行命令引号被吃导致变量为空，`rm -rf ~/oc/` + `cp -r /` 递归拷了整个根文件系统）。**core 真实路径是 `~/oc/core/`** —— 拷进 `~/oc/open-coroutine/core/` 是错的（facade 目录里没有 core/，会静默建出假目录且 cargo 不重编）。
- **wsl 命令行引号坑**：`wsl -- bash -lc '...'` 里带 `for`/变量/`$()` 的复合命令经 Git Bash→wsl.exe 传参会被拆坏（变量静默变空）。凡是超过一行的逻辑一律写成 `.sh` 文件放仓库里，用 `tr -d '\r' < file | bash` 执行（见 `selftest.bat` 里的调用方式）。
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
