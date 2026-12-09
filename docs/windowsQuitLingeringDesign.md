# Windows 退出后残留进程排查与修复立项设计（#76，WQ0–WQ3）

> 状态（2026-12-09）：**规划中，待维护者确认**。立项分支 `plan/windowsQuitLingering`，WQ0（排查）未开始。本文结论全部来自源码阅读，**未经 Windows 实机验证**；第 3 节是待排查的假设，不是已确认的原因。WQ1–WQ3 按 WQ0 的结论择项实施，修复落地后按 `AGENTS.md`「规则唯一、清理过期」删除第 3、4 节的一次性排查内容。

## 1. 背景与目标

### 1.1 背景

Issue #76（应用内反馈，0.2.0，Windows）：退出 Coda 后后台仍有一个进程，在任务管理器里关不掉，影响更新。反馈附带的截图与运行日志只在反馈后台留存，Issue 里看不到进程名。

同一环境（0.2.0、Windows、Edge 158）还反馈了 #67、#71、#72，这三项已随 v0.2.2 修复；#76 不解决，该用户装不上新版，也就拿不到这些修复。

### 1.2 目标

- 查清残留的是哪个进程、为什么留下、为什么「关不掉」。
- 修复后：托盘「退出」在有限时间内一定结束主进程；安装器不会被 Coda 自己的进程挡住而不给出处理办法。

### 1.3 不做的事

- 不改更新换包链路（`Updater::responded`）里 `Backend::stop()` 的语义：换包前必须确认排空，这条保持不变。
- 不在维护者拍板前改「关闭窗口隐藏到托盘」的默认行为（§6 Q1）。
- 不新增测试文件；验证按 `AGENTS.md`「测试与检查边界」执行。

## 2. 现状（源码阅读）

- **关窗**：`apps/desktop/shell/src/window.rs` 主窗口 `WindowEvent::CloseRequested` 时 `prevent_close()` 并隐藏窗口，进程与托盘保留。0.2.0 起即如此。
- **退出链路**：托盘「退出」→ `app.exit(0)` → `RunEvent::ExitRequested` → `Updater::guard_new_exit`（`apps/desktop/shell/src/update.rs`）另起线程执行 `stop_before_exit` → `Backend::stop()`（`apps/desktop/shell/src/child.rs`）。退出进行中（`reserved` 已置位）时，再次点「退出」会被直接吞掉。
- **排空无总时限**：`Backend::stop()` 依次停网关、调度器、A2A、Harness、远程桌面，再执行 `NativeDispatch::shutdown()`（先 `Shutdown::drain()` 等所有进行中请求与脱离连接继续工作的任务交还守卫，再收尾历史修复与单聊会话），然后停 MCP、浏览器、后台插件、QuickJS 插件池、远端客户端与移动接力，最后释放租约。每一步都是同步等待；`drain()` 会一直等到最后一个守卫释放。Harness 远程与 ACP、远程桌面、插件池的关闭函数里没有看到超时；外部 MCP stdio 关闭自带 500 ms 宽限。
- **排空出错时不退出**：`stop_before_exit` 遇到 `Backend::stop()` 返回错误（目前只来自 `NativeDispatch::shutdown()`），会弹出「無法確認桌面服務已全部退出，未更換應用程式。請先結束受管服務。」后直接返回，不调用 `app.exit`。此时网关和原生资源已经释放，窗口仍隐藏，进程保留。这段文案原本是为更新失败场景写的。
- **同一可执行文件的隐藏工作模式**（`apps/desktop/shell/src/main.rs`）：插件编译、文档解析、对外 MCP stdio（`--coda-mcp-stdio`，由外部 MCP 客户端拉起），0.2.1 起另有远程桌面媒体 worker。它们在任务管理器里与主程序同名，只能靠命令行区分。
- **安装器**：NSIS 按当前用户安装（`RequestExecutionLevel user`，默认装在 `%LOCALAPPDATA%\Programs\CodaBot`），所以基本可以排除「进程以管理员权限运行、普通权限杀不掉」。安装前 `checkRunning.exe`（`apps/desktop/shell/installer/checkRunning.cs`）检查安装目录下的 exe 是否在运行，有则弹出「重试 / 取消」，并列出 `进程名 (PID n)`。
- **租约**：`crates/codaCore/src/lease.rs` 用文件锁（WSL 路径改用具名互斥量）加持有者 PID 存活检查。进程被强制结束后，锁由系统释放，残留的持有者记录也会因 PID 失效而视为过期，不会因此永久占住工程。
- **日志**：Windows 正式版的 stderr 直接丢掉，现有 `eprintln!` 在用户机器上看不到（见 [`diagnosticLogDesign.md`](./diagnosticLogDesign.md)）。

## 3. 假设与判别

| # | 假设 | 现场特征 | 相关代码 |
| --- | --- | --- | --- |
| H1 | 点 X 只是隐藏到托盘（设计如此） | 主程序在，托盘图标在，点托盘能恢复窗口，任务管理器能结束 | `window.rs` `CloseRequested` |
| H2 | 退出时排空出错，代码放弃退出 | 退出时弹过 §2 那段提示；之后托盘还在、窗口打不开；按代码推断再点一次「退出」应能退出 | `update.rs` `stop_before_exit` 错误分支 |
| H3 | 退出时排空卡死 | 没有弹框；托盘「退出」再点无反应；线程停在 `Backend::stop()` 的某一步 | `child.rs` `Backend::stop`；`crates/codaRuntime/src/turn/shutdown.rs` `drain` |
| H4 | 外部 MCP 客户端拉起的 `--coda-mcp-stdio` 进程 | 命令行带 `--coda-mcp-stdio`，父进程是外部客户端；结束后很快出现新 PID，表现为「关不掉」 | `crates/codaRuntime/src/mcpServer/stdio.rs` |
| H5 | 子进程漏出 Job，或卡在内核 I/O | 进程名不是主程序（如 ffmpeg、OCR）；或 `taskkill /F` 后仍在。报告人在 #71 提到工程放在 WSL 目录 | 直接 `Command::new` 起、未进 Job 的子进程；WSL 路径 I/O |

「关不掉」最符合 H4、H5：正常卡住的主进程，任务管理器通常能结束。

## 4. WQ0 排查步骤

### 4.1 零成本证据

1. 查看反馈后台中 #76 对应反馈的截图与日志，确认进程名。
2. 请报告人确认：① 点的是 X 还是托盘「退出」；② 任务管理器「详细信息」里残留进程的名称与「命令行」列截图；③「关不掉」的具体表现（无反应、拒绝访问、结束后又出现）；④ 是否有其他软件把 Coda 当作 MCP 服务器使用、工程是否在 WSL 目录。
3. 请报告人直接运行 v0.2.2 安装包，截下「正在运行」提示的文字（含进程名与 PID）。

### 4.2 现场识别

```powershell
# Coda 安装目录下仍在运行的进程：PID、父进程、命令行
# 默认安装目录为 %LOCALAPPDATA%\Programs\CodaBot（独立 App 为 CodaHarness 等）；改过安装目录时替换路径
Get-CimInstance Win32_Process |
  Where-Object { $_.ExecutablePath -like "$env:LOCALAPPDATA\Programs\Coda*" } |
  Select-Object ProcessId, ParentProcessId, Name, CommandLine | Format-List

# 父进程是谁（外部 MCP 客户端 → H4）
Get-Process -Id <ParentProcessId>

# 强制结束并观察：很快出现新 PID → H4；拒绝访问或结束不掉 → H5
taskkill /PID <pid> /T /F
```

H5 中结束不掉的情况，用 Sysinternals `handle.exe -p <pid>` 查看占用的文件，重点看 `\\wsl$\` 路径。

### 4.3 复现矩阵（Windows 实机，0.2.0 与 0.2.2 各一遍）

每项执行退出后跑一次 §4.2，再运行安装包，看是否被挡：

1. 点 X 关窗（H1 基线）。
2. 空闲时托盘「退出」。
3. Coda 回合运行中退出；有待确认授权卡时退出。
4. Harness 连着远程主机，断网后退出。
5. 连着外部 stdio MCP 服务器、开着受控浏览器时退出。
6. 工程在 `\\wsl$\` 目录下时退出。
7. 外部客户端以 `--coda-mcp-stdio` 接入 Coda 后，退出 Coda 主程序。
8. 开机自启（隐藏启动）后退出。

### 4.4 只在判定为 H2 / H3 时深挖

- 在 Windows 上用 `bun run dev` 启动，终端可见后端 stderr；H2 会出现「保留目前安裝：…」。
- 在 `Backend::stop()` 各步前后临时加带时间戳的输出（只用于本地排查，不提交），看最后停在哪一步。
- 或用 `procdump -ma <pid>` 抓转储，在 WinDbg 中执行 `~*k` 查看线程栈；需要带符号的本地构建。

## 5. 修复方向（按 WQ0 结论择项实施）

| 阶段 | 对应 | 方向 |
| --- | --- | --- |
| WQ1 | H2 / H3 | 只改普通退出链路 `stop_before_exit`：在独立线程执行 `Backend::stop()` 并限时等待（时长见 §6 Q2）；排空出错或超时都记录原因后照常 `app.exit`，不再弹更新专用文案。依据 §2「租约」，强制退出不会留下工程锁。更新换包链路不变 |
| WQ2 | H4 | 安装器检测到 `--coda-mcp-stdio` 进程时，提示先关闭对应的外部客户端；或让该工作模式在发现安装 / 更新时自行退出（二选一，见 §6 Q3） |
| WQ3 | H5 | 把遗漏的子进程纳入已有 Job Object 机制（`crates/codaCore/src/supervisor/processGroup.rs`）；内核 I/O 卡死另行评估 |
| — | H1 | 产品决策，见 §6 Q1 |

各阶段都应在 #76 及诊断日志立项（LG1 后端日志落盘）中留下可追溯的退出原因。

## 6. 待拍板

- **Q1 关窗行为**：保持隐藏到托盘 / 首次关窗提示「仍在后台运行」/ 设置项「关闭窗口时退出」。
- **Q2 退出总时限**：建议 10–15 秒；需大于各子系统已有的宽限（如 MCP stdio 500 ms）。
- **Q3 H4 的处理位置**：安装器提示，还是工作模式自行退出。

## 7. 分期与验证

- WQ0 → 按结论实施 WQ1–WQ3 中的必要项，每项单独提交、单独送审。
- 每段合入前同步最新 `dev`，执行 `cargo check --workspace --locked` 与受影响 crate 的 `cargo clippy --locked`，并由维护者在 Windows 实机按 §4.3 对应场景验证。编译通过不等于功能验证通过。

## 8. 风险与限制

- 第 3 节全部来自源码阅读；如果 WQ0 证据指向以上之外的原因，以证据为准修订本文。
- WQ1 的强制退出会中断仍未结束的后台任务；这些任务的结果本就无法在退出后送达，但需要在验证中确认没有半写文件。
- 报告人环境是 0.2.0，与当前 `dev` 的差异（如 0.2.1 加入的远程桌面 worker）需在复现时分开记录。
