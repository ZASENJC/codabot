# Windows 退出后残留进程排查与修复立项设计（#76，WQ0–WQ3）

> 状态（2026-12-10）：**WQ1–WQ3 已合入 `dev`（PR #84，含审查修复），待 Windows 实机复验**。已完成 Windows x64 隔离实机排查（WQ0），并按维护者拍板结论（Q1–Q3）分期落地 WQ1–WQ3 修复；原一次性排查假设表与命令行排查清单已按 `AGENTS.md`「规则唯一、清理过期」清理删除，实机结论、实现要点、验证结果与未覆盖边界沉淀于下文。

## 1. 背景与目标

### 1.1 背景

Issue #76（应用内反馈，0.2.0，Windows）：用户反馈退出 Coda 后后台仍残留进程，任务管理器里关不掉，导致更新或重装受阻。同一环境还反馈了 #67、#71、#72（已随 v0.2.2 修复），#76 不解决则无法顺利升级到新版。

### 1.2 目标

- 在 Windows 实机隔离环境定位导致“退出后仍有残留”或“安装器拦截”的真实根因；
- 按维护者拍板方案落地修复：普通托盘退出在有限时间内保证结束主进程；外部客户端拉起的 `--coda-mcp-stdio` 在本机宿主退出时自动结束，并由安装器精确识别外部未关闭桥接进程；补齐桌面运行时遗漏子进程的 Windows Job Object 托管与工作目录隔离。

### 1.3 不做的事

- 不改更新换包链路（`Updater::responded`）里 `Backend::stop()` 的严格排空语义：换包前必须确认排空。
- 不放宽新版确认就绪前的退出（含更新助手要求回滚）：本进程一退出助手就换回并启动旧版，必须完整排空后才退出，不能同时运行两套服务。
- 不改变「点击窗口关闭按钮（X）隐藏到托盘」的默认行为（见 Q1）。
- 不增加脱离源码的长期一次性排查脚本。

## 2. WQ0 Windows x64 实机排查结论

在 Windows x64 隔离运行环境下对原版本基线做实机复现，结论如下：

1. **外部 MCP 客户端 `--coda-mcp-stdio --runtime` 残留（H4，实机 100% 复现，核心主因）**
   - 外部客户端拉起同名隐藏工作进程 `launcher.exe --coda-mcp-stdio --runtime <file>` 并保持 `stdin` 打开（完成 `initialize` 握手）后，将 Coda 主进程正常退出：
     - 主进程在 `225 ms` 内结束；
     - `--coda-mcp-stdio` 桥接进程继续驻留后台（`HasExited=False`）；
     - 安装器运行前检查 `checkRunning.exe` 不区分命令行，直接返回 `1`（输出 `launcher (PID ...)`），表现为“主程序已关但安装包仍提示正在运行”，且若外部客户端具备自动重启策略，强制结束后还会拉出新 PID。
2. **点击窗口 X 隐藏到托盘（H1，实机确认设计如此）**
   - 向主窗口发送 `WM_CLOSE` 后，可见窗口数从 `1` 降为 `0`，主进程与托盘图标保留；这属于既定设计，非残留故障。
3. **`--start-hidden` 与空闲正常退出（实机基线正常）**
   - 无更新事务下 `--start-hidden` 可正常无窗常驻，可见窗口 `0`、WebView 子进程 `0`；空闲状态下经 `rollback` 触发正常退出可在 `49 ms` 内结束，`running.json` 正常清理、`checkRunning` 返回 `0`。
4. **普通退出排空无超时与报错不退出（H2 / H3，源码核实）**
   - `Updater::stop_before_exit`（`apps/desktop/shell/src/update.rs`）原先同步阻塞等待 `Backend::stop()`，未设排空总时限；若遇到 `Backend::stop()` 返回错误，则会弹出更新专用错误弹窗并直接返回而不调用 `app.exit`，留下半停服主进程。
5. **遗漏子进程未入 Job 与工作目录占用（H5，源码核实）**
   - `crates/codaRuntime/src/routes/files/audio.rs`（`ffmpeg`/`ffprobe`）、`crates/codaRuntime/src/routes/mobileLink/identity.rs`（`reg.exe`/`ipconfig.exe`）与 `crates/codaRuntime/src/routes/harnessGit.rs`（`git`/`wsl.exe`）此前直接 `Command::new` 启动子进程，未纳入 Windows `KILL_ON_JOB_CLOSE` Job Object；`harnessGit` 的 `wsl.exe` 分支与 `crates/codaRuntime/src/routes/files/openFile.rs` 的 `explorer.exe` 也未将 Win32 工作目录切离安装目录。
   - **WSL 环境限制**：验证机 `wsl --list --quiet` 仅含 `docker-data` 与 `docker-desktop`，未具备常规 Linux 发行版，未实测 `\\wsl$\` 工程目录。

## 3. 维护者拍板结论（Q1–Q3）

- **Q1（关窗行为）**：保持现行「点击窗口关闭按钮隐藏到托盘」，不新增提示弹窗或退出开关设置项。
- **Q2（WQ1 普通退出排空时限）**：普通退出链路 `Updater::stop_before_exit` 设 **12 秒**排空总时限，并附加 **3 秒**保底强制退出宽限（`FORCE_EXIT_GRACE`）；排空报错、超时或工作线程断开均以 `tracing::warn!` 记入诊断日志，移除阻塞错误弹窗并在超时/断开时释放工程租约后照常退出。更新换包链路 `Updater::responded` 与新版确认就绪前的退出（含回滚）保持严格排空确认不变。
- **Q3（WQ2 `--coda-mcp-stdio` 处理位置）**：双管齐下：
  - `--coda-mcp-stdio --runtime <file>` 主动监听本机宿主进程存活，宿主退出时自动结束；
  - 安装器 `checkRunning.cs` 通过 `NtQueryInformationProcess` 区分命令行首参为 `--coda-mcp-stdio` 的桥接进程与普通运行实例：非 stdio 进程仍优先返回 **`1`**；仅余 `--coda-mcp-stdio` 时附带父进程名输出并统一返回 **`3`**，`installer.nsi` 针对返回码 `3` 给出关闭外部 MCP 客户端的提示。

## 4. WQ1–WQ3 实现摘要

### 4.1 WQ1：普通退出排空限时与保底退出

- **停止步骤可观测与日志（`apps/desktop/shell/src/child.rs`、`apps/desktop/shell/readme.md`）**：
  - `Backend` 增加无锁原子字段 `stopStep` 与 `currentStopStep()`，`stop()` 在各子系统停服节点前更新步骤号并在首尾通过 `tracing` 记录耗时；`stop()` 由 `stopping` 互斥锁串行化，普通退出与更新恢复同时排空时后来者等前一次结束，`stopStep` 只反映正在执行的那一次；
  - 不改 `Backend::stop()` 返回契约，保证 `Updater::responded` 更新换包链路严格语义不受影响。
- **12 秒排空 + 3 秒保底退出（`apps/desktop/shell/src/update.rs`）**：
  - `Updater::guard_new_exit` 改读 `exit_ready.load(Ordering::SeqCst)`，防止退出放行后被后续 `ExitRequested` 事件重复拦截。
  - 新版尚未确认就绪（`Updater::unconfirmed`，涵盖未确认、确认失败与助手发 `rollback`）时保持严格排空：`Backend::stop()` 出错即弹框并保留进程，不限时、不保底，满足「新版回滚必须等候，不能同时启动旧版」。
  - 其余普通退出由 `drain_within_limit` 在工作线程执行 `Backend::stop()` 并限时 `EXIT_DRAIN_TIMEOUT`（12 秒）：
    - 正常排空或返回错误：记入 `tracing`（不再弹更新专用错误框），照常退出，不启动看门狗；
    - 超时或通道断开：记录 `Backend::currentStopStep()`，先启动 `FORCE_EXIT_GRACE`（3 秒）看门狗线程（到期 `diagnostics::flushWithin(500 ms)` 后 `std::process::exit(code)`，保留运行标记，防止 `Leases::releaseAll()` 在失联共享或 WSL 路径上阻塞退出），随后调用 `coda_core::lease::Leases::releaseAll()` 并执行 `app.exit(code)`。
  - `RunEvent::Exit` 时若 `Backend` 仍在运行（排空未完成），只刷日志、不调用 `markCleanExit()`，下次启动照常提示上次没有正常退出。

### 4.2 WQ2：`--coda-mcp-stdio` 宿主退出自动结束与安装器识别

- **宿主伴随退出（`crates/codaRuntime/src/mcpServer/stdio.rs`、`crates/codaRuntime/readme.md`）**：
  - `--runtime <file>` 在 `resolveTarget` 构造 `OwnerWatch`：Windows 优先通过 `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, ...)` 持有 `OwnedHandle`，在独立线程以 `WaitForSingleObject(..., 250)` 监听内核进程对象，消除句柄持有期 PID 复用误判；打开句柄失败及 Unix 平台在独立线程每 500 ms 回退轮询 `ensureProcessAlive` 与运行信息文件 PID 变更（与首次读取共用 `readRuntimeBytes` 的 FIFO 非阻塞打开、普通文件、属主权限与限长检查，阻塞 I/O 不占桥接的单线程运行时）。
  - `runBridge` 入口创建 `CancelOnDrop` 守卫 `shutdownCt`，用 `tokio::select!` 包裹 `serve_client_with_ct`、`serve_server_with_ct` 与 `running.waiting()`，确保外部客户端保持 `stdin` 打开时仍能响应宿主退出立即结束；且当 `ownerExited` 置位时跳过 `upstream.close_with_timeout`，避免向已退出宿主等待 HTTP `DELETE` 超时。
- **安装器进程区分与提示（`apps/desktop/shell/installer/checkRunning.cs`、`apps/desktop/shell/installer/installer.nsi`）**：
  - `checkRunning.cs` 严格遵循 C# 5.0 / .NET Framework 4.0（`csc.exe`）语法：通过 `NtQueryInformationProcess`（`ProcessCommandLineInformation = 60`）+ `CommandLineToArgvW` 仅在 `argv[1] == "--coda-mcp-stdio"`（与 `stdio.rs` 入口判别完全对齐；查询失败则按 fail-safe 归为普通运行进程返回 `1`）时识别为 stdio 桥接进程，并通过 `ProcessBasicInformation = 0` + `GetExitCodeProcess`（`STILL_ACTIVE = 259`）+ `GetProcessTimes`（校验父创建不晚于子创建防父 PID 复用）附加 `, parent: <父进程名>`；非 stdio 进程始终优先返回 `1`，仅存 stdio 进程时逐行输出并统一返回 **`3`**。
  - `installer.nsi` 在 `!macro ensureAppStopped` 新增 `${ElseIf} $0 == 3` 分支，提示先关闭对应的外部 MCP 客户端或结束所列桥接进程后重试。

### 4.3 WQ3：遗漏子进程 Job 托管与工作目录隔离

- **`Group::spawnInJob` 短命进程容错（`crates/codaCore/src/supervisor/processGroup.rs`）**：
  - 当 `flags == 0` 且子进程在 `spawn` 与 `assignHandle` 之间已退出（`matches!(child.try_wait(), Ok(Some(_)))`）时直接返回 `Ok((child, group))`，避免 Windows 对已退出进程句柄拒绝加组导致 `Group::spawn` 误报失败（`ShellChild::spawn` 使用 `CREATE_SUSPENDED` 不受影响）。
- **音视频校验与设备指纹子进程（`crates/codaRuntime/src/routes/files/audio.rs`、`crates/codaRuntime/src/routes/mobileLink/identity.rs`）**：
  - 严格保留 `#[cfg(windows)]` 条件编译隔离，不改变 Android 及 Unix 构建依赖（`codaRuntime` 仅桌面目标启用 `coda-core/supervisor`）；
  - Windows 下工作目录切至 `coda_core::path::windowsNeutralWorkingDir()`（`%SystemRoot%\System32`，总是存在且不可被普通用户写入；不用 TEMP，避免环境变量指向失效目录时 CreateProcess 报 267），启动后经 `Group::tryAdopt` 尽力加入 `KILL_ON_JOB_CLOSE` Job：建 Job 或加组失败只记警告、命令照常执行（不因此退回随机设备标识）。无论正常退出还是超时/出错分支，均在 `join()` 管道读写线程前先 `job.terminate()`，防止继承管道的后代进程阻塞读写线程。
- **Git / WSL 与文件打开（`crates/codaRuntime/src/routes/harnessGit.rs`、`crates/codaRuntime/src/routes/files/openFile.rs`）**：
  - `harnessGit::runGitWithOptions` 为 `wsl.exe` 分支设置 `current_dir(windowsNeutralWorkingDir())`（Linux 侧目录已由 `--cd` 指定），并在 Windows 下经 `Group::tryAdopt(child.raw_handle())` 尽力把 `git`/`wsl.exe` 放进 Job（不可用时照常执行），在输出截断、I/O 失败与超时分支先 `job.terminate()` 再 `child.kill().await` / `child.wait().await`。
  - `openFile::opener` 在 Windows 下为 `explorer.exe` 设置 `current_dir(windowsNeutralWorkingDir())` 以免占用安装目录句柄，但刻意不将其加入 `KILL_ON_JOB_CLOSE` Job Object，以免退出 Coda 时误关用户资源管理器窗口。

## 5. 验证结果与未覆盖边界

### 5.1 静态检查与编译（Windows x64）

- `cargo check --workspace --exclude coda-harness-agent --locked`：通过（退出码 `0`；WQ1–WQ3 修改涉及的所有文件均 0 警告；`coda-harness-agent` 为 Linux 专用故按仓库规则排除）。
- `cargo clippy --locked -p coda-core -p coda-desktop --no-deps -- -D warnings`：通过（零警告）。
- `cargo clippy --locked -p coda-runtime --no-deps`：确认 WQ2/WQ3 修改的 `stdio.rs`、`audio.rs`、`identity.rs`、`harnessGit.rs`、`openFile.rs` 均 0 clippy 警告/错误（注：`coda-runtime` 全包 `-D warnings` 受 `dev` 基线无关文件的既有 lint 限制）。
- 合入前审查修复（PR #84，本机 Linux）：`cargo clippy -p coda-core -p coda-runtime --all-targets`、`coda-linux-build` 一次性容器内 `cargo clippy -p coda-desktop --all-targets`、一次性容器内 Windows 交叉（`x86_64-pc-windows-gnu`）`cargo clippy -p coda-core -p coda-runtime -p coda-desktop` 均通过，改动文件无新增告警（全仓 clippy 需 `-A clippy::never_loop`，为 `dev` 既有问题）；审查 1 轮，修复部分复审 1 次全部闭合。
- `csc.exe`（.NET Framework 4.0 x64）编译 `checkRunning.cs` 通过；`makensis.exe` 使用最小占位参数编译 `installer.nsi` 通过（退出码 `0`）。

### 5.2 隔离实机复测（Windows x64，调试构建）

- **WQ1 正常退出**：空闲退出 `49 ms` 内结束（退出码 `0`），`checkRunning.exe` 返回 `0`，`running.json` 已清理，日志完整记录 `桌面宿主排空完成`、`桌面退出排空完成` 与 `正常退出`。
- **WQ2 `--coda-mcp-stdio` 与安装器**：
  - 主进程与 `--coda-mcp-stdio --runtime` 共存时，`checkRunning.exe` 返回 `1`；
  - 主进程退出后在外部 `stdin` 保持打开的前提下，`--coda-mcp-stdio --runtime` 于 `203 ms` 内自动退出（退出码 `0`），随后 `checkRunning.exe` 返回 `0`；
  - 独立 `--url` 桥接进程存活期间，`checkRunning.exe` 返回 `3` 并准确输出 `launcher --coda-mcp-stdio (PID ..., parent: ...)`。
- **WQ3 安装目录句柄占用检查**：正常退出（`69 ms`，退出码 `0`）且 `checkRunning.exe` 返回 `0` 后，立即重命名隔离安装目录 `app` → `app_renamed` → `app` 一次成功，确认无残留子进程或工作目录句柄锁定。

### 5.3 已知限制与未覆盖项

- **WSL `\\wsl$\` 工程目录未实机覆盖**：验证机 WSL 仅安装 `docker-data` 与 `docker-desktop`，尚未在常规 Linux 发行版下对 `\\wsl$\` 工程路径执行 Git/租约/退出实机演练。
- **12 秒排空超时强制分支未实机触发**：WQ1 的 12 秒超时与 3 秒看门狗强退路径已由静态检查与代码审查核实，未在人工构造强阻塞子系统的场景下实机触发；该分支未复位 `Backend::running`，`RunEvent::Exit` 据此记录「桌面宿主在退出确认前结束」并保留运行标记。
- **合入前审查修复未在 Windows 实机复测**：PR #84 审查后的修复（回滚严格排空、系统目录作工作目录、Job 尽力托管、看门狗只在排空未完成时启动、轮询移出运行时线程、`stop()` 串行化）只经 Linux 与 Windows 交叉编译检查，需随下个版本在 Windows 实机复验 §5.2 各项。
- **`--url` 独立桥接模式**：按设计不绑定本机宿主进程生命周期；若外部客户端未关闭该模式进程，安装器将通过退出码 `3` 引导用户关闭对应外部客户端。
