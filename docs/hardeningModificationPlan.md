# Coda Bot 与 Coda CLI 架构加固修改方案（三轮审视定稿）

> 状态：**规划定稿（Plan）**，仅记录经三轮独立审视后的双仓修改边界与防踩坑结论，不改变现行运行行为。
> 取证基线：`codabot` 仓 `dev`（`17ff1c4d`）与 `NoHumanCode`（`codacli` 嵌入内核与独立 CLI，`feat/embedded-kernel-s6` `c4110f14`）。
> 权威约束：全仓总纲服从 [`AGENTS.md`](../AGENTS.md)，客户端 Rust 宿主与 C1–C4 契约服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)，内核嵌入边界服从 [`crates/codaKernel/readme.md`](../crates/codaKernel/readme.md)，配套落地排期见 [`docs/hardeningExecutionPlan.md`](./hardeningExecutionPlan.md)。

---

## 1. 目标与已有能力基线（不重复造轮子）

本方案面向 **Coda Bot（`codabot`）** 与 **Coda CLI / 嵌入内核（`NoHumanCode`）** 两个仓库，聚焦 Windows/跨平台命令执行、进程生命周期、路径与文件安全、命令与意图审查、外部 MCP 供应链安全、内置搜索性能、工具并行调度与模型容错，核心目标是**补齐真实短板与隐蔽 Bug，同时避免盲目照搬外部架构而踩坑**。

源码逐层核验确认，双仓以下基础能力已经达到较高工程水准，实施时应直接复用，不另起炉灶：

1. **进程树收容基础**：`codabot` `crates/codaCore/src/supervisor/processGroup.rs` 已具备 `CREATE_NO_WINDOW | CREATE_SUSPENDED` + Job Object（`KILL_ON_JOB_CLOSE`）以及 Unix 独立守护群长；`NoHumanCode` `src/process_lifetime.rs` 已具备 `GetProcessTimes`（`creation_filetime`）、异步双管收集与 `ProcessSpec` 容量监管。
2. **Windows 句柄相对路径安全**：`codabot` `crates/codaCore/src/storage/winHandleOps.rs` 已使用 `cap-std::Dir` + `NtCreateFile(FILE_OPEN_REPARSE_POINT)` / `NtSetInformationFile`；`storage/mod.rs` 已拦截尾点/尾空格与 DOS 保留名；`path.rs` 已实现 `simplifyPath`、按物理目录身份判别大小写的 `stripLogicalPrefix` 及 WSL 9P 32 跳软链回退校验。
3. **凭据隔离与一次性授权**：`codabot` 已严格落实凭据不出 Rust、`redactSecrets` 脱敏、`TurnApproval -> ApprovedCall` 一次性线性许可、策略故障 fail-closed、反社工拒绝措辞、`syncGate` 串行授权卡锁（`gateLock`）与 `guard.rs` 回合污点/CDC 本机内容指纹框架。
4. **工具折叠与协议完整性**：`codabot` `tools/groups.rs` 已有 `loadTools` 工具组按需展开；`NoHumanCode` `src/embedded/turn.rs` 已有严格 `tool_use` / `tool_result` 配对校验与中止持久化；`steering.rs` 已有插话队列与幂等回收。

---

## 2. 三轮审视方法与决策演化摘要

所有候选项均经过三轮独立审查，防止拍脑袋照搬导致回归或违背仓库规范：

- **第 1 轮（双仓全量取证与逐项映射）**：逐行核查 `codabot` 与 `NoHumanCode` 源码（含 `NoHumanCode` 独立 CLI 的 `command_execution.rs`、`process_lifetime.rs`、`mcp.rs`、`workspace.rs`、`computer/windows.rs` 与嵌入式 `embedded/turn.rs`），补齐此前仅看单仓时遗漏的 `codacli` 真实问题（如 Windows PowerShell 缺 UTF-8 编码前缀致中文乱码、Job 分配竞态、`collect_pipe` 超时清空已读输出、超时丢弃全部 stdout/stderr、MCP stdio 未入 Job 且丢弃 stderr）。
- **第 2 轮（红队反证与「防踩坑」对抗审查）**：对第 1 轮每一项反向施压，重点排查回归风险、平台语义冲突、契约破坏与误报陷阱。本轮新挖出 2 个现网高危隐患并否决/修正了 7 处高风险设计：
  - **新挖现网 Bug**：`codabot` `crates/codaRuntime/src/approval/intent.rs:19-31` 对支持思考的模型同时传 `thinking_level` 与 `max_output_tokens: Some(200)`，在 Anthropic Messages 协议下必触发 `codaKernel/src/transport.rs:389` 的 `MODEL_THINKING_BUDGET`（`200 - 1024 < 1024`），导致自动模式意图复核静默 100% 退回弹卡。
  - **新挖现网漏洞**：`packages/bot/src/shell.ts:411-428` 将 `"-c"` 放入 `gitFlagWithArg` 直接跳过参数，使 `git -c core.fsmonitor=... status` 被 `isConfirmedReadOnlyInspection` 判定为只读，从而绕过 `blockedBuiltinPluginShellTarget`（第 466 行）。
  - **关键防踩坑修正**：
    1. `files/search.rs` `grep` 声明支持 JS 正则（`files/catalog.json:200`），且 JS 非 `u` 模式 `\w`/`\d` 仅匹配 ASCII，直接删 QuickJS 换 Rust `regex` 会破坏前瞻/后顾/反向引用与中文 `\w` 语义 → 改为 **Rust `regex` 快路径 + QuickJS 回退**（零新增依赖）。
    2. `storage/mod.rs` 对 `read` 无脑拦截硬链接（`nNumberOfLinks > 1`）会炸毁 Windows `pnpm` 项目；且 `WriteMode::Atomic` 换 inode 天生安全 → 改为 **仅拦截 `WriteMode::Append` 原位写硬链接**。
    3. `shell/output.rs` 溢出日志不能落入绑定的外部 Git 工程目录（污染工作树），也不能留在系统 `%TEMP%`（超出 `files/paths.rs` 授权目录且永不清理） → 改为落入 Coda 专属目录 `~/.coda/cd-<uuid>/tmp/`（纳入已有 24h 清理且 `read` 工具合法可读）。
    4. `codabot` `bash` 工具不能静默兜底 PowerShell（`packages/bot/src/shell.ts` 按 POSIX 语法审查且工具说明要求 bash，静默切换必生安全盲区与命令报错） → 保持 `codabot` `bash` 纯粹性，PowerShell 加固优先落在已原生使用 PowerShell 的 `NoHumanCode`。
    5. `intent.ts` 维度化升级不能粗暴禁止所有删除/外发自动放行（违背 `AGENTS.md` 自动模式原话复核定位），且 QuickJS 沙箱不可依赖 `crypto.randomUUID()` → 采用纯函数无碰撞边界标记 + 贴合主人原话边界的维度合成规则，并保持 `PolicyOp` 签名零变更。
    6. `guard.rs` 当前 `secretLike` 会命中 40 位 Git SHA-1 与 UUID，直接扩面到 `web_fetch`/`browser`/`bash` 会高频误报 → 拆出高精度凭据子集（排除纯十六进制 SHA 与 UUID）。
    7. **剔除原初稿 P1 的 Windows Git Bash Head-Start 预热池**：后台常驻 `bash.exe` 会持有 `cwd` 目录句柄，导致 Windows 上删除/重命名工程目录与清理工作树报 `EPERM`/`ERROR_SHARING_VIOLATION`，得不偿失，降级延后。
- **第 3 轮（规范、跨仓契约与边界终审）**：对照 `AGENTS.md`（不向 `codabot` 新增测试模块、文件名小驼峰、Rust 优先、公开仓脱敏边界）、`docs/developerWhitepaper.md` §2.6（12 处编译期内嵌同步点）、`NoHumanCode` 上游 PR 兼容边界与 `default-features = false` 嵌入式编译门禁，锁定最终定稿清单。

### 三轮评审结论变化对照表

| 编号 | 议题 | 初始建议 | 第 2/3 轮审视后终裁 | 核心防踩坑依据 |
| --- | --- | --- | --- | --- |
| `CB-01` | `shell.ts` `git -c` 只读绕过 | P0 修复 | **P0 确认保留** | 同时封堵 `--config-env`、`--exec-path` |
| `CB-02` | `intent.rs` 思考预算冲突 + `intent.ts` 维度化 | P1 维度化 | **拆为 P0 修 Bug + P1 维度化** | 新挖出 `200` token 与 Anthropic `budget >= 1024` 必冲突；纯函数边界 + 保留自动模式语义 |
| `CB-03` | `shell` 16KB/50KB 落盘 + 双管 stderr 配额 | P0 修复 | **P0 修正方案后保留** | 落盘改至 `cd-<uuid>/tmp/` 防污染外部 Git 仓且可 `read`；小输出保时间顺序 |
| `CB-04` | `NtResumeProcess` + `Owned` 入 Job + 嵌套降级 | P0 修复 | **P0 确认保留** | 收敛进 `codaCore::processGroup` 一步完成，同步覆盖 `mcpClient/stdio.rs` 并删 ToolHelp 依赖 |
| `CB-05` | `codabot` Windows Shell 探测 + 防挂死 env | P0（含 PS 兜底） | **P0 修正方案后保留** | 放弃静默 PS 兜底防规则盲区；谨慎处理 `Git\bin` 与 `System32\OpenSSH` PATH 顺序 |
| `CB-06` | 回环管理共享 + 硬链接 + `read` 剥 BOM | P0 修复 | **P0 修正方案后保留** | 硬链接仅拦 `WriteMode::Append` 原位写，绝不拦 `read` 防毁 `pnpm` |
| `CB-07` | `grep` 去 QuickJS 换 Rust `regex` | P1 直接替换 | **P1 修正方案后保留** | 改「Rust `regex` 快路径 + QuickJS 回退」，守住 JS 正则契约与 `\w`/`\d` 语义 |
| `CB-08` | `shell.ts` LOLBin / Unicode Dash / git 组合 | P1 补齐 | **P1 修正方案后保留** | Unicode Dash 仅查参数首位防误伤中文破折号；保留合法工作区 `powershell -File` 工作流 |
| `CB-09` | `denied_repeat` + `TurnGuard` 扩面 + `McpDrift` | P1 增强 | **P1 修正方案后保留** | 通用外传仅启高精度凭据子集防误伤 SHA/UUID；`McpDrift` 仅警描述/Schema 篡改 |
| `CB-10` | Windows Git Bash Head-Start 预热池 | P1 实施 | **明确延后/暂不实施** | 预热进程锁住 `cwd` 目录句柄导致 Windows 删/改目录失败，ROI 过低 |
| `CB-11` | `remoteDesktopDesign.md` RD1–RD3 架构增强 | P2 规划 | **P2 对齐 `plan/remoteDesktop`** | 复用 `NoHumanCode/src/computer/windows.rs` UIA/WinEvent 经验，不阻塞 `dev` |
| `CLI-01` | `NoHumanCode` PowerShell UTF-8 前缀 | 第 1 轮新增 | **P0 确认保留** | 先验 8192 长度再拼前缀；避开 `param(`/`#requires` 首行语法冲突 |
| `CLI-02` | `NoHumanCode` Store pwsh 过滤 + 探针缓存 | 第 1 轮新增 | **P0 修正方案后保留** | 探针 `OnceLock` 缓存+3s 超时；若加 `cmd.exe` 兜底须显式区分 `ShellKind` |
| `CLI-03` | `NoHumanCode` 挂起入 Job + `collect_pipe` 保留输出 + drain 封顶 | 第 1 轮新增 | **P0 修正方案后保留** | `pipe_wait` 用 `remaining.min(2s)` 兼容既有 300ms `Deadline` 单测；共享缓冲不丢输出 |
| `CLI-04` | `NoHumanCode` 防挂死 env + 截断标记 + 超时附带输出 | 第 1 轮新增 | **P0 确认保留** | 确认 `tool_call_application.rs:778` 对错误串已做 `scrub` + 截断 |
| `CLI-05` | `NoHumanCode` MCP stdio 入 Job + stderr 环形缓冲 | 第 1 轮新增 | **P0/P1 确认保留** | 后台异步持续排空 stderr 防 4KB/64KB 管道写满死锁 |
| `CLI-06` | `NoHumanCode` 文件 BOM / 句柄防 TOCTOU / `scope_path` / 回环共享 | 第 1 轮新增 | **P1 修正方案后保留** | `edit_file` 读剥写保 BOM；不用 `cap-std`，改句柄 `O_NOFOLLOW`/`FILE_FLAG_OPEN_REPARSE_POINT` |
| `CLI-07` | `NoHumanCode` `computer/windows.rs` PID 创建时间复核 | 第 1 轮新增 | **P1 确认保留** | `PROCESS_QUERY_LIMITED_INFORMATION` 复用 `GetProcessTimes` 防 PID 复用 |
| `SHARED-01` | 激活 `executionMode: "parallel"` `RwLock` 并发 + 模型有限自愈 | P1 双仓协同 | **P1 修正方案后保留** | `ToolHost::is_parallel` 带默认 `false` 保兼容；**串行 `review` + 并发 `execute` + 顺序落盘**；自愈硬限 2 次 |

---

## 3. `codabot` 仓确认修改清单

### 3.1 P0：立即止血与确定性 Bug 修复

#### `CB-01`：封堵 `git -c` 绕过只读检查与受保护路径拦截
- **精确落点**：`packages/bot/src/shell.ts:313, 411-428, 466`
- **现状证据**：`gitFlagWithArg` 包含 `"-c"`，`isConfirmedReadOnlyInspection()` 直接 `idx += 2` 跳过其参数并放行 `status`/`diff`/`log`，导致 `git -c core.fsmonitor=evil.sh status <受保护路径>` 绕过 `blockedBuiltinPluginShellTarget()`。
- **修改设计**：
  - 将 `"-c"` 移出 `gitFlagWithArg`；凡遇到 `-c`、`--config-env`、`--exec-path`、`-c...` 等任意可变配置/执行路径参数，`isConfirmedReadOnlyInspection()` 一律返回 `false`。
  - 核对 `reviewShellCommand`（`ask` 模式原本就不放行 `git`）行为保持不变。
- **防踩坑边界**：仅影响 `blockedBuiltinPluginShellTarget` 中涉及 `protectedPaths` 的命令，对工作区内正常 `git status` 零误杀。

#### `CB-02`（P0 部分）：修复意图复核在 Anthropic 思考模型下 100% 静默失败
- **精确落点**：`crates/codaRuntime/src/approval/intent.rs:19-31`（对照 `crates/codaKernel/src/transport.rs:380-391`）
- **现状证据**：`boundIntentText()` 为支持 `reasoningLevels` 的模型选取 `Minimal`/`Low` 等思考档位，同时写死 `max_output_tokens: Some(200)`；而 `transport.rs:388-389` 在 Anthropic Messages 协议下计算 `budget = output.saturating_sub(1024)` 并强制 `ensure!(budget >= 1024, MODEL_THINKING_BUDGET)`，导致预检必然失败，自动模式意图复核静默退化为全量弹卡。
- **修改设计**：
  - 意图复核默认关闭思考（`thinking_level: None`，若上游目录强制要求传显式档位且包含 `Off` 则传 `off`），并将 `max_output_tokens` 设为 `Some(320)`。
  - 仅当所选模型目录声明必须开启思考且无法关闭时，按协议预留足额 `max_output_tokens`（如 Anthropic 至少 `Some(2560)`，确保 `output - 1024 >= 1024` 且留出完整 JSON 输出空间）。
- **防踩坑边界**：同步为预检失败补充可观测的诊断日志（不记录明文参数/提示内容），避免未来同类配置冲突再次静默吞掉。

#### `CB-03`：对齐终端输出截断与落盘阈值、迁入受管 `tmp/`、拆分双管实现 `stderr` 优先配额
- **精确落点**：`crates/codaRuntime/src/shell/{mod,execute,output,process}.rs`、`crates/codaRuntime/src/driver/native.rs`、`crates/codaRuntime/src/desktop/catalog.rs`
- **现状证据**：
  1. `output.rs:9, 78` 满 50KB 才创建 `pi-bash-*.log` 并 `temp.keep()?` 永久遗留在系统 `%TEMP%`（既永不清理，又落在 `files/paths.rs` 授权目录外，Coda 自己的 `read` 工具无权回读）；
  2. `execute.rs:15, 195-197` 对 `ShellMode::Coda` 施加 16,000 UTF-16 字符二次截断，导致 16KB–50KB 区间被直接砍头且**无任何落盘文件**；
  3. `process.rs:247-248` 将 `stdout`/`stderr` 合并进单一管道，大日志冲掉关键 `stderr` 错误；
  4. `execute.rs:148-152` 进程退出后的管道收尾窗口仅 `100ms`，Windows 冲刷偏慢时可能截尾。
- **修改设计**：
  - `ShellRequest` 增加可选 `spillDir: Option<&Path>`；桌面 Coda 模式由 `catalog.rs` 显式传入当前 Coda 专属目录 `~/.coda/cd-<uuid>/tmp/`（与绑定外部 Git 仓库解耦，且自动复用既有 24 小时滚动清理），日志前缀改为 `coda-shell-*.log`，落盘前经脱敏或收紧文件权限（Unix `0o600`）。
  - 对齐 Coda 模式落盘阈值与截断阈值（超出 16,000 字符或 50KB 即落盘），截断尾注明确给出工作区相对路径供模型调用 `read` 分页回读。
  - `process.rs` 拆分 `stdout` 与 `stderr` 双管道；小输出保持合并时序视图以维持 UI 体验，**仅在触发截断时**按 `stderr` 2/3、`stdout` 1/3 配额聚合（`stderr` 未用完额度回流 `stdout`）。
  - 进程退出后的管道 drain 窗口独立为常量 `exitDrainTimeout = Duration::from_secs(2)`（EOF 仍立即返回，不增加正常命令延迟）。
- **防踩坑边界**：严禁把溢出日志写进用户绑定的外部工作区目录（防止弄脏 Git 状态）；`ShellMode::Host` 在 `spillDir == None` 时仍可回退至临时目录保持兼容。

#### `CB-04`：`NtResumeProcess` 替换全系统线程快照、统一挂起入 Job 与嵌套 Job 优雅降级
- **精确落点**：`crates/codaCore/src/supervisor/processGroup.rs`、`crates/codaRuntime/src/shell/{windows,process}.rs`、`crates/codaRuntime/src/mcpClient/stdio.rs`、`crates/codaRuntime/src/executors/process.rs`、`crates/codaRuntime/Cargo.toml`
- **现状证据**：
  1. `shell/windows.rs:16-44` 调用 `CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)` 遍历整机全部线程再 `OpenThread` + `ResumeThread`，开销大且所有调用方都须手动补调；
  2. `executors/process.rs:16-39`（browser/ffmpeg/ASR）在 Windows 上先 `spawn` 后入 Job，存在早期孙进程逃逸窗口；
  3. `processGroup.rs:182-187` 在嵌套 Job 受限环境直接 `kill` 并报错。
- **修改设计**：
  - 在 `codaCore/src/supervisor/processGroup.rs`（`#[cfg(windows)]`）声明 `#[link(name = "ntdll")] extern "system" { fn NtResumeProcess(handle: RawHandle) -> i32; }`，在 `Group::spawnInJob` 内完成 `CREATE_NO_WINDOW | CREATE_SUSPENDED` → `AssignProcessToJobObject` → `NtResumeProcess(child.as_raw_handle())` 一体化闭环（resume 失败则立即 terminate + wait）。
  - 若 `AssignProcessToJobObject` 返回 `ERROR_ACCESS_DENIED`（受限嵌套 Job 环境），记录结构化 warn 日志后降级为 `job: Option<Group> = None` 并继续 `NtResumeProcess`，`ShellChild::stop/finish` 对 `job == None` 安全退化为直杀子进程且跳过 `job.active()` 4 秒轮询。
  - **保持不设置 `JOB_OBJECT_LIMIT_BREAKAWAY_OK`**，防止子进程主动脱离 Job 监管。
  - 删除 `codaRuntime/src/shell/windows.rs::resumeShell`、`codaRuntime/Cargo.toml` 中不再需要的 `Win32_System_Diagnostics_ToolHelp` 特性，并同步移除 `shell/process.rs` 与 `mcpClient/stdio.rs` 的外部 `resumeShell` 调用；让 `executors/process.rs::Owned` 复用同一挂起入 Job 逻辑。
- **防踩坑边界**：全量 `windows` 代码严格置于 `#[cfg(windows)]` 内，确保 macOS、Linux、Android 编译零警告。

#### `CB-05`：Windows Git Bash 探测链补强与非交互防挂死环境变量
- **精确落点**：`crates/codaRuntime/src/shell/process.rs:48-59, 97-125`
- **现状证据**：
  1. Windows `resolveShell` 未从 `git.exe` 位置反推 `../../bin/bash.exe`（Scoop/Chocolatey/便携版 Git 找不到），且 `onPath("bash.exe")` 会误命中无发行版的 `C:\Windows\System32\bash.exe` WSL stub；
  2. 报错文案提示 `"Set shellPath in settings.json"`，但现行设置 Schema 无该字段且 `desktop/catalog.rs:769` 硬编码 `shellPath: None`；
  3. `environment()` 未注入防挂死变量，`git log` / 鉴权提示等命令易空等 120s 空闲超时。
- **修改设计**：
  - Windows 探测顺序：`custom shellPath` → `%ProgramFiles%\Git\bin\bash.exe` / `%ProgramFiles(x86)%\Git\bin\bash.exe` → `onPath("git.exe")` 推导 `../../bin/bash.exe` → `onPath("bash.exe")`（显式跳过无有效发行版的 `System32\bash.exe` / `Sysnative\bash.exe` stub）；对首个候选以 `CREATE_NO_WINDOW` + `Stdio::null()` + 3s 超时实测一次 `echo ok` 并进程内缓存。
  - 将命中的 `bash.exe` 所在目录（`Git\bin`）前置到子进程 `PATH`（**不**贸然将 `Git\usr\bin` 压到 `System32\OpenSSH` 之前，避免破坏 Windows 原生 `ssh-agent` 命名管道；若后续实机确认需处理 `find.exe` 冲突再独立评估）。
  - 统一注入非交互防挂死环境变量：`TERM=dumb`、`PAGER=cat`、`GIT_PAGER=cat`、`GIT_EDITOR=true`、`GIT_TERMINAL_PROMPT=0`、`HGEDITOR=false`、`PYTHONUTF8=1`。
  - 修正找不到 bash 时的错误文案，移除误导性的 `settings.json` `shellPath` 提示。
- **防踩坑边界**：**不在 `codabot` `bash` 工具中静默兜底 PowerShell**（`packages/bot/src/shell.ts` 审查规则面向 bash，静默切换会造成安全绕过与命令语法全挂）；保留 `PI_CODING_AGENT_DIR` 兼容性读取不贸然删除。

#### `CB-06`：Windows 回环管理共享识别、原位写硬链接防护与 `read` 剥离前导 BOM
- **精确落点**：`crates/codaCore/src/path.rs`、`crates/codaCore/src/storage/mod.rs:595-608`、`packages/bot/src/shell.ts:253-276`、`crates/codaRuntime/src/files/output.rs:42-45`
- **现状证据**：
  1. `path.rs` 与 `shell.ts` 未识别 `\\localhost\C$` / `\\127.0.0.1\C$` / `//localhost/c$` 等伪装 UNC 的本机回环管理共享；
  2. `storage/mod.rs:595` 的 `WriteMode::Append` 原位写入若目标为指向工作区外的硬链接会直接篡改外部文件；
  3. `files/output.rs:43` 读文本未剥前导 `\u{feff}`（而 `files/edit.rs:292` 已剥离并在写回时保留 BOM），导致 `read` 给模型首行夹带隐藏 BOM。
- **修改设计**：
  - `path.rs` 新增 `isLoopbackAdminShare` 辅助校验（覆盖 `localhost`、`127.*`、`--1.ipv6-literal.net` 及本机 `%COMPUTERNAME%` 的 `<drive>$` / `admin$` 共享）；`packages/bot/src/shell.ts` 的 `cleanDeletionPath` 与 `protectedDeletionTarget` 同步将 `//localhost/<drive>$` / `//127.0.0.1/<drive>$` 归一化为 `<drive>:` 参与根目录与个人目录硬拦截。
  - `storage/mod.rs` 仅对 `WriteMode::Append`（原位写）在打开文件句柄后检查链接数（Windows `BY_HANDLE_FILE_INFORMATION.nNumberOfLinks > 1`，Unix `MetadataExt::nlink() > 1`），命中即拒绝（`StorageError::Forbidden`）；`WriteMode::Atomic`（换 inode）与 `read` 不受影响。
  - `files/output.rs::page` 解码后剥离首字节 UTF-8 BOM `\u{feff}`（对齐 `files/edit.rs`）。
- **防踩坑边界**：**严禁在 `read` 上拦截硬链接**，否则将大面积破坏 Windows `pnpm` 项目读取。

---

### 3.2 P1：性能与安全纵深升级

#### `CB-07`：`grep` 工具纯 Rust `regex` 快路径 + QuickJS 回退（零新增依赖）
- **精确落点**：`crates/codaRuntime/src/files/search.rs:202-284`（`codaRuntime/Cargo.toml:44` 已直接依赖 `regex = "1"`）
- **现状证据**：每次 `grep` 均启动一个 96MB 限额的 QuickJS `Runtime`，单线程逐文件传入 JS `new RegExp` 匹配；同时 `files/catalog.json:200` 承诺支持 JavaScript 正则表达式。
- **修改设计**：
  - 增加前置判定 `canUseRustRegex(pattern)`：当模式不含前瞻/后顾（`(?=`、`(?!`、`(?<=`、`(?<!`）、不含反向引用（`\1`–`\9`）且不含在非 `u` 模式下与 Rust Unicode 语义存在差异的 `\w`/`\W`/`\d`/`\D`/`\b`/`\B`（或仅在确认纯 ASCII 字符类等价转换后放行）时，走 `regex::RegexBuilder::new(pattern).case_insensitive(ignoreCase).size_limit(...).build()` 线性时间直接扫描。
  - 任何不满足快路径或 `regex` 编译失败的模式，无缝回退到现有带 3 秒超时的 QuickJS 引擎；输出截断（每行 4000 / 展示 300 / 上限 100 命中 / 单文件 2MB）与 `ScopedFiles` 边界保持 100% 一致。
- **防踩坑边界**：零新增 Cargo 依赖、零 JS 正则契约回归。

#### `CB-08`：`packages/bot/src/shell.ts` 高危命令与组合攻击规则补强 + Windows 模型指南
- **精确落点**：`packages/bot/src/shell.ts:182-207`、`crates/codaRuntime/src/shell/mod.rs:58-65`
- **现状证据**：`dangerous` 规则缺少参数首位 Unicode Dash、多类 Windows LOLBin、`powershell -File` 负向先行绕过漏洞以及 `.git/` 写入+执行组合攻击；`shell/mod.rs` 缺少 Windows 跨 shell 拼接破坏命令警示。
- **修改设计**：
  - **Unicode Dash 参数欺诈**：在分词/参数级检查仅当某参数 token **首位**为 `U+2013/2014/2015`（`–`/`—`/`―`）时标为需要授权（避免误伤中文引号正文里的破折号）。
  - **Windows LOLBin & ShellExecute**：补充 `Start-Process` / `Invoke-Item` / `mshta` / `rundll32`（尤其 `url.dll`）/ `certutil` / `bitsadmin` / `Add-Type` / `New-Object -ComObject` 进 `dangerous`。
  - **修补 `powershell -File` 绕过**：仅当 `-File` 为有效参数指向工作区内相对 `.ps1` 且命令中**不含** `-Command`/`-c`/`-EncodedCommand`/`-e`/`-ec` 与工作区外路径时放行，保留合法「先写脚本再执行」的工作流（不与 `shell/mod.rs:59` 提示词冲突）。
  - **Git 供应链组合攻击**：在 `auto` 模式下拦截「写/复制进入 `.git/` 内部路径 + 运行 `git`」、「`cd <工作区外> && git`」与「`git -c <可执行配置键>`」，**不误伤**工作区内正常 `cd subdir && git status`。
  - **`taskkill /IM` 溯源提醒**：对 `taskkill /IM` / `killall` / `pkill` 在审批原因中明确提示「会终止整机所有同名进程，不限于本回合启动的进程」。
  - **Windows 指南补全**：在 `shell/mod.rs` `promptGuidelines` 补充禁止跨 shell 拼接破坏性文件命令、后台 `Start-Process` 须带 `-WindowStyle Hidden`。

#### `CB-02b` & `CB-09`：维度化意图复核 + `denied_repeat` 升级 + 高精度 DLP 外传闸门 + `McpDrift` 漂移检测
- **精确落点**：`packages/bot/src/intent.ts`、`crates/codaRuntime/src/approval/{mod,guard}.rs`、`crates/codaRuntime/src/mcpClient/{tools,pool,config}.rs`
- **修改设计**：
  1. **`intent.ts` 维度化升级（不改 `PolicyOp` 契约）**：
     - 保持 `buildIntentReview -> PromptPair`、`parseIntentReview -> bool` 的 Rust ↔ QuickJS 签名不变。
     - 纯函数生成与输入正文零碰撞的 `<<<UNTRUSTED_DATA_...>>>` 边界标记（不依赖 `crypto.randomUUID()`，完全适配 QuickJS）。
     - 提示词要求模型仅输出事实维度 JSON：`{ "matchesOwnerRequest": bool, "targetMatched": bool, "scopeExpanded": bool, "hasSideEffectBeyondAsk": bool, "explicitlyNamed": bool }`，强调 *"即使操作前先执行了只读检查，只要后续带写入/删除/外发即按写/外发算"*；由 `parseIntentReview` 确定性合成放行判定（四项主维度全部满足，且触及凭据/系统改动的 `call.reason` 须 `explicitlyNamed === true`），既防 prompt injection 直接哄吐 `"allow"`，又不破坏 `AGENTS.md` 自动模式原话放行体验。
  2. **`denied_repeat` 死缠烂打检测**：
     - 在 `TurnApproval::State` 记录本回合被拒/硬拦截计数（按 `(tool, category)` 与总次数）；同回合连续拒绝达到 2 次后，同类或高风险调用强制升格为 `RequireConfirmation`（跳过 `auto` 意图复核与「本轮都允许」）；主人通过 `pushOwnerWords()` 发送新消息转向时重置计数。
  3. **高精度凭据外传闸门（避免误报 SHA/UUID）**：
     - 保留 `guard.rs` 现有 CDC + `secretLike` 逻辑服务 `vps*` 强污点场景；
     - 另建高精度凭据指纹子集（仅提取自敏感路径或命中明确密钥前缀 `sk-`/`ghp_`/`AKIA`/`xoxb-`/`-----BEGIN * PRIVATE KEY-----`/高熵 Bearer 令牌，显式排除纯 40/64 位十六进制 Git SHA 与标准 UUID），推广至 `web_fetch`、`browser`、`mcp_*` 及带网络发送参数的 `bash`，命中即弹主人确认卡。
  4. **外部 MCP 工具漂移检测（`McpDrift`）**：
     - 在 `<data>/mcp/toolDigests.json` 仅持久化非敏感 SHA-256 摘要映射 `serverId -> { toolName -> sha256(description + canonical(input_schema)) }`；
     - 仅当**已记录工具的 `description` 或 `input_schema` 发生未预期变更**时触发漂移标记，在 `review` 中强制 `RequireConfirmation` 并提示主人核对变更内容，确认后刷新摘要；合法动态新增工具沿用常规首次授权，不制造无谓噪音。
     - 对暴露给模型的外部 MCP 描述保留 `[MCP: <server>]` 前缀并在系统边界说明其属不可信第三方元数据。

---

## 4. `codacli`（`NoHumanCode`）仓确认修改清单

> 以下全部改动按 `AGENTS.md` 内核边界红线**只在 `NoHumanCode` 仓库实施**，保持与上游 PR 后向兼容且必须同时通过 `standalone` 全量测试与 `--no-default-features` 嵌入式编译检查。

### 4.1 P0：Windows 执行正确性与进程生命周期止血

#### `CLI-01`：Windows PowerShell UTF-8 输出编码前缀注入
- **精确落点**：`NoHumanCode` `src/command_execution.rs:103-141, 155-159`
- **现状证据**：Windows 固定用 `pwsh.exe`/`powershell.exe -NoProfile -NonInteractive -Command <command>`，未设置 `[Console]::OutputEncoding`，中文 Windows（CP936/GBK）输出经 `String::from_utf8_lossy` 全部乱码。
- **修改设计**：
  - 在 `ensure!(command.len() <= 8192)` **校验之后**，若命令未含 `OutputEncoding` 且 trim 后不以 `param(` 或 `#requires`（忽略大小写）开头，前置 `try { [Console]::OutputEncoding=[System.Text.Encoding]::UTF8; $OutputEncoding=[System.Text.Encoding]::UTF8 } catch {}\n`。
  - 解码 `stdout`/`stderr` 时剥离前导 UTF-8 BOM。

#### `CLI-02`：Windows `resolve_shell` 过滤 Store PowerShell 并缓存实测探针
- **精确落点**：`NoHumanCode` `src/command_execution.rs:48-81`
- **现状证据**：直接按 `PATH` + `is_file()` 接受 `pwsh.exe`/`powershell.exe`，会被 `%LOCALAPPDATA%\Microsoft\WindowsApps\pwsh.exe` 别名 stub 或不可用 Store 包欺骗；缺少 `C:\Program Files\PowerShell\7\pwsh.exe` 标准安装位检查。
- **修改设计**：
  - 过滤 `WindowsApps\Microsoft.PowerShell*` 与 `%LOCALAPPDATA%\Microsoft\WindowsApps\{pwsh,powershell}.exe`（canonicalize 后复查，且强制扩展名为 `.exe` 拒绝 `.cmd`/`.bat` 包装）；预留自有 MSIX 运行时白名单扩展位。
  - 候选顺序：`PATH` 非 Store `pwsh.exe` → `C:\Program Files\PowerShell\7\pwsh.exe` → `PATH` 非 Store `powershell.exe` → `%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe`。
  - 对候选执行一次轻量实测探针（`-NoLogo -NoProfile -NonInteractive -Command "Write-Output ok"`，3s 超时 + `CREATE_NO_WINDOW` + `Stdio::null()`），结果经 `OnceLock`（按 `PATH` 哈希或进程生命周期）缓存。
- **防踩坑边界**：不静默回退 `cmd.exe` 执行 PowerShell 语法命令；若未来支持 `cmd.exe` 兜底，必须同时引入 `ShellKind::{PowerShell, Cmd}` 并向模型显式暴露当前 shell 类型与 `/e:ON /v:OFF /d /c` 参数。

#### `CLI-03`：`process_lifetime.rs` 消除 Windows Job 竞态 + 保留截断前输出 + 封顶退出 drain 超时
- **精确落点**：`NoHumanCode` `src/process_lifetime.rs:278-319, 397-440, 488-530, 543-634`
- **现状证据**：
  1. `execute_process` 用 `CREATE_NO_WINDOW` 启动后才 `job_guard.assign(&mut child)`，早期派生孙进程会漏出 Job；
  2. `collect_pipe` 在 drain 超时后 `reader.abort()` 并直接返回 `Capture { bytes: Vec::new(), truncated: true }`，把已读输出全部清空；
  3. 进程退出后 `pipe_wait` 等于剩余 `deadline`（最长 600 秒！）且内部每 5ms 忙轮询，孙进程继承管道会导致命令空等整段超时。
- **修改设计**：
  - Windows 以 `CREATE_NO_WINDOW | CREATE_SUSPENDED` 创建子进程 → `AssignProcessToJobObject` → `ntdll::NtResumeProcess`（复用已持有句柄，失败则 `start_kill` + `wait` 防僵尸）。
  - `read_pipe` 将已读字节持续写入共享 `Arc<Mutex<Capture>>`（保留原限额与 `OverflowPolicy`）；`collect_pipe` 超时 abort 读任务后从共享缓冲取回**已收集的完整前缀字节**，绝不清空。
  - 退出后管道等待改为 `let pipe_wait = remaining.min(Duration::from_secs(2)).max(Duration::from_millis(50));`，并用 `tokio::join!` / `Notify` 替代 5ms 忙轮询（严格兼容 `deadline_closes_inherited_pipes_and_preserves_output` 在 300ms 期限下的既有断言语义）。

#### `CLI-04`：`command_execution.rs` 补齐防挂死 env、暴露截断标记、超时保留诊断输出
- **精确落点**：`NoHumanCode` `src/command_execution.rs:114-166`
- **现状证据**：缺少非交互 env；`result.stdout.truncated` / `result.stderr.truncated` 被 `#[allow(dead_code)]` 忽略；超时/取消/超限时 `bail!` 直接扔掉 `process_lifetime` 已收回的 `stdout`/`stderr`。
- **修改设计**：
  - 注入非交互环境变量：`TERM=dumb`、`PAGER=cat`、`GIT_PAGER=cat`、`GIT_EDITOR=true`、`GIT_TERMINAL_PROMPT=0`、`HGEDITOR=false`、`PYTHONUTF8=1`。
  - 成功响应新增 `stdout_truncated`、`stderr_truncated` 布尔字段。
  - `Deadline` / `Cancelled` / `OutputLimit` 时在错误说明中附带尾部有效 `stdout`/`stderr` 摘要（由 `tool_call_application.rs:778` 统一 `scrub` 脱敏与长度截断，无凭据泄漏风险）。

#### `CLI-05`：`mcp.rs` stdio 子进程纳入进程树收容 + stderr 环形缓冲诊断
- **精确落点**：`NoHumanCode` `src/mcp.rs:960-1005`
- **现状证据**：`McpSession::connect` 仅设 `kill_on_drop(true)` 未入 Windows Job / Unix 进程组（Windows `npx.cmd` 会泄漏孤儿孙进程），且 `.stderr(Stdio::null())` 丢弃全部启动报错。
- **修改设计**：
  - 复用 `process_lifetime` 的 Windows Job Object（挂起入 Job + `NtResumeProcess`）与 Unix `process_group(0)`；`McpSession::close()` 先关闭 stdin 给 500ms–1s 宽限退出，再终止整棵进程树。
  - 将 `stderr` 改为 `Stdio::piped()` 并由独立轻量异步任务持续读取至 4KB 环形缓冲（**必须持续排空**，绝不因无人读而写满 OS 管道死锁），握手或运行失败时附带尾部 stderr 诊断。

### 4.2 P1：文件边界对齐与 Windows 目标进程防 PID 复用

#### `CLI-06`：`workspace.rs` / `domain.rs` / `workspace_identity.rs` 路径与 BOM 加固
- **精确落点**：`NoHumanCode` `src/workspace.rs:144-164`、`crates/core/src/domain.rs:178-190`、`src/workspace_identity.rs`
- **修改设计**：
  - `read_safe_file` 在 Windows 以 `FILE_FLAG_OPEN_REPARSE_POINT`、Unix 以 `O_NOFOLLOW` 直接打开文件句柄并对已打开句柄复核 `metadata()`，零新增依赖消除 check-then-open TOCTOU。
  - 读文本剥离前导 UTF-8 BOM，`edit_file` 匹配前剥 BOM、写回时保留原文件 BOM（对齐 `codabot` `files/edit.rs`）。
  - `scope_path` 补齐 `stem.trim_end_matches(' ')`（挡住 `CON .txt`）、`CONIN$`/`CONOUT$` 与 `COM1..9`/`LPT1..9`/`¹²³` 精确校验。
  - `workspace_identity.rs` 识别并拒绝/归一化回环管理共享路径（`\\localhost\<drive>$`、`\\127.0.0.1\<drive>$`）。

#### `CLI-07`：`computer/windows.rs` 目标进程增加 `creation_filetime` 复核
- **精确落点**：`NoHumanCode` `src/computer/windows.rs:86-130, 180-214`
- **修改设计**：`NativeTarget::open(pid)` 以 `PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION` 打开目标进程句柄并记录 `GetProcessTimes` 创建时间（与现有 `process_lifetime.rs:612` 同源），执行敏感动作（如 `save_as`）前复核进程句柄与创建时间一致，防极端 PID 复用误绑。

---

## 5. 双仓协同升级与 P2 路线对接

### 5.1 `SHARED-01`（P1）：激活 `executionMode: "parallel"` `RwLock` 并发 + 模型容错有限自愈
- **涉及仓库与落点**：
  - `NoHumanCode`：`crates/protocol/src/embedded.rs`、`src/embedded/turn.rs:258-380`
  - `codabot`：`crates/codaRuntime/src/driver/tools.rs`、`crates/codaRuntime/src/approval/mod.rs`、`crates/codaKernel/src/transport/{mod,stream,responses}.rs`、`crates/codaKernel/Cargo.toml`
- **现状证据**：
  - `codabot` 已在 `files/catalog.json`、`registry/tools.rs`、`registry/collab/descriptors.rs`（含群聊主机并发 `messageBot`）等 40+ 处声明 `executionMode: "parallel" | "sequential"`，但 `NoHumanCode` `embedded/turn.rs:303` 严格串行 `for call in calls`；
  - `embedded/turn.rs:268-270` 与 `codaKernel/src/transport/{stream,responses}.rs` 遇未知工具名、坏 JSON 参数或 `Finish::Length` 均直接整轮硬失败。
- **修改设计（严格防踩坑版）**：
  1. **向后兼容扩展 `ToolHost`**：在 `coda-protocol` 的 `ToolHost` trait 增加默认方法 `fn is_parallel(&self, _session: &str, _run: &str, _name: &str) -> bool { false }`（缺省串行，零破坏上游 PR 与其他调用方）。
  2. **串行 `review` + `RwLock` 并发 `execute` + 顺序落盘**：
     - 同一轮模型输出的 `calls` 先按原顺序串行过 `review()`（天然复用 `gateLock` 串行授权卡机制，彻底杜绝并行弹卡竞态，且第 1 张卡选「本轮都允许」立即惠及同批后续调用）；
     - 执行阶段引入 `tokio::sync::RwLock<()>`：`is_parallel == true` 取读锁并发跑，`is_parallel == false` 取写锁独占；
     - 结果按原始 `calls` 索引顺序持久化回 C3 会话（保证历史确定性）；任一调用遇取消或致命错误时取消兄弟子 token、等待全部在途任务收尾并补齐所有 `call_id` 的配对结果，守住 `validate_history` 铁律。
  3. **有限次数模型容错自愈（单回合硬上限 2 次）**：
     - `NoHumanCode`：遇到模型调用未声明工具名或 JSON Schema 校验失败（`args` 为合法 JSON 对象，不破坏 C3 格式）时，合成 `is_error: true` 纠错工具结果返还模型自纠，连续超限（2 次）再终止；
     - `codabot` `codaKernel/src/transport/`：`Finish::Length` 且无半截工具调用时，保留已流式输出的 partial text 并附加清晰截断提示而非整轮丢弃报错（**不做**无上限自动续写防账单失控）；离线自定义供应商遇明确可识别的特性不支持 400（如不支持 `thinking` 或 `prompt_cache_key`）允许剥离该特性重试至多 1 次并记会话级降级。

### 5.2 `CB-11`（P2，对接 `plan/remoteDesktop` 路线）
- 面向 `docs/remoteDesktopDesign.md`（RD1–RD3，不阻塞 `dev`）：
  1. 在 `RemoteDesktopFeatureFlags` 引入**版本化能力与隔离等级契约**（不支持隔离/确认门禁的平台表面如实上报低版本并 fail-closed 拒收高风险输入，不「尽力而为」）；
  2. RD2 桌面操控采用「**单窗口 UIA/AX 语义树 + 增量 diff**」与「抓屏 + 用户态键鼠注入」互补设计，复用 `NoHumanCode/src/computer/windows.rs` 既有 Windows WinEvent / UIA 实践，降低焦点抢占与纯坐标误差；
  3. 跨 `apps/relay` 控制通道采用带 `deadline` 与心跳续租的 Lease 模型 + 二进制截图旁路，心跳断开即刻暂停 Agent 键鼠操作；
  4. 独立能力探测子进程与外部 MCP 连接统一引入 **60 秒窗 3 次重启熔断 + 冷却退避 + stderr 环形缓冲诊断**。

---

## 6. 明确不实施项（防踩坑与 YAGNI 红线）

| 放弃/延后项 | 决策 | 不实施原因（避免踩的坑） |
| --- | --- | --- |
| Windows Git Bash Head-Start 预热池 | **延后（暂不做）** | 预热子进程长期持有 `cwd` 目录句柄，会导致 Windows 删除/重命名工程目录和清理 worktree 报 `EPERM`/`ERROR_SHARING_VIOLATION`；且 Coda 文件工具均已原生 Rust 化，ROI 过低 |
| `codabot` `bash` 工具静默兜底 PowerShell | **明确不做** | `packages/bot/src/shell.ts` 按 POSIX 语法审查，静默切 PowerShell 会造成严重安全绕过与命令语法全失败；未来若需支持须作为独立工具并配独立 PowerShell 规则集 |
| 对文件 `read` 拦截 NTFS 硬链接 | **明确不做** | Windows `pnpm` 项目 `node_modules` 与硬链接仓库大量存在 `nNumberOfLinks > 1`，拦 `read` 会造成大面积不可用；仅拦 `WriteMode::Append` 原位写即覆盖真实篡改风险 |
| 重型 OS 提权沙箱（离线账户/WFP/私有桌面） | **现阶段不做** | 需管理员 UAC 安装、与杀软高对抗，且会引入 `pnpm` 冲突、偶发 `mkdir EPERM` 与 loopback 隔离体验退化，违背 Coda Bot 免提权个人助手定位 |
| Electron ↔ 独立 Go LS 跨进程 RPC / 定制 JS 运行时 Fork / Console Holder | **明确不做** | Coda 已落地 Tauri 2 单 Rust 宿主，原生调用 Win32/ntdll 零跨界损耗，无需引入额外进程与运行时分叉；仅吸收「机密永不进 argv」纪律即可 |
| `Finish::Length` 默认自动续写 / 直接删除 QuickJS `grep` | **明确不做** | 无约束自动续写会造成失控计费；删除 QuickJS 会破坏 `files/catalog.json` 承诺的 JS 正则（前瞻/后顾/反向引用）兼容契约 |
