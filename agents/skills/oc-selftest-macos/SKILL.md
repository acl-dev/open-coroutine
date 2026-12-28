---
name: oc-selftest-macos
description: open-coroutine 仓库的自测流程（macOS 开发机专用）—— Parallels Desktop 虚拟机命令行验证 Linux/Windows 运行时
triggers:
  - user
  - model
---

# open-coroutine 自测流程（macOS 开发机专用）

> 本 skill 记录 **macOS + Parallels Desktop** 环境下用 `prlctl` 命令行驱动
> Fedora（Linux/aarch64）和 Windows 11 虚拟机跑测试的流程。Windows 开发机的
> 流程见 `oc-selftest`；纯 macOS 无法验证 unix/windows 后端，只能走这里或 CI。

## 何时用

- 改动触及 `core/`、`hook/`、`open-coroutine/` 后，需要 Linux（io_uring）或
  Windows（iocp）运行时验证时。
- macOS 宿主跑 `aarch64-apple-darwin` 的 `ci.sh` + `ci-preemptive.sh`
  （Rosetta 下 `x86_64-apple-darwin` 也可跑，B11 已修复，CI 已恢复
  preemptive）；unix/windows 后端一律进 VM。

> **三环境必须串行跑**：macOS 宿主、Fedora VM、Windows VM 的自测一次只跑
> 一个，**一个完全跑完（日志出现 `ALL DONE`）再启动下一个**。三个 cargo
> 全量编译+测试并发会把 MacBook Pro 打满。脚本本身已是顺序执行矩阵，
> 但三个环境的脚本不要同时在后台跑。
>
> **同时只允许一台虚拟机运行**：测完 Fedora 立刻 `prlctl stop` 再启动
> Windows，反之亦然——两台 VM 并发同样会把机器压垮。闲置的 VM 也要关。

## 脚本（随仓库走）

自测直接复用 CI 的真实脚本，不再手工复刻矩阵：

| 入口 | 位置 | 实际执行 |
|---|---|---|
| `oc-macos-selftest.sh` | 本目录，macOS 宿主直接跑 | `sh .github/workflows/ci.sh` + `ci-preemptive.sh`（`TARGET=aarch64-apple-darwin`，**stable**；`RUSTUP_TOOLCHAIN=nightly` 可切 nightly，仅用于跟 clippy 差异） |
| `oc-fedora-selftest.sh` | 本目录，macOS 宿主直接跑 | **macOS 侧驱动**：prlctl 起停 Fedora VM，guest 内（parallels 用户）跑内嵌脚本 = 同上两个 `.sh`（`TARGET=aarch64-unknown-linux-gnu`，`CROSS=0`，stable；macOS 侧 `RUSTUP_TOOLCHAIN` 可透传）+ 额外 io_uring 行（aarch64 本地覆盖，CI 只在 x86_64-linux 跑 io_uring）。guest 脚本内嵌在驱动底部，直接 heredoc 喂给 `prlctl exec` 的 stdin → guest 里 `su - parallels` 的 `bash -s`（repo 根作为 argv[1] 传入），两侧都不落文件 |
| `oc-windows-selftest.sh` | 本目录，macOS 宿主直接跑 | **macOS 侧驱动**：prlctl 起停 Windows 11 VM，guest 内跑 `oc-windows-selftest.bat`（`.github/workflows/ci.bat` + `ci-preemptive.bat`，Windows 无 sh 时的 cmd 移植版，与 .sh 行对齐）；**guest 里的仓库路径由脚本自己探测**（不写死盘符），都探测不到时把工作区拷进 guest 跑 |
| `oc-windows-selftest.bat` | 本目录，Windows 11 VM 内（由 `oc-windows-selftest.sh` 驱动） | 同上，guest 内入口 |
| `selftest.sh` | 本目录，macOS 宿主直接跑 | **总控薄编排**：顺序跑 macos → fedora → windows 三个入口（`selftest.sh fedora windows` 可选子集），各驱动自己负责 VM 起停，全程只有一台 VM 在跑 |

`.github/workflows/ci.yml` 所有 job（含 `windows-latest`）都走 `sh ci.sh`/
`ci-preemptive.sh`（GitHub runner 自带 Git Bash 的 sh）；`ci.bat`/
`ci-preemptive.bat` 只是给**没有 sh 的 Windows 环境**（如 Parallels Windows
VM）用的 cmd 移植版，行序与开关一致。

日志约定与 Windows 开发机一致：**全部写到仓库根 `log/`**（已被
`.gitignore` 的 `/log/` 忽略，不入库，手动清理），文件名带
`@yyyyMMdd-HHmmss` 时间戳，每阶段一个文件、不含 `selftest`——
`oc-macos-ci@*.log` / `oc-macos-ci-preemptive@*.log`、
`oc-fedora-ci@*.log` / `oc-fedora-ci-preemptive@*.log`
（VM 内经 prl_fs 写回同一目录）、
`oc-windows-ci@*.log` / `oc-windows-ci-preemptive@*.log`（ci*.bat 写）、
`oc-selftest-summary@*.log`（总控汇总）。

调用方式：

```bash
# macOS 宿主
./agents/skills/oc-selftest-macos/oc-macos-selftest.sh
# 日志（每阶段一个，同时输出到控制台和文件）: repo 根 log/oc-macos-ci@*.log / oc-macos-ci-preemptive@*.log

# Fedora VM（驱动自动 prlctl start/stop；guest 内层脚本由驱动底部 heredoc
# 经 prlctl exec stdin 喂给 su - parallels 的 bash -s，不落任何文件）
./agents/skills/oc-selftest-macos/oc-fedora-selftest.sh
# RUSTUP_TOOLCHAIN=nightly 可透传进 guest（本地自测全局默认 stable，
# nightly 仅用于跟 clippy 差异）
# 日志（每阶段一个，同时输出到控制台和文件）: repo 根 log/oc-fedora-ci@*.log / oc-fedora-ci-preemptive@*.log（经 prl_fs 写回）

# Windows 11 VM（驱动自动 prlctl start/stop；guest 内跑 oc-windows-selftest.bat，
# 日志分两个文件，在 repo 根 log/ 下，文件名带时间戳：log\oc-windows-ci@*.log / log\oc-windows-ci-preemptive@*.log）
./agents/skills/oc-selftest-macos/oc-windows-selftest.sh
# 轮询进度（仓库经 Parallels 共享 \\Mac\Home 可见，Y: 是它的盘符映射）:
# prlctl exec "Windows 11" --current-user "C:\Windows\System32\cmd.exe" "/c" "dir /b /o-d \\Mac\Home\Desktop\projects\open-coroutine\log\oc-windows-ci@*.log"
# 只验证路径/cargo/工具链、不跑矩阵（矩阵在 ARM 模拟下是小时级）:
# OC_WIN_SMOKE=1 ./agents/skills/oc-selftest-macos/oc-windows-selftest.sh

# 一键全量（推荐）：自动起停 VM、串行 macos→fedora→windows，
# 每步结束关 VM；可传子集如 ./selftest.sh fedora macos
./agents/skills/oc-selftest-macos/selftest.sh
# 汇总日志: repo 根 log/oc-selftest-summary@*.log
```

**稳定性/flake 测试**：设 `ROUNDS=N` 环境变量，ci.sh/ci-preemptive.sh
（及其 Windows 移植 ci*.bat）会把每个测试行重复跑 N 轮——`cargo clean`
仍只执行一次，轮询只重跑测试二进制，不重复构建。env 会沿
selftest.sh → 各驱动 → guest（prlctl 注入 / cmd `set` 前缀）一路透传；
直接调 ci 脚本时也可用位置参数 `sh ci.sh N` / `ci.bat N`（参数优先于
env，非数字或 <1 回退为 1）。每轮在日志里有 `=== test round i/N ===`
（bat 为 `===== round i/N =====`）标记。

```bash
ROUNDS=20 ./agents/skills/oc-selftest-macos/selftest.sh fedora
ROUNDS=10 ./agents/skills/oc-selftest-macos/oc-macos-selftest.sh
```

注意：Linux guest 的 exec 是 `bash -c` 包装；**io_uring 行在 CI 只跑
x86_64-linux**，Fedora 是 aarch64——`oc-fedora-selftest.sh` 内嵌的 guest
脚本在跑完 `ci.sh`/`ci-preemptive.sh` 后额外补跑 io_uring 行，结果有价值
但与 CI 不严格对应。Windows guest 未必装 Git for Windows（无 `sh.exe`），所以
Windows 侧用 `.github/workflows/` 下的 `ci.bat`/`ci-preemptive.bat`，
是 `ci.sh`/`ci-preemptive.sh` 的 cmd 移植，行序与开关一致。

## prlctl exec 用法要点（已踩过的坑）

```bash
prlctl list -a                     # VM 清单：Fedora 36 ARM64 / Windows 11
prlctl start "Fedora 36 ARM64"     # 启动
prlctl stop "Fedora 36 ARM64"      # 关机；卡死加 --kill
prlctl list -i "<vm>"              # 详情
```

- **参数是分开的 argv，不是字符串拼接**：`prlctl exec VM "cmd.exe" "/c" "echo hi"`。
  把整串塞进一个引号参数会让 guest 把它当成可执行文件名 → rc=2 无输出。
- **选项放 VM 名之后**：`prlctl exec "Windows 11" --current-user ...`；
  放前面会报 "VM could not be found"。
- **默认以 SYSTEM 执行**（Windows）/ root（Linux）。Windows 要用
  `--current-user` 跑到已登录用户（dragon-zhang），否则访问不到
  共享盘和用户 PATH 里的 cargo。
- **stdin 会转发给 guest 命令**（Windows、Linux 都实测可用）：
  `base64 < f | tr -d '\r\n' | prlctl exec VM --current-user cmd.exe /c
  "powershell -NoProfile -Command \"[IO.File]::WriteAllBytes('C:\\...',[Convert]::FromBase64String([Console]::In.ReadToEnd()))\""`
  ——免共享拷贝工作区就靠这条通道（文本通道，别送裸二进制）。
- **Windows guest 没有 shell 内建命令**：`echo`/`dir`/`whoami` 直接 exec 会
  失败（它们是 cmd builtin 不是 exe）。要走 `"C:\Windows\System32\cmd.exe" "/c" "..."`；
  exe 要写全路径或依赖 PATH。
- **Linux guest 是 `bash -c` 包装**：复合命令传单个参数
  `"bash -c '...'"` 或直接 `'su - parallels -c "..."'`；多个裸参数会被空格
  拼接导致引号边界丢失（`bash -c 'a; b'` 只会执行 `a`）。
- exec 同步等待命令结束；长任务放后台 shell（exec timeout=0）再轮询日志文件。

## Fedora 36 ARM64（Linux/io_uring 验证）

- 内核 5.18 aarch64，io_uring 可用。
- 工具链在 **`parallels` 用户**下（exec 默认 root，root 无 cargo）：
  rustup `stable` 1.100.1（**默认**）+ `nightly` 1.102.0 + 旧 `1.81.0`。
  2026-12-08 已升级：`rustup toolchain install stable` +
  `rustup toolchain install nightly` + `rustup default stable`。
- **不要升级系统、不要 dnf 装新东西**——这台 VM 是之前调通的环境。
  gcc 12 / clang / make / pkg-config 齐全，guest 能上外网。
- 仓库经 prl_fs 挂载：`/media/psf/Home/Desktop/projects/open-coroutine`
  （= Mac 家目录），macOS 侧改动即时可见，**无需像 WSL 那样 cp 同步**。
  注意 prl_fs 对宿主机**新建文件**的目录项缓存较慢——脚本等新文件直接放
  repo 子目录里访问正常，别放 Mac 家目录根下。
- `CARGO_TARGET_DIR=/home/parallels/oc-target` 把产物留在本地磁盘
  （prl_fs 上编译很慢）；env 必须写在 `su - parallels -c` 的命令串里面
  （由 `oc-fedora-selftest.sh` 驱动注入，macOS 侧设 `RUSTUP_TOOLCHAIN`
  即透传），login shell 会重置外层环境。
- 挂死诊断：`prlctl exec "Fedora 36 ARM64" "su - parallels -c 'ps aux | grep open_coroutine'"`，
  gdb 走 `sudo`/`su -`。

## Windows 11（IOCP 验证）

- **guest 是 Windows 11 ARM64**（`PROCESSOR_ARCHITECTURE=ARM64`），但
  rustup/工具链全是 `x86_64-pc-windows-msvc`，靠 Windows Prism 模拟运行
  ——构建比原生慢，矩阵耗时按小时级预期。若以后装
  `aarch64-pc-windows-msvc` 工具链可提速，但 CI 目标是 x86_64，
  兼容性覆盖更全的还是 x86_64。
- 用户 `dragon-zhang`（DRAGON-ZHANF7AD），exec 须加 `--current-user`。
- 工具链（2026-12-08 已升级）：`stable-x86_64-pc-windows-msvc` 1.100.1、
  `nightly-x86_64-pc-windows-msvc` 1.102.0、旧 `1.80.0`。
  - **rustup 新版把 x86_64 工具链视为 non-host**（机器是 ARM64）：
    `toolchain install` 要加 `--force-non-host`；`rustup default` 直接拒绝。
    本仓库目录下已用 `rustup override set stable-x86_64-pc-windows-msvc`
    固定 stable（override 按目录生效，含子目录和 build.rs 的嵌套 cargo）。
    切回 nightly：`rustup override unset`（在 repo 目录里执行）。
- 仓库映射：**Parallels 共享**（与 macOS 的文件共享无关，**不需要开
  SMB**）：`Y:` = `\\Mac\Home` → `Y:\Desktop\projects\open-coroutine`，
  UNC 形式 `\\Mac\Home\Desktop\projects\open-coroutine` 同样可用，
  同样即时可见。旧做法是把宿主家目录通过 macOS SMB 共享成
  `\\10.211.55.2\Home` 并映射成 `Z:`——该 share 已取消，`Z:` 现在是
  断开的旧映射，不要再用。产物目录
  `CARGO_TARGET_DIR=C:\Users\dragon-zhang\oc-target` 放本地磁盘（.bat 脚本已内置）。
- **guest 侧路径不写死**：`oc-windows-selftest.sh` 依次探测
  `$OC_WIN_ROOT` → `Y:\<repo>` → `\\Mac\Home\<repo>` → `Z:\<repo>`
  （兼容旧映射）→ `\\10.211.55.2\projects\<repo>`（macOS SMB，需要开
  文件共享），取第一个含 `oc-windows-selftest.bat` 的；**都不通时把工作区
  兜底拷进 guest**：`core/ hook/ open-coroutine/ macros/ .cargo/`
  + `Cargo.toml`/`Cargo.lock`/`README.md` + `.github/workflows/ci*.bat`
  + 入口 `.bat` 打成 tar.gz，base64 后经 `prlctl exec` 的 stdin 通道送进
  guest，PowerShell 解码 + `tar -xf` 解到 `C:\Users\<user>\oc-selftest`
  再跑，跑完把两份日志取回宿主 `log/`。
  调试开关：`OC_WIN_MODE=auto|share|copy`、`OC_WIN_ROOT=<guest 路径>`、
  `OC_WIN_SMOKE=1`、`OC_WIN_WAIT_SECS=<秒>`。
- **工具链**：guest 里 `rustup override` 是**按目录**记录的（钉在
  `UNC\Mac\Home\Desktop\projects\open-coroutine`），而 guest 的默认
  toolchain 是 **nightly**；所以入口 `.bat` 显式设
  `RUSTUP_TOOLCHAIN=stable-x86_64-pc-windows-msvc`（宿主设
  `RUSTUP_TOOLCHAIN` 时由驱动透传覆盖），换了 guest 路径也用同一工具链。
- **中断正在跑的 .cmd**：直接把 .cmd 文件截断即可——cmd.exe 按行读批处理，
  读到 EOF 就退出（已验证）。再 `taskkill /F /IM cargo.exe /IM rustc.exe`
  清残留。

## 已观察到的现象（未确诊，勿当结论）

- **macOS aarch64 `coroutine_cancel` release 失败——已修复（BUGS.md B13，
  与 B11 同根因）**：`Suspender::init_current` 把协程栈上 suspender 局部
  变量的地址存进 TLS deque，但 `inner` 字段的唯一读者是信号处理器，
  LLVM 不可见 → 死 store 消除 → deque 指向未初始化栈槽。修复后 deque
  直接存 `&Yielder` 指针值。x86_64-apple-darwin（Rosetta）同根因复现
  过同一崩溃，B11 的 Rosetta 假设已排除。
- **Windows `preemptive` 测试在 master 上 debug+release 都挂**
  （`Running->Error("invalid memory reference")` + `stop timeout`，
  preemptive.rs:57 panic）——正是 BUGS.md B1 的复现，非新问题。
  core 包的 preemptive,ci 反而全过，挂的只是 open-coroutine 包的
  `tests/preemptive.rs`。
- **Fedora `sleep_not_co` 偶发失败**：`now()` 是 `SystemTime`（墙钟），
  Parallels 时间同步把时钟往回拨时 `end - start` 下溢——debug 下
  `attempt to subtract with overflow` panic，release 下回绕后侥幸通过。
  重跑即过，属测试对环境敏感，非代码回归。
- Fedora VM（iocp20261205 分支时代）`socket_co` 在 `ci` 与
  `io_uring,ci` 下都 60s 超时——**那是另一分支的代码，不能算 master 结论**。
- root 用户下残留被中断的 rustup 安装（`/root/.cargo`、`/root/.rustup`
  可能不完整）——无害，parallels 用户工具链不受影响。
