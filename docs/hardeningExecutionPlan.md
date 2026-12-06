# Coda Bot 与 Coda CLI 架构加固执行方案（三轮审查定稿 · 一问题一 PR）

> 状态：**执行方案定稿（Plan）**，与 [`docs/hardeningModificationPlan.md`](./hardeningModificationPlan.md) 严格 1:1 对齐；本分支仅提交规划文档，尚未进入运行时源码实施。
> 基线承诺：`codabot` 仓 `dev`（`17ff1c4d`），`NoHumanCode` 仓 `feat/embedded-kernel-s6`（`c4110f14`）。
> 权威约束：全仓总纲服从 [`AGENTS.md`](../AGENTS.md)，客户端 Rust 构建与契约同步服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)。

---

## 1. 核心铁律：一个问题一个 PR，绝不做大 PR

为降低审查认知负担、彻底消除合并冲突并保证任意单点可独立回滚，全流程执行以下硬性 PR 约束：

1. **单一问题原则**：每个 PR 只解决 1 个明确问题，标题采用 `type(scope): 摘要`，正文写明行为变化、实际验证与已知限制；**禁止**在同一个 PR 中顺手合并多个问题、跨模块捎带重构或混合功能增强与 Bug 修复。
2. **Diff 体积红线**：除必要的文档同步与 `Cargo.lock` 变动外，单个 PR 的核心逻辑改动建议控制在 **50–250 行**以内；若实施中发现单个问题不得不改动超过 300 行逻辑代码，须先拆出只含重构或基础设施的前置小 PR。
3. **热文件串行、无重叠文件并行**：多个 PR 触及同一热文件时，严格按串行通道逐个合入（前一个 PR 合入目标分支后，下一个 PR 再 rebase 并提审）；互不重叠的 PR 可同时并行提审。
4. **单 PR 独立闭环**：每个 PR 自己完成受影响文档（`readme.md` / 领域规范）的实时同步、对应仓库的编译与手工/单元测试验证，以及独立 `git revert` 可回滚性确认。

---

## 2. 执行方案三轮审查结论（防实施踩坑红线）

- **第 1 轮（粒度拆分与依赖拓扑审查）**：将原有按波次打包的复合任务彻底打散为 **33 个单一职责小 PR**（`codabot` 21 个 + `NoHumanCode` 12 个），明确每个 PR 的分支名、目标分支、精准文件清单与前置依赖；双仓仅在 `PR-CLI-11 -> PR-CB-17` 存在唯一显式跨仓锁定点，其余 PR 均双仓解耦。
- **第 2 轮（热文件冲突、双仓测试差异与编译内嵌同步审查）**：
  1. **热文件串行通道（严禁并行开 PR 互踩）**：
     - `codabot` `packages/bot/src/shell.ts` 通道：`PR-CB-01` → `PR-CB-08` → `PR-CB-12a` → `PR-CB-12b`
     - `codabot` `crates/codaRuntime/src/shell/*` 通道：`PR-CB-03` → `PR-CB-04` → `PR-CB-05` → `PR-CB-06` → `PR-CB-07`
     - `codabot` `crates/codaRuntime/src/approval/*` 通道：`PR-CB-02` → `PR-CB-14` → `PR-CB-15`（与 `PR-CB-17` 错开）
     - `NoHumanCode` `src/command_execution.rs` 通道：`PR-CLI-01` → `PR-CLI-02` → `PR-CLI-03` → `PR-CLI-04`
     - `NoHumanCode` `src/process_lifetime.rs` 通道：`PR-CLI-05` → `PR-CLI-06` → `PR-CLI-07`
     - `NoHumanCode` `src/embedded/turn.rs` 通道：`PR-CLI-11` → `PR-CLI-12`
  2. **无文件重叠的可并行 PR 组（首批可直接同时开）**：
     - `codabot` 首批无冲突并行组：`PR-CB-01`、`PR-CB-02`、`PR-CB-03`、`PR-CB-09`、`PR-CB-10`、`PR-CB-11`、`PR-CB-18`、`PR-CB-19`（8 个 PR 修改文件完全互不相交）。
     - `NoHumanCode` 首批无冲突并行组：`PR-CLI-01`、`PR-CLI-05`、`PR-CLI-08`、`PR-CLI-09`、`PR-CLI-10`、`PR-CLI-11`（6 个 PR 修改文件完全互不相交）。
  3. **双仓测试规范红线隔离**：
     - **`codabot` 仓**：严守 `AGENTS.md`「测试由软测人员负责，代码中不新增测试模块」——绝不在 `codabot` 新增 `#[cfg(test)]`、`.test.ts`、`.spec.ts`、`check*.ts`；验证一律用 `cargo check --workspace --locked`、`cargo clippy --locked`、`bun run typecheck` 及仓库外临时 `git worktree` 实机手工验证。
     - **`NoHumanCode` 仓**：独立开源仓库自带完整 `#[cfg(test)]` 与 `tests/` 套件，每个 `PR-CLI-*` 均须同步补充/跑通 `cargo test`，且**必须额外执行 `cargo check --no-default-features`** 守住嵌入式零 `standalone` 依赖泄漏红线。
  4. **编译期跨语言内嵌同步门禁（`developerWhitepaper.md` §2.6）**：凡改动 `packages/bot/src/*.ts`（`PR-CB-01`/`08`/`12a`/`12b`/`13`），除 `bun run --filter '@coda/bot' typecheck` 外必须执行 `cargo check -p coda-plugin-host -p coda-runtime --locked` 核验 `coda-bundler`（`oxc`）内存打包与 QuickJS 纯函数兼容性。
  5. **四端与独立 App 构建档条件编译门禁**：改动 `codaCore`/`codaRuntime`/`codaKernel` 的每个 PR 须保证 Windows/Unix 条件编译隔离，并核验 `--no-default-features --features bot` 与 Android 编译零告警。
- **第 3 轮（终审签核与公开仓脱敏审计）**：确认全部 33 张 PR 卡片均满足小粒、可独立验签与独立回滚，所有文件名小驼峰，零本机路径、零凭据/IP、零自动化代理署名，且同步登记进 `docs/docMap.md` 与 `docs/readme.md`。

---

## 3. `codabot` 仓逐 PR 执行清单（21 个小 PR，面向 `dev`）

> 除 `PR-CB-20` 对齐 `plan/remoteDesktop` 外，其余 20 个 PR 均以 `dev` 为 Base 与合入目标，绝不直接向 `main` 推送。

| PR 编号 | 建议分支名 | 唯一解决的问题 | 精准触达文件 | 前置 PR / 通道 | 同步文档 | 专属验证与验收要点 |
| --- | --- | --- | --- | --- | --- | --- |
| **`PR-CB-01`** | `fix/shellGitConfigBypass` | 封堵 `git -c`/`--config-env`/`--exec-path` 绕过只读检查 | `packages/bot/src/shell.ts` | 无（`shell.ts` #1） | `packages/bot/readme.md`（按需） | `@coda/bot` typecheck + `cargo check -p coda-plugin-host -p coda-runtime --locked`；核验 `git -c core.fsmonitor=x status <受保护路径>` 被拦截、普通 `git status` 正常 |
| **`PR-CB-02`** | `fix/intentThinkingBudget` | 修 Anthropic 思考模型意图复核 `200` token 必触 `MODEL_THINKING_BUDGET` | `crates/codaRuntime/src/approval/intent.rs` | 无（`approval` #1） | 无 | `cargo check/clippy -p coda-runtime --locked`；临时副本分别用 Anthropic 思考模型与 OpenAI 模型实测自动模式原话复核不再 100% 退回弹卡 |
| **`PR-CB-03`** | `fix/winNtResumeProcessJob` | `NtResumeProcess` 替全局线程快照 + `Owned` 入 Job + 嵌套 Job 降级 | `crates/codaCore/src/supervisor/processGroup.rs`、`crates/codaRuntime/src/{shell/{windows,process},mcpClient/stdio,executors/process}.rs`、`crates/codaRuntime/Cargo.toml` | 无（`shell` #1） | `crates/codaCore/readme.md`、`crates/codaRuntime/readme.md` | 四端条件编译 `cargo check --workspace --locked`；Windows 实测终端/MCP/ffmpeg 取消后无孤儿孙进程，确认已删除 `Win32_System_Diagnostics_ToolHelp` |
| **`PR-CB-04`** | `fix/winGitBashResolve` | 补强 Windows Git Bash 探测（`git.exe` 反推、避 WSL stub、探针缓存、删失效 `shellPath` 提示） | `crates/codaRuntime/src/shell/process.rs` | `PR-CB-03`（`shell` #2） | `crates/codaRuntime/readme.md` | Windows 实机核验标准/便携 Git Bash、仅含 `System32\bash.exe` stub、以及 `Git\bin` 前置 `PATH` 不干扰系统 `ssh-agent` |
| **`PR-CB-05`** | `fix/shellNonInteractiveEnv` | 注入防挂死非交互环境变量（`PAGER`/`GIT_EDITOR`/`GIT_TERMINAL_PROMPT`/`TERM`/`PYTHONUTF8` 等） | `crates/codaRuntime/src/shell/process.rs` | `PR-CB-04`（`shell` #3） | 无 | `cargo check -p coda-runtime --locked`；临时副本实测 `git log` 与无凭据 `git fetch` 不空等 120s 空闲超时 |
| **`PR-CB-06`** | `fix/shellSpillTmpAndDrain` | 对齐 16KB 落盘迁入 `~/.coda/cd-<uuid>/tmp/` + 退出 drain 窗提至 2s | `crates/codaRuntime/src/shell/{mod,execute,output,process}.rs`、`driver/native.rs`、`desktop/catalog.rs` | `PR-CB-05`（`shell` #4） | `crates/codaRuntime/readme.md` | 实测 25KB 输出落盘至 `cd-<uuid>/tmp/coda-shell-*.log` 且 `read` 工具可回读；绑定外部 Git 目录零未跟踪文件；无系统 `%TEMP%` 残留 |
| **`PR-CB-07`** | `feat/shellStderrQuota` | 拆 `stdout`/`stderr` 双管并在截断时按 `stderr` 2/3、`stdout` 1/3 配额聚合 | `crates/codaRuntime/src/shell/{process,output,execute}.rs` | `PR-CB-06`（`shell` #5） | `crates/codaRuntime/readme.md` | 实测小输出保持原时序；100KB stdout + 2KB stderr 报错场景下 stderr 完整保留 |
| **`PR-CB-08`** | `fix/winLoopbackAdminShare` | 识别并拦截 Windows 回环管理共享（`\\localhost\C$`/`\\127.0.0.1\C$`） | `crates/codaCore/src/path.rs`、`packages/bot/src/shell.ts` | `PR-CB-01`（`shell.ts` #2） | `crates/codaCore/readme.md` | `cargo check -p coda-core -p coda-plugin-host --locked` + `@coda/bot` typecheck；验证 `//localhost/c$/Windows` 触发硬拦截 |
| **`PR-CB-09`** | `fix/appendHardlinkGuard` | `WriteMode::Append` 原位写拦截硬链接（不误杀 `read` / `pnpm`） | `crates/codaCore/src/storage/mod.rs` | 无（可并行） | `crates/codaCore/readme.md` | `cargo check/clippy -p coda-core --locked`；Windows 实测 `Append` 拒绝硬链接目标，而 `Atomic` 写与 `read` 读取 `pnpm` 硬链接完全正常 |
| **`PR-CB-10`** | `fix/readStripUtf8Bom` | `read` 工具读取 UTF-8 剥离前导 BOM（对齐 `edit.rs`） | `crates/codaRuntime/src/files/output.rs` | 无（可并行） | 无 | `cargo check -p coda-runtime --locked`；实测带 BOM 文件 `read` 首行无 `\u{feff}` 且 `edit` 写回仍保 BOM |
| **`PR-CB-11`** | `perf/grepRustFastPath` | `grep` 纯 Rust `regex` 快路径 + JS 专属语法回退 QuickJS | `crates/codaRuntime/src/files/search.rs` | 无（可并行） | `crates/codaRuntime/readme.md` | `cargo check/clippy -p coda-runtime --locked`；实测普通正则走 Rust 快路径大幅提速，`(?=...)`/`\1`/中文 `\w+` 自动回退 QuickJS 输出零差异 |
| **`PR-CB-12a`** | `fix/shellWindowsLolbinRules` | 补 Windows LOLBin、修 `powershell -File` 负向先行绕过、补跨 shell 指南 | `packages/bot/src/shell.ts`、`crates/codaRuntime/src/shell/mod.rs` | `PR-CB-08`（`shell.ts` #3） | `docs/botMode.md`、`packages/bot/readme.md` | `@coda/bot` typecheck + `cargo check -p coda-plugin-host -p coda-runtime --locked`；验证 `powershell -File ./a.ps1` 仍可用、`powershell -Command x -File y` 与 `mshta`/`certutil` 被拦 |
| **`PR-CB-12b`** | `fix/shellUnicodeDashAndGitChain` | 补参数首位 Unicode Dash、`.git/` 写+执行组合与 `taskkill /IM` 提示 | `packages/bot/src/shell.ts` | `PR-CB-12a`（`shell.ts` #4） | `docs/botMode.md`、`packages/bot/readme.md` | `@coda/bot` typecheck + `cargo check -p coda-plugin-host -p coda-runtime --locked`；验证 `echo "方案 — 一"` 不误报、`–force` 被拦、工作区内 `cd sub && git status` 不误杀、写 `.git/hooks`+`git` 被拦 |
| **`PR-CB-13`** | `feat/intentDimensionalReview` | `intent.ts` 升级维度化复核 + 纯函数无碰撞 `UNTRUSTED` 边界 | `packages/bot/src/intent.ts` | `PR-CB-02`（可与 `PR-CB-14` 并行） | `docs/botMode.md`、`packages/bot/readme.md` | `@coda/bot` typecheck + `cargo check -p coda-plugin-host -p coda-runtime --locked`；验证 QuickJS 零 `crypto` 依赖、缺维 fail-closed、自动模式合法原话操作仍顺畅放行 |
| **`PR-CB-14`** | `feat/approvalDeniedRepeat` | `TurnApproval` 同回合连续被拒 `>=2` 次自动升级为 `RequireConfirmation` | `crates/codaRuntime/src/approval/mod.rs` | `PR-CB-02`（`approval` #2） | `docs/botMode.md` | `cargo check/clippy -p coda-runtime --locked`；实测连续拒绝 2 次后不可跳过确认，主人发新插话后复位 |
| **`PR-CB-15`** | `feat/guardCredentialEgressDlp` | 高精度凭据指纹外传闸门扩面至 `web_fetch`/`browser`/`mcp_*`/`bash` | `crates/codaRuntime/src/approval/{guard,mod}.rs` | `PR-CB-14`（`approval` #3） | `docs/botMode.md`、`crates/codaRuntime/readme.md` | `cargo check/clippy -p coda-runtime --locked`；实测含 Git SHA/UUID 文件外发零误报，含 `sk-`/私钥片段外发准确弹窗拦截 |
| **`PR-CB-16`** | `feat/mcpToolDriftGuard` | 外部 MCP 工具描述与 Schema SHA-256 漂移检测（`McpDrift`） | `crates/codaRuntime/src/mcpClient/{tools,pool,config}.rs`、`approval/mod.rs` | `PR-CB-15` | `crates/codaRuntime/readme.md` | `cargo check/clippy -p coda-runtime --locked`；实测外部 MCP 修改既有工具描述后强制复审，合法动态新增工具按常规首次授权 |
| **`PR-CB-17`** | `feat/kernelParallelToolDispatch` | 升级 `NoHumanCode` 锁定 SHA 并接入 `executionMode: "parallel"` 并发与串行卡锁 | `crates/codaKernel/Cargo.toml`、`Cargo.lock`、`crates/codaRuntime/src/driver/tools.rs`、`crates/codaRuntime/src/approval/mod.rs` | **`PR-CLI-11`**、`PR-CB-16` | `crates/codaKernel/readme.md`、`docs/botMode.md` | 核对 `coda` 与 `coda-protocol` 同 SHA + `cargo check --workspace --locked`；实测群聊主机并发 `messageBot` 同批并行、多张授权卡串行弹出不竞态 |
| **`PR-CB-18`** | `fix/kernelPreserveLengthTruncation` | `Finish::Length` 且无半截工具调用时保留已流式文本并标截断 | `crates/codaKernel/src/transport/{stream,responses}.rs` | 无（可并行） | `crates/codaKernel/readme.md` | `cargo check/clippy -p coda-kernel --locked`；实测触发 `max_output_tokens` 时保留已流式文本且给出清晰截断提示，不自动续写 |
| **`PR-CB-19`** | `fix/customProviderCompatRetry` | 离线自定义供应商明确特性不支持 400 单次剥离重试 | `crates/codaKernel/src/transport.rs` | `PR-CB-18`（若改同文件区） | `crates/codaKernel/readme.md` | `cargo check/clippy -p coda-kernel --locked`；实测模拟不支持 `prompt_cache_key`/`thinking` 的 400 自动剥离重试 1 次后成功，最多重试 1 次 |
| **`PR-CB-20`** | `docs/remoteDesktopHardeningSpec` | `remoteDesktopDesign.md` RD1–RD3 补充版本门控/UIA/Lease/熔断 | `docs/remoteDesktopDesign.md` | 独立（面向 `plan/remoteDesktop`） | `docs/remoteDesktopDesign.md` | 核对相对链接与脱敏边界；随 RD1/RD2 评审同步推进 |

---

## 4. `NoHumanCode`（`codacli`）仓逐 PR 执行清单（12 个小 PR）

> 全部面向 `ZASENJC/NoHumanCode` 的 `feat/embedded-kernel-s6`（或向上游 `Waitforw1nd/NoHumanCode` 逐个提小 PR）。每个 PR 均须双跑 `cargo test` 与 `cargo check --no-default-features`。

| PR 编号 | 建议分支名 | 唯一解决的问题 | 精准触达文件 | 前置 PR / 通道 | 专属验证与回归要点 |
| --- | --- | --- | --- | --- | --- |
| **`PR-CLI-01`** | `fix/winPowershellUtf8Prefix` | Windows PowerShell 注入 UTF-8 输出编码前缀 + 解码剥 BOM | `src/command_execution.rs` | 无（`cmd_exec` #1） | `cargo test command_execution` + `cargo check --no-default-features`；覆盖中文输出、8192 边界长度、`param(`/`#requires` 首行脚本单测 |
| **`PR-CLI-02`** | `fix/winShellStoreFilterAndProbe` | 过滤 Store PowerShell + 补 `Program Files\PowerShell\7\pwsh.exe` + 探针缓存 | `src/command_execution.rs` | `PR-CLI-01`（`cmd_exec` #2） | `cargo test command_execution` + `cargo check --no-default-features`；覆盖 Store/WindowsApps 路径过滤与 `.cmd` 拒绝单测 |
| **`PR-CLI-03`** | `fix/commandNonInteractiveEnv` | 注入防挂死非交互环境变量（`PAGER`/`GIT_EDITOR`/`GIT_TERMINAL_PROMPT`/`TERM`/`PYTHONUTF8`） | `src/command_execution.rs` | `PR-CLI-02`（`cmd_exec` #3） | `cargo test command_execution` + `cargo check --no-default-features`；核验敏感 env 过滤逻辑不受破坏 |
| **`PR-CLI-04`** | `fix/commandTruncationAndTimeoutOutput` | 暴露 `stdout_truncated`/`stderr_truncated` 并在超时/取消错误保留脱敏尾部输出 | `src/command_execution.rs` | `PR-CLI-03`（`cmd_exec` #4） | `cargo test command_execution` + `cargo check --no-default-features`；覆盖截断标记与超时保留尾部诊断输出单测（经 `scrub`） |
| **`PR-CLI-05`** | `fix/winSuspendedJobAssign` | Windows `CREATE_NO_WINDOW \| CREATE_SUSPENDED` → 入 Job → `NtResumeProcess` 消竞态 | `src/process_lifetime.rs` | 无（`proc_life` #1） | `cargo test process_lifetime` + `cargo check --no-default-features`；验证 resume 失败路径无挂起僵尸进程 |
| **`PR-CLI-06`** | `fix/pipeSharedCaptureAndDrainCap` | `collect_pipe` 共享缓冲防丢输出 + 退出后 `pipe_wait` 封顶 2s 去 5ms 忙轮询 | `src/process_lifetime.rs` | `PR-CLI-05`（`proc_life` #2） | `cargo test process_lifetime` + `cargo check --no-default-features`；确认 `deadline_closes_inherited_pipes_and_preserves_output` 与长超时孙进程持管 2s 收尾单测全绿 |
| **`PR-CLI-07`** | `fix/mcpStdioJobAndStderrRing` | stdio MCP 子进程入 Job/进程组 + 后台异步 stderr 4KB 环形缓冲 | `src/mcp.rs` | `PR-CLI-06`（`proc_life` #3） | `cargo test mcp` + `cargo check --no-default-features`；验证 Windows 关闭 MCP 无孤儿孙进程、高输出 stderr 不断流死锁、握手失败带诊断 |
| **`PR-CLI-08`** | `fix/workspaceHandleReadAndBom` | `read_safe_file` 句柄防 TOCTOU + 读剥 BOM / `edit_file` 写保 BOM | `src/workspace.rs` | 无（可并行） | `cargo test workspace` + `cargo check --no-default-features`；验证重解析点/软链拒绝及 BOM 文件往返编辑不产生噪声 diff |
| **`PR-CLI-09`** | `fix/pathDosDeviceAndLoopbackShare` | `scope_path` DOS 设备名变体补全 + `workspace_identity` 回环管理共享防护 | `crates/core/src/domain.rs`、`src/workspace_identity.rs` | 无（可并行） | `cargo test` + `cargo check --no-default-features`；覆盖 `CON .txt`/`CONIN$`/`COM¹` 与 `\\localhost\C$` 拒绝单测 |
| **`PR-CLI-10`** | `fix/computerWinPidCreationTime` | `computer/windows.rs` 记录并复核目标进程 `creation_filetime` 防 PID 复用 | `src/computer/windows.rs` | 无（可并行） | `cargo test computer` + `cargo check --no-default-features`；核验 `PROCESS_QUERY_LIMITED_INFORMATION` 在普通用户目标窗口可正常读取创建时间 |
| **`PR-CLI-11`** | `feat/embeddedParallelToolRwLock` | `ToolHost::is_parallel`（默认 `false`）+ 串行 `review` + `RwLock` 并发 execute + 顺序落盘 | `crates/protocol/src/embedded.rs`、`src/embedded/turn.rs` | 无（`embedded` #1） | `cargo test` + `cargo check --no-default-features`；单测覆盖并发耗时、串行屏障、顺序落盘、取消/致命错配对补全结果 |
| **`PR-CLI-12`** | `feat/embeddedMalformedToolRecovery` | 未知工具名 / Schema 错回传 `is_error: true` 有限自愈（上限 2 次） | `src/embedded/turn.rs` | `PR-CLI-11`（`embedded` #2） | `cargo test` + `cargo check --no-default-features`；单测覆盖 1 次自愈成功、连续 2 次耗尽失败、非对象 `args` 不污染 C3 |

---

## 5. 每个 PR 提审前的统一硬性门禁

每个小 PR 开出与合入前，逐项核对以下 5 条硬红线：

1. **单一问题与小体量核对**：检查 `git diff --stat`，确认无无关文件、无顺手重构、单 PR 可用一句话说清「修了什么、怎么验证、怎么一键 revert」。
2. **双仓测试纪律核对**：
   - `codabot` PR 绝不新增任何测试文件、测试框架或 `#[cfg(test)]`，统一经 `cargo check --workspace --locked`、`cargo clippy --locked`、`bun run typecheck` 及仓库外临时 `git worktree` 副本实机验证（收尾清钥匙串、杀进程树、删副本）；
   - `NoHumanCode` PR 必须同时通过 `cargo test`（`standalone`）与 `cargo check --no-default-features`（嵌入式）。
3. **跨语言内嵌与多构建档核对**：
   - 改 `packages/bot/src/*.ts` 必跑 `cargo check -p coda-plugin-host -p coda-runtime --locked`；
   - 改 `codaCore`/`codaRuntime`/`codaKernel` 必查 Windows/Unix `cfg` 隔离与裁剪 feature（如 `--no-default-features --features bot`）编译通过；
   - 严禁在客户端代码、脚本或 `build.rs` 新增任何 `Bun.*` / `bun:*` / 外部 Bun 调用。
4. **文档实时同步核对**：行为、边界、契约或锁定 SHA 变化时，在**同一个小 PR** 内同步更新受影响的 `readme.md` / 规范文档；未实测的平台或场景如实写进 PR 正文的「已知限制」，绝不虚报已通过。
5. **公开仓库脱敏核对**：提交说明、代码、注释与文档严禁包含本机绝对路径、主机别名与 IP、凭据与密钥标识、生产数据、合作方私有信息及任何自动化代理署名。
