# Coda Bot 与 Coda CLI 架构加固修改方案（三轮审视定稿）

> 状态：**规划定稿（Plan）**，仅记录经三轮独立审视后的双仓修改边界、防踩坑结论与「一个问题一个 PR」拆解编号，不改变现行运行行为。
> 取证基线：`codabot` 仓 `dev`（`17ff1c4d`）与 `NoHumanCode`（`codacli` 嵌入内核与独立 CLI，`feat/embedded-kernel-s6` `c4110f14`）。
> 权威约束：全仓总纲服从 [`AGENTS.md`](../AGENTS.md)，客户端 Rust 宿主与 C1–C4 契约服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)，内核嵌入边界服从 [`crates/codaKernel/readme.md`](../crates/codaKernel/readme.md)，配套逐 PR 执行编排见 [`docs/hardeningExecutionPlan.md`](./hardeningExecutionPlan.md)。

---

## 1. 目标与已有能力基线（不重复造轮子）

本方案面向 **Coda Bot（`codabot`）** 与 **Coda CLI / 嵌入内核（`NoHumanCode`）** 两个仓库，聚焦 Windows/跨平台命令执行、进程生命周期、路径与文件安全、命令与意图审查、外部 MCP 供应链安全、内置搜索性能、工具并行调度与模型容错，核心原则是：

1. **只修真问题、不踩新坑**：每项改动都必须对应源码级实证问题，并对潜在回归做反证拦截。
2. **一个问题一个 PR，禁止大 PR**：每个条目严格对应 1 个单一职责小 PR（`PR-CB-*` / `PR-CLI-*`），不把多个独立问题捆绑在一次改动中。

源码逐层核验确认，双仓以下基础能力已经达到较高工程水准，实施时直接复用、不重复建设：

1. **进程树收容基础**：`codabot` `crates/codaCore/src/supervisor/processGroup.rs` 已具备 `CREATE_NO_WINDOW | CREATE_SUSPENDED` + Job Object（`KILL_ON_JOB_CLOSE`）与 Unix 独立守护群长；`NoHumanCode` `src/process_lifetime.rs` 已具备 `GetProcessTimes`（`creation_filetime`）、异步双管收集与 `ProcessSpec` 容量监管。
2. **Windows 句柄相对路径安全**：`codabot` `crates/codaCore/src/storage/winHandleOps.rs` 已使用 `cap-std::Dir` + `NtCreateFile(FILE_OPEN_REPARSE_POINT)` / `NtSetInformationFile`；`storage/mod.rs` 已拦截尾点/尾空格与 DOS 保留名；`path.rs` 已实现 `simplifyPath`、按物理目录身份判别大小写的 `stripLogicalPrefix` 及 WSL 9P 32 跳软链回退校验。
3. **凭据隔离与一次性授权**：`codabot` 已严格落实凭据不出 Rust、`redactSecrets` 脱敏、`TurnApproval -> ApprovedCall` 一次性线性许可、策略故障 fail-closed、反社工拒绝措辞、`syncGate` 串行授权卡锁（`gateLock`）与 `guard.rs` 回合污点/CDC 本机内容指纹框架。
4. **工具折叠与协议完整性**：`codabot` `tools/groups.rs` 已有 `loadTools` 工具组按需展开；`NoHumanCode` `src/embedded/turn.rs` 已有严格 `tool_use` / `tool_result` 配对校验与中止持久化；`steering.rs` 已有插话队列与幂等回收。

---

## 2. 三轮审视方法与决策演化摘要

所有候选项均经过三轮独立审查，防止盲目照搬导致回归或违背仓库规范：

- **第 1 轮（双仓全量取证与逐项映射）**：逐行核查 `codabot` 与 `NoHumanCode` 源码（含 `NoHumanCode` 独立 CLI 的 `command_execution.rs`、`process_lifetime.rs`、`mcp.rs`、`workspace.rs`、`computer/windows.rs` 与嵌入式 `embedded/turn.rs`），补齐此前仅看单仓时遗漏的 `codacli` 真实问题（Windows PowerShell 缺 UTF-8 编码前缀致中文乱码、Job 分配竞态、`collect_pipe` 超时清空已读输出、超时丢弃全部 stdout/stderr、MCP stdio 未入 Job 且丢弃 stderr）。
- **第 2 轮（红队反证与「防踩坑」对抗审查）**：对第 1 轮每一项反向施压，重点排查回归风险、平台语义冲突、契约破坏与误报陷阱。本轮新挖出 2 个现网高危隐患并否决/修正了 7 处高风险设计：
  - **新挖现网 Bug**：`codabot` `crates/codaRuntime/src/approval/intent.rs:19-31` 对支持思考的模型同时传 `thinking_level` 与 `max_output_tokens: Some(200)`，在 Anthropic Messages 协议下必触发 `codaKernel/src/transport.rs:389` 的 `MODEL_THINKING_BUDGET`（`200 - 1024 < 1024`），导致自动模式意图复核静默 100% 退回弹卡。
  - **新挖现网漏洞**：`packages/bot/src/shell.ts:411-428` 将 `"-c"` 放入 `gitFlagWithArg` 直接跳过参数，使 `git -c core.fsmonitor=... status` 被 `isConfirmedReadOnlyInspection` 判定为只读，从而绕过 `blockedBuiltinPluginShellTarget`（第 466 行）。
  - **7 处关键防踩坑修正**：
    1. `files/search.rs` `grep` 声明支持 JS 正则（`files/catalog.json:200`），且 JS 非 `u` 模式 `\w`/`\d` 仅匹配 ASCII，直接删 QuickJS 换 Rust `regex` 会破坏前瞻/后顾/反向引用与中文 `\w` 语义 → 改为 **Rust `regex` 快路径 + QuickJS 回退**（零新增依赖）。
    2. `storage/mod.rs` 对 `read` 无脑拦截硬链接（`nNumberOfLinks > 1`）会炸毁 Windows `pnpm` 项目；且 `WriteMode::Atomic` 换 inode 天生安全 → 改为 **仅拦截 `WriteMode::Append` 原位写硬链接**。
    3. `shell/output.rs` 溢出日志不能落入绑定的外部 Git 工程目录（污染工作树），也不能留在系统 `%TEMP%`（超出 `files/paths.rs` 授权目录且永不清理） → 改为落入 Coda 专属目录 `~/.coda/cd-<uuid>/tmp/`（纳入已有 24h 清理且 `read` 工具合法可读）。
    4. `codabot` `bash` 工具不能静默兜底 PowerShell（`packages/bot/src/shell.ts` 按 POSIX 语法审查且工具说明要求 bash，静默切换必生安全盲区与命令报错） → 保持 `codabot` `bash` 纯粹性，PowerShell 加固优先落在已原生使用 PowerShell 的 `NoHumanCode`。
    5. `intent.ts` 维度化升级不能粗暴禁止所有删除/外发自动放行（违背 `AGENTS.md` 自动模式原话复核定位），且 QuickJS 沙箱不可依赖 `crypto.randomUUID()` → 采用纯函数无碰撞边界标记 + 贴合主人原话边界的维度合成规则，并保持 `PolicyOp` 签名零变更。
    6. `guard.rs` 当前 `secretLike` 会命中 40 位 Git SHA-1 与 UUID，直接扩面到 `web_fetch`/`browser`/`bash` 会高频误报 → 拆出高精度凭据子集（排除纯十六进制 SHA 与 UUID）。
    7. **剔除 Windows Git Bash Head-Start 预热池**：后台常驻 `bash.exe` 会持有 `cwd` 目录句柄，导致 Windows 上删除/重命名工程目录与清理 worktree 报 `EPERM`/`ERROR_SHARING_VIOLATION`，得不偿失，明确延后不实施。
- **第 3 轮（规范、跨仓契约与「一问题一 PR」边界终审）**：对照 `AGENTS.md`（不向 `codabot` 新增测试模块、文件名小驼峰、Rust 优先、公开仓脱敏边界）、`docs/developerWhitepaper.md` §2.6（12 处编译期内嵌同步点）、`NoHumanCode` 上游 PR 兼容边界与 `--no-default-features` 嵌入式编译门禁，并将所有复合项细拆为 **1 问题 = 1 小 PR**（`codabot` 21 个独立小 PR、`NoHumanCode` 12 个独立小 PR，杜绝任何大 PR）。

### 三轮审视总览（一问题一 PR 映射表）

| PR 编号 | 归属仓库 | 优先级 | 议题（单一问题） | 终裁结论 | 防踩坑要点 |
| --- | --- | --- | --- | --- | --- |
| `PR-CB-01` | `codabot` | P0 | 修 `shell.ts` `git -c` 只读绕过漏洞 | 确认保留 | 一并封堵 `--config-env`/`--exec-path` |
| `PR-CB-02` | `codabot` | P0 | 修 `intent.rs` 思考模型 `200` token 预算必失败 Bug | 第 2 轮新增确认 | 默认关思考配 `320`，强制思考模型抬至 `>=2560` |
| `PR-CB-03` | `codabot` | P0 | `NtResumeProcess` 替全局线程快照 + 统一入 Job + 嵌套降级 | 确认保留 | 收敛进 `codaCore` 一步恢复，不设 `BREAKAWAY_OK` |
| `PR-CB-04` | `codabot` | P0 | Windows Git Bash 探测链补强 + 移除失效 `shellPath` 提示 | 修正后保留 | 不静默兜底 PS；仅前置 `Git\bin` 不压 `System32\OpenSSH` |
| `PR-CB-05` | `codabot` | P0 | `shell/process.rs` 注入非交互防挂死环境变量 | 确认保留 | 独立小 PR，不与探测链混改 |
| `PR-CB-06` | `codabot` | P0 | 终端 16KB 落盘迁入 `cd-<uuid>/tmp/` + 2s drain 窗 | 修正后保留 | 不落外部 Git 目录、不落无权读的系统 `%TEMP%` |
| `PR-CB-07` | `codabot` | P0 | 终端拆 `stdout`/`stderr` 双管与截断时 `stderr` 2/3 配额 | 修正后保留 | 小输出保持时间交错顺序，仅截断时按 2/3 聚合 |
| `PR-CB-08` | `codabot` | P0 | Windows 回环管理共享（`\\localhost\C$`）识别与防护 | 确认保留 | 同步覆盖 `path.rs` 与 `shell.ts` 删除保护 |
| `PR-CB-09` | `codabot` | P0 | `WriteMode::Append` 原位写硬链接拦截 | 修正后保留 | 仅拦原位追加写，绝不拦 `read`（防毁 `pnpm`） |
| `PR-CB-10` | `codabot` | P0 | `files/output.rs` `read` 工具剥离前导 UTF-8 BOM | 确认保留 | 与 `files/edit.rs` 既有行为对齐 |
| `PR-CB-11` | `codabot` | P1 | `grep` 纯 Rust `regex` 快路径 + QuickJS 回退 | 修正后保留 | 零新依赖；遇前瞻/后顾/反引/中文 `\w` 差异回退 QuickJS |
| `PR-CB-12a` | `codabot` | P1 | `shell.ts` Windows LOLBin + 修 `powershell -File` 绕过 + 跨 shell 指南 | 修正后保留 | 保留合法工作区 `.ps1` 工作流，仅堵参数注入绕过 |
| `PR-CB-12b` | `codabot` | P1 | `shell.ts` 参数首位 Unicode Dash + `.git/` 组合攻击 + `taskkill /IM` 提示 | 修正后保留 | 仅检参数首位防误伤中文破折号；不误杀工作区内 `cd && git` |
| `PR-CB-13` | `codabot` | P1 | `intent.ts` 维度化复核 + 纯函数无碰撞 `UNTRUSTED` 边界 | 修正后保留 | 不改 `PolicyOp` 签名、不用 `crypto.randomUUID`、保留自动模式语义 |
| `PR-CB-14` | `codabot` | P1 | `approval/mod.rs` 同回合 `denied_repeat` 升级确认卡 | 确认保留 | 阈值 `>=2`，主人新插话复位防误伤正常收窄 |
| `PR-CB-15` | `codabot` | P1 | `guard.rs` 高精度凭据外传闸门扩面至外部出站工具 | 修正后保留 | 仅启高精度凭据子集，显式排除 Git SHA 与 UUID |
| `PR-CB-16` | `codabot` | P1 | `mcpClient` 工具描述与 Schema 漂移检测（`McpDrift`） | 修正后保留 | 仅警既有工具篡改，不误杀动态增减工具的合法 MCP |
| `PR-CB-17` | `codabot` | P1 | 升级 `NoHumanCode` `rev` 接入 `executionMode: "parallel"` 并发 | 修正后保留 | 串行 `review` + `gateLock` 防并行弹卡竞态 |
| `PR-CB-18` | `codabot` | P1 | `codaKernel/transport` `Finish::Length` 保留已输出文本与截断提示 | 修正后保留 | 只保留并明确标注，不做无上限自动续写 |
| `PR-CB-19` | `codabot` | P1 | `codaKernel/transport` 离线自定义供应商 400 特性单次剥离重试 | 确认保留 | 仅针对可识别特性不支持 400，硬限重试 1 次 |
| `PR-CB-20` | `codabot` | P2 | `remoteDesktopDesign.md` RD1–RD3 能力门控/UIA/Lease/熔断补强 | 对齐 `plan/remoteDesktop` | 不阻塞 `dev`，复用 `NoHumanCode/src/computer/windows.rs` 经验 |
| `PR-CLI-01` | `NoHumanCode` | P0 | Windows PowerShell UTF-8 输出编码前缀 + 解码剥 BOM | 确认保留 | 先验 8192 长度再拼前缀；避开 `param(`/`#requires` 首行 |
| `PR-CLI-02` | `NoHumanCode` | P0 | Windows `resolve_shell` 过滤 Store pwsh + 实测探针缓存 | 修正后保留 | 探针 `OnceLock` 缓存+3s 超时；不静默把 PS 命令喂给 `cmd.exe` |
| `PR-CLI-03` | `NoHumanCode` | P0 | `command_execution.rs` 注入非交互防挂死环境变量 | 确认保留 | 独立小 PR，不与 shell 解析混改 |
| `PR-CLI-04` | `NoHumanCode` | P0 | 暴露截断标记并在超时/取消错误中保留脱敏尾部输出 | 确认保留 | 依赖 `tool_call_application.rs:778` 既有 `scrub` 与截断 |
| `PR-CLI-05` | `NoHumanCode` | P0 | `process_lifetime.rs` Windows `CREATE_SUSPENDED` + `NtResumeProcess` 入 Job | 确认保留 | resume 失败必 `start_kill` + `wait` 防僵尸 |
| `PR-CLI-06` | `NoHumanCode` | P0 | `collect_pipe` 共享缓冲防丢输出 + `pipe_wait` 封顶 2s 去忙轮询 | 修正后保留 | `remaining.min(2s)` 严格兼容既有 300ms `Deadline` 单测 |
| `PR-CLI-07` | `NoHumanCode` | P0 | `mcp.rs` stdio 入 Job/进程组 + 后台异步 stderr 4KB 环形缓冲 | 确认保留 | 后台持续排空 stderr 防管道写满死锁 |
| `PR-CLI-08` | `NoHumanCode` | P1 | `workspace.rs` 句柄防 TOCTOU + 读剥 BOM / `edit_file` 写保 BOM | 修正后保留 | 不引 `cap-std`，直接 `O_NOFOLLOW`/`FILE_FLAG_OPEN_REPARSE_POINT` |
| `PR-CLI-09` | `NoHumanCode` | P1 | `scope_path` DOS 设备名变体补全 + `workspace_identity` 回环共享防护 | 确认保留 | 补 `CON .txt`/`CONIN$`/`COM¹²³` 与 `\\localhost\C$` |
| `PR-CLI-10` | `NoHumanCode` | P1 | `computer/windows.rs` 记录并复核 `creation_filetime` 防 PID 复用 | 确认保留 | 用 `PROCESS_QUERY_LIMITED_INFORMATION` 复用 `GetProcessTimes` |
| `PR-CLI-11` | `NoHumanCode` | P1 | `ToolHost::is_parallel` 默认方法 + `RwLock` 并发 execute + 顺序落盘 | 修正后保留 | 默认 `false` 向后兼容上游 PR；串行 `review`；取消必等子任务收尾 |
| `PR-CLI-12` | `NoHumanCode` | P1 | `embedded/turn.rs` 未知工具名 / Schema 错回传 `is_error` 有限自愈 | 修正后保留 | 单回合硬限 2 次，仅限 `args` 为合法 JSON 对象不破坏 C3 |

---

## 3. `codabot` 仓逐问题修改说明

### 3.1 P0（止血与确定性 Bug 修复）

- **`PR-CB-01`（`packages/bot/src/shell.ts:313, 411-428, 466`）**：将 `"-c"` 移出 `gitFlagWithArg`，`isConfirmedReadOnlyInspection()` 遇到 `-c`、`--config-env`、`--exec-path` 一律返回 `false`，封堵 `git -c core.fsmonitor=... status <受保护路径>` 绕过 `blockedBuiltinPluginShellTarget()`；不影响正常 `git status`。
- **`PR-CB-02`（`crates/codaRuntime/src/approval/intent.rs:19-31`）**：修复意图复核对 Anthropic 思考模型同时传 `thinking_level` 与 `max_output_tokens: Some(200)` 导致 `transport.rs:389` 必报 `MODEL_THINKING_BUDGET` 的静默失败。默认 `thinking_level: None` + `max_output_tokens: Some(320)`；仅当模型强制思考时按协议抬高预算至 `>= 2560`，并记录脱敏诊断日志。
- **`PR-CB-03`（`crates/codaCore/src/supervisor/processGroup.rs`、`crates/codaRuntime/src/{shell/{windows,process},mcpClient/stdio,executors/process}.rs`、`crates/codaRuntime/Cargo.toml`）**：在 `codaCore` `#[cfg(windows)]` 内置 `ntdll::NtResumeProcess`，`Group::spawnInJob` 内一步完成挂起创建→入 Job→恢复进程（失败立即 kill+wait）；嵌套 Job `ERROR_ACCESS_DENIED` 降级为 `job: Option<Group> = None` 并打 warn 日志（不设 `BREAKAWAY_OK`）；删除 `shell/windows.rs::resumeShell` 与 `Win32_System_Diagnostics_ToolHelp` 特性，同步收口 `shell/process.rs`、`mcpClient/stdio.rs` 与 `executors/process.rs::Owned`。
- **`PR-CB-04`（`crates/codaRuntime/src/shell/process.rs:48-59`）**：Windows Git Bash 探测补全 `onPath("git.exe")` 反推 `../../bin/bash.exe`、过滤无有效发行版的 `System32\bash.exe`/`Sysnative\bash.exe` stub、对首个候选做 3s 超时 `CREATE_NO_WINDOW` 轻量探针并进程内缓存；仅将 `dirname(bash.exe)`（`Git\bin`）前置 `PATH`（不压过 `System32\OpenSSH`）；移除报错文案中失效的 `"Set shellPath in settings.json"` 提示。**不做**静默 PowerShell 兜底。
- **`PR-CB-05`（`crates/codaRuntime/src/shell/process.rs:97-125`）**：在 `environment()` 中注入非交互防挂死变量：`TERM=dumb`、`PAGER=cat`、`GIT_PAGER=cat`、`GIT_EDITOR=true`、`GIT_TERMINAL_PROMPT=0`、`HGEDITOR=false`、`PYTHONUTF8=1`，防止分页器或交互提示导致命令空等 120 秒。
- **`PR-CB-06`（`crates/codaRuntime/src/shell/{mod,execute,output,process}.rs`、`driver/native.rs`、`desktop/catalog.rs`）**：`ShellRequest` 新增 `spillDir: Option<&Path>`，Coda 模式由 `catalog.rs` 显式传入专属目录 `~/.coda/cd-<uuid>/tmp/`（复用 24h 清理、不污染外部 Git 工作树、允许 `read` 工具合法分页回读）；日志改名为 `coda-shell-*.log` 并收紧权限/脱敏；对齐 16,000 字符截断与落盘阈值，消除 16KB–50KB 截断丢失全文 Bug；进程退出后 drain 窗口从 `100ms` 独立提升为 `2s`（EOF 仍立即返回）。
- **`PR-CB-07`（`crates/codaRuntime/src/shell/{process,output,execute}.rs`）**：拆分 `stdout` 与 `stderr` 双管道；小输出保持时序合并视图，仅在超限截断时按 `stderr` 2/3、`stdout` 1/3 配额聚合（`stderr` 结余回流 `stdout`），保障关键报错信息不被刷屏日志冲掉。
- **`PR-CB-08`（`crates/codaCore/src/path.rs`、`packages/bot/src/shell.ts:253-276`）**：识别 `\\localhost\<drive>$`、`\\127.0.0.1\<drive>$`、`\\--1.ipv6-literal.net\<drive>$` 及本机 `%COMPUTERNAME%` 管理共享；`shell.ts` `cleanDeletionPath` 将回环管理共享归一化为 `<drive>:` 纳入根目录与个人目录硬拦截。
- **`PR-CB-09`（`crates/codaCore/src/storage/mod.rs:595-608`）**：仅对 `WriteMode::Append` 原位写入在打开句柄后校验链接数（Windows `nNumberOfLinks > 1` / Unix `nlink() > 1`），命中即返 `StorageError::Forbidden`；保留 `WriteMode::Atomic` 与 `read` 对硬链接的正常兼容，绝不误伤 Windows `pnpm` 项目。
- **`PR-CB-10`（`crates/codaRuntime/src/files/output.rs:42-45`）**：`page()` 读取 UTF-8 文本时剥离前导 `\u{feff}` BOM，与 `files/edit.rs:292` 对齐。

### 3.2 P1（性能与安全纵深）

- **`PR-CB-11`（`crates/codaRuntime/src/files/search.rs:202-284`）**：复用 `codaRuntime/Cargo.toml:44` 已有 `regex = "1"` 增加线性时间快路径；仅当模式不含前瞻/后顾 `(?`、不含反向引用 `\1`–`\9` 且不触发 JS 非 `u` 模式 `\w`/`\d`/`\b` Unicode 语义差异时走 Rust `regex`，其余无缝回退现有带 3 秒超时的 QuickJS 引擎。
- **`PR-CB-12a`（`packages/bot/src/shell.ts:182-207`、`crates/codaRuntime/src/shell/mod.rs:58-65`）**：`dangerous` 补充 Windows LOLBin（`Start-Process`/`Invoke-Item`/`mshta`/`rundll32`/`certutil`/`bitsadmin`/`Add-Type`/`New-Object -ComObject`）；修补第 197 行 `powershell -File` 负向先行绕过（仅当 `-File` 指向工作区内相对 `.ps1` 且不含 `-Command`/`-EncodedCommand`/工作区外路径时放行）；在 `shell/mod.rs` `promptGuidelines` 补充禁止跨 shell 拼接破坏命令与后台 `Start-Process -WindowStyle Hidden` 指引。
- **`PR-CB-12b`（`packages/bot/src/shell.ts`）**：参数 token **首位**含 `U+2013/2014/2015`（Unicode Dash）触发授权（不误伤正文破折号）；`auto` 模式拦截「写/复制入 `.git/` + `git`」、「`cd <工作区外> && git`」与「`git -c <可执行键>`」（不误杀工作区内 `cd sub && git status`）；对 `taskkill /IM` / `killall` / `pkill` 注明机器级影响范围。
- **`PR-CB-13`（`packages/bot/src/intent.ts`）**：不改 `PolicyOp` 签名；纯函数生成无碰撞 `<<<UNTRUSTED_DATA_...>>>` 边界标记（不用 `crypto.randomUUID()`）；复核模型输出事实维度 JSON（`matchesOwnerRequest`/`targetMatched`/`scopeExpanded`/`hasSideEffectBeyondAsk`/`explicitlyNamed`），确定性代码合成放行结论，防注入同时保留自动模式主人原话放行体验。
- **`PR-CB-14`（`crates/codaRuntime/src/approval/mod.rs`）**：在 `TurnApproval::State` 记录本回合拒绝/硬拦截次数，同类或敏感操作连续被拒 `>= 2` 次升级为 `RequireConfirmation`（跳过 `auto` 复核与「本轮都允许」），主人新插话 `pushOwnerWords()` 时复位。
- **`PR-CB-15`（`crates/codaRuntime/src/approval/{guard,mod}.rs`）**：保留现有 CDC + `secretLike` 给 `vps*` 强污点场景；新增高精度凭据子集（仅敏感路径或命中 `sk-`/`ghp_`/`AKIA`/`xoxb-`/PEM 私钥/高熵 Bearer，排除纯十六进制 Git SHA 与标准 UUID），推广到 `web_fetch`/`browser`/`mcp_*`/网络外发 `bash`。
- **`PR-CB-16`（`crates/codaRuntime/src/mcpClient/{tools,pool,config}.rs`、`approval/mod.rs`）**：在 `<data>/mcp/toolDigests.json` 持久化非敏感 SHA-256 摘要 `serverId -> { toolName -> sha256(description + canonical(input_schema)) }`；仅当既有工具描述或 Schema 发生未预期变更时触发 `McpDrift` 强制复审，合法动态新增工具走常规首次授权。
- **`PR-CB-17`（`crates/codaKernel/Cargo.toml`、`Cargo.lock`、`crates/codaRuntime/src/driver/tools.rs`、`approval/mod.rs`）**：在 `PR-CLI-11` 合入并固定完整 SHA 后升级双依赖 `rev`，`driver/tools.rs` 实现 `ToolHost::is_parallel` 映射工具注册的 `executionMode == "parallel"`；`approval/mod.rs` 将 `askPermission`/`chooseModel` 纳入串行卡锁（复用 `gateLock` 范式）防并发弹窗竞态。
- **`PR-CB-18`（`crates/codaKernel/src/transport/{stream,responses}.rs`）**：当上游流返回 `Finish::Length` 且无半截工具调用时，保留已流式产出的有效文本并附加明确截断标记，避免直接 `bail!` 丢光全部已生成内容；不做无上限自动续写。
- **`PR-CB-19`（`crates/codaKernel/src/transport.rs`）**：仅针对离线自定义供应商返回明确可识别的特性不支持 400（如不支持 `thinking`、`prompt_cache_key` 或 `strict`），剥离对应字段重试至多 1 次并记录会话级降级状态。

### 3.3 P2（`plan/remoteDesktop` 路线）

- **`PR-CB-20`（`docs/remoteDesktopDesign.md`）**：随 `plan/remoteDesktop` 演进在 RD1–RD3 补入：(1) `RemoteDesktopFeatureFlags` 显式能力与隔离等级版本号（低等级表面 fail-closed 拒收高风险输入）；(2) RD2 补充单窗口 UIA/AX 增量 diff 与抓屏键鼠互补设计（复用 `NoHumanCode/src/computer/windows.rs` 经验）；(3) 跨 `apps/relay` 控制通道 Lease 心跳与二进制截图旁路；(4) 独立探测子进程与外部 MCP 统一 60s 窗 3 次重启熔断。

---

## 4. `codacli`（`NoHumanCode`）仓逐问题修改说明

> 以下改动按 `AGENTS.md` 内核边界全部在 `NoHumanCode` 仓独立实施，每个 PR 只解决 1 个问题，且均须同时通过 `cargo test`（`standalone`）与 `cargo check --no-default-features`（嵌入式）。

- **`PR-CLI-01`（`src/command_execution.rs:103-159`）**：Windows PowerShell 校验原命令 `<= 8192` 后，对未含 `OutputEncoding` 且非 `param(`/`#requires` 开头的命令前置 `try { [Console]::OutputEncoding=[System.Text.Encoding]::UTF8; $OutputEncoding=[System.Text.Encoding]::UTF8 } catch {}\n`，并在解码输出时剥离前导 UTF-8 BOM。
- **`PR-CLI-02`（`src/command_execution.rs:48-81`）**：过滤 `WindowsApps\Microsoft.PowerShell*` 与 `%LOCALAPPDATA%\Microsoft\WindowsApps\{pwsh,powershell}.exe`（canonicalize 后复查并拒 `.cmd`/`.bat`），补 `C:\Program Files\PowerShell\7\pwsh.exe` 候选位，对候选跑一次 3s 超时 `CREATE_NO_WINDOW` 实测探针（`Write-Output ok`）并经 `OnceLock` 缓存。不静默切 `cmd.exe` 执行 PowerShell 语法。
- **`PR-CLI-03`（`src/command_execution.rs:114-126`）**：为命令子进程注入非交互防挂死环境变量（`TERM=dumb`、`PAGER=cat`、`GIT_PAGER=cat`、`GIT_EDITOR=true`、`GIT_TERMINAL_PROMPT=0`、`HGEDITOR=false`、`PYTHONUTF8=1`）。
- **`PR-CLI-04`（`src/command_execution.rs:154-166`）**：成功返回增加 `stdout_truncated`、`stderr_truncated` 布尔标记；`Deadline`/`Cancelled`/`OutputLimit` 报错中保留已捕获的尾部 `stdout`/`stderr` 诊断文本（由 `tool_call_application.rs:778` 统一脱敏与长度截断）。
- **`PR-CLI-05`（`src/process_lifetime.rs:397-440, 543-634`）**：Windows 以 `CREATE_NO_WINDOW | CREATE_SUSPENDED` 创建进程 → `AssignProcessToJobObject` → `ntdll::NtResumeProcess` 消除早期孙进程逃逸竞态；resume 失败立即 `start_kill` + `wait` 防挂起僵尸。
- **`PR-CLI-06`（`src/process_lifetime.rs:278-319, 488-530`）**：`read_pipe` 持续写入共享 `Arc<Mutex<Capture>>` 使 `collect_pipe` 超时不丢已读输出；退出后 `pipe_wait` 改为 `remaining.min(Duration::from_secs(2)).max(Duration::from_millis(50))` 并用异步等待替代 5ms 忙轮询，严格兼容既有 `deadline_closes_inherited_pipes_and_preserves_output`（300ms）单测语义。
- **`PR-CLI-07`（`src/mcp.rs:960-1005`）**：stdio MCP 子进程纳入 Windows Job Object / Unix 进程组（关闭时先关 stdin 给短宽限再清树，防 Windows `npx.cmd` 孤儿泄漏）；`stderr` 改由后台异步任务持续排空并保留 4KB 环形缓冲，握手或运行出错时附带诊断信息。
- **`PR-CLI-08`（`src/workspace.rs:144-164` 及 `edit_file`）**：`read_safe_file` 以 `FILE_FLAG_OPEN_REPARSE_POINT`（Windows）/ `O_NOFOLLOW`（Unix）打开句柄并对句柄复核 `metadata()` 消除 TOCTOU；读文本剥前导 BOM，`edit_file` 匹配前剥 BOM、写回保留原 BOM。
- **`PR-CLI-09`（`crates/core/src/domain.rs:178-190`、`src/workspace_identity.rs`）**：`scope_path` 补齐 `stem.trim_end_matches(' ')`、`CONIN$`/`CONOUT$` 与 `COM1..9`/`LPT1..9`/`¹²³` 精确校验；`workspace_identity.rs` 识别并拦截回环管理共享路径。
- **`PR-CLI-10`（`src/computer/windows.rs:86-130, 180-214`）**：`NativeTarget::open(pid)` 以 `PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION` 记录目标进程 `creation_filetime`，敏感动作前复核创建时间一致防 PID 复用。
- **`PR-CLI-11`（`crates/protocol/src/embedded.rs`、`src/embedded/turn.rs:297-380`）**：在 `ToolHost` 新增默认方法 `fn is_parallel(&self, _session: &str, _run: &str, _name: &str) -> bool { false }`（向后兼容上游 PR）；`dispatch()` 保持 `review()` 串行，执行阶段以 `tokio::sync::RwLock<()>` 并发跑 `is_parallel == true` 工具、独占跑 `false` 工具，按原序落盘 `Message::Tool`，取消或致命错误时等待全部在途子任务收尾并配对补全结果。
- **`PR-CLI-12`（`src/embedded/turn.rs:258-296`）**：当模型调用未声明工具名或参数未过 Schema 校验（且 `args` 为合法 JSON 对象，不破坏 C3）时，合成 `is_error: true` 纠错工具结果返还模型自纠，单回合硬限连续 2 次防死循环。

---

## 5. 明确不实施项（防踩坑与 YAGNI 红线）

| 放弃/延后项 | 决策 | 不实施原因（避免踩的坑） |
| --- | --- | --- |
| Windows Git Bash Head-Start 预热池 | **延后（暂不做）** | 预热子进程长期持有 `cwd` 目录句柄，会导致 Windows 删除/重命名工程目录和清理 worktree 报 `EPERM`/`ERROR_SHARING_VIOLATION`；且 Coda 文件工具均已原生 Rust 化，ROI 过低 |
| `codabot` `bash` 工具静默兜底 PowerShell | **明确不做** | `packages/bot/src/shell.ts` 按 POSIX 语法审查，静默切 PowerShell 会造成严重安全绕过与命令语法全失败；未来若需支持须作为独立工具并配独立 PowerShell 规则集 |
| 对文件 `read` 拦截 NTFS 硬链接 | **明确不做** | Windows `pnpm` 项目 `node_modules` 与硬链接仓库大量存在 `nNumberOfLinks > 1`，拦 `read` 会造成大面积不可用；仅拦 `WriteMode::Append` 原位写即覆盖真实篡改风险 |
| 重型 OS 提权沙箱（离线账户/WFP/私有桌面） | **现阶段不做** | 需管理员 UAC 安装、与杀软高对抗，且会引入 `pnpm` 冲突、偶发 `mkdir EPERM` 与 loopback 隔离体验退化，违背 Coda Bot 免提权个人助手定位 |
| 跨进程 RPC 拆分 / 定制 JS 运行时 Fork / Console Holder | **明确不做** | Coda 已落地 Tauri 2 单 Rust 宿主，原生调用 Win32/ntdll 零跨界损耗，无需引入额外进程与运行时分叉；仅吸收「机密永不进 argv」纪律即可 |
| `Finish::Length` 默认自动续写 / 直接删除 QuickJS `grep` | **明确不做** | 无约束自动续写会造成失控计费；删除 QuickJS 会破坏 `files/catalog.json` 承诺的 JS 正则（前瞻/后顾/反向引用）兼容契约 |
