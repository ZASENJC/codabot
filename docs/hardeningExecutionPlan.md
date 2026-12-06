# Coda Bot 与 Coda CLI 架构加固执行方案（三轮审查定稿）

> 状态：**执行方案定稿（Plan）**，与 [`docs/hardeningModificationPlan.md`](./hardeningModificationPlan.md) 配套使用；本分支仅提交规划文档，尚未进入运行时源码实施。
> 基线承诺：`codabot` 仓 `dev`（`17ff1c4d`），`NoHumanCode` 仓 `feat/embedded-kernel-s6`（`c4110f14`）。
> 权威约束：全仓总纲服从 [`AGENTS.md`](../AGENTS.md)，客户端 Rust 构建与契约同步服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)。

---

## 1. 执行方案三轮审查结论（防实施踩坑红线）

本执行方案在落地编排上经过三轮独立审查，前置消除了双仓联调、热文件冲突、编译期同步与跨平台条件编译四类高发事故：

- **第 1 轮（分波次依赖拓扑与双仓解耦审查）**：
  - 将全部修改拆分为 **4 个波次（Wave 0 → Wave 1 → Wave 2 → Wave 3）**；其中 **Wave 0-A（`codabot`）** 与 **Wave 0-B（`NoHumanCode`）** 彻底解耦，可并行推进，不互相等待发版；跨仓强依赖集中收敛至 **Wave 2（`SHARED-01`）**，先合入 `NoHumanCode` 再由 `codabot` 单次更新锁定 `rev`。
- **第 2 轮（落地风险、热文件串行化、跨端条件编译与回滚审查）**：
  1. **热文件强制串行队列**：
     - `packages/bot/src/shell.ts` 被 `W0-1`、`W0-6`、`W1-2` 共同触及 → 必须按 `W0-1 -> W0-6 -> W1-2` 串行合入，禁止并行开多分支改写同一文件。
     - `crates/codaRuntime/src/shell/*` 被 `W0-3`、`W0-4`、`W0-5` 共同触及 → 必须按 `W0-3 -> W0-4 -> W0-5` 线性顺序实施。
     - `crates/codaRuntime/src/approval/*` 被 `W0-2`、`W1-3` 共同触及 → 必须 `W0-2` 先止血并验收后再进 `W1-3`。
  2. **双仓测试策略红线隔离（严禁混用！）**：
     - **`codabot` 仓**：严守 `AGENTS.md`「测试由软测人员负责，代码中不新增测试模块」——**严禁**在 `codabot` 内新增 `#[cfg(test)]`、`.test.ts`、`.spec.ts`、`check*.ts`；验证统一采用 `cargo check --workspace --locked`、`cargo clippy --locked`、`bun run typecheck` 与仓库外临时 `git worktree` 副本的实机手工验证。
     - **`NoHumanCode` 仓**：独立上游开源仓库自带完整测试套件（`#[cfg(test)]` 与 `tests/`），每次修改**必须**同步维护并跑通 `cargo test`，且**必须额外执行 `cargo check --no-default-features`**，防止 `standalone` 可选依赖（如 `windows-sys`）误泄漏到 `codabot` 使用的嵌入式特性路径。
  3. **编译期跨语言内嵌同步硬门禁（`developerWhitepaper.md` §2.6）**：
     - 凡改动 `packages/bot/src/*.ts`，不可只跑 TS `typecheck`，必须同时执行 `cargo check -p coda-plugin-host -p coda-runtime --locked`，验证纯 Rust `coda-bundler`（`oxc`）内存打包及 QuickJS 沙箱加载无非标准 API 依赖（如禁止 `crypto.randomUUID`）。
  4. **四端与独立 App 构建档条件编译门禁**：
     - 凡改动 `codaCore` / `codaRuntime` / `codaKernel`，须保证全部 Win32/`ntdll` 代码严格收在 `#[cfg(windows)]`、Unix 代码收在 `#[cfg(unix)]`，并交叉检查关闭可选产品 feature（`--no-default-features --features bot` 等）及移动端（Android `Platform::Phone`）编译零警告、零未用导入。
  5. **回滚粒度**：每个任务包（`W0-1`–`W2-1`、`C0-1`–`C2-1`）严格对应 **1 个原子提交**（遵守 `AGENTS.md` `type(scope): 摘要` + 中文正文：行为变化、实际验证、已知限制），任何单包出现线上异常均可独立 `git revert` 而不牵连其他波次。
- **第 3 轮（实操完备性与公开仓库脱敏终审）**：
  - 核对所有文档均采用小驼峰命名、无本机绝对路径/用户名/凭据/IP/私有运维信息、不署任何自动化代理名称、同步更新 `docs/docMap.md` 与 `docs/readme.md` 索引，且所有尚未在真实工具链上执行过的验证项均明确标记为「待实施阶段在具备工具链的环境执行」，严禁虚报通过。

---

## 2. 总体波次与依赖拓扑

```text
Wave 0-A (codabot, 基于 dev)              Wave 0-B (NoHumanCode, 基于 feat/embedded-kernel-s6)
  W0-1 (CB-01: git -c 漏洞)                 C0-1 (CLI-01/02/04: PS UTF-8 + Store 过滤 + env/截断/超时输出)
    ↓                                         ↓
  W0-2 (CB-02: intent 思考预算 Bug)         C0-2 (CLI-03: 挂起入 Job + 共享缓冲 + 2s drain)
    ↓                                         ↓
  W0-3 (CB-04: NtResumeProcess/Job)         C0-3 (CLI-05/06/07: MCP Job/stderr + BOM/TOCTOU + PID 时间)
    ↓                                         │
  W0-4 (CB-05: Win Bash 探测 + env)           │
    ↓                                         │
  W0-5 (CB-03: tmp/ 落盘 + stderr 2/3)        │
    ↓                                         │
  W0-6 (CB-06: 回环共享/Append硬链/BOM)        │
    ↓                                         │
Wave 1 (codabot, 无跨仓依赖)                   │
  W1-1 (CB-07: grep Rust 快路径 + QJS 回退)    │
  W1-2 (CB-08: shell.ts 规则补强 + 指南)       │
  W1-3 (CB-02b/09: 维度复核/repeat/DLP/Drift)  │
    │                                         ↓
    └──────────────► Wave 2 (双仓协同) ◄──────┘
                       C2-1 (NoHumanCode: ToolHost::is_parallel + RwLock + 有限自愈)
                         ↓ (合并并锁定完整 SHA)
                       W2-1 (codabot: 升级 rev + 接入 parallel + Finish::Length/400 自愈)
                         ↓
Wave 3 (plan/remoteDesktop 路线，不阻塞 dev)
  W3-1 (CB-11: RD1–RD3 吸纳版本能力门控 + UIA/axDiff + Lease 心跳 + 子进程熔断)
```

---

## 3. 分任务执行卡片

### 3.1 Wave 0-A：`codabot` 独立止血包（基于 `dev`）

| 任务编号 | 对应方案 | 触达文件清单 | 前置依赖 | 同步文档 | 验收与手工验证要点 |
| --- | --- | --- | --- | --- | --- |
| **`W0-1`** | `CB-01` | `packages/bot/src/shell.ts` | 无 | `packages/bot/readme.md`（若说明有变） | `bun run --filter '@coda/bot' typecheck` + `cargo check -p coda-plugin-host -p coda-runtime --locked`；临时副本实机验证 `git -c core.fsmonitor=x status <受保护路径>` 被硬拦截，工作区内普通 `git status` 正常 |
| **`W0-2`** | `CB-02`（P0） | `crates/codaRuntime/src/approval/intent.rs` | 无 | 无（行为修复） | `cargo check -p coda-runtime --locked` + `cargo clippy -p coda-runtime --locked`；临时副本分别用 Anthropic Messages 思考模型与 OpenAI 模型测试自动模式原话复核，确认不再触发 `MODEL_THINKING_BUDGET` |
| **`W0-3`** | `CB-04` | `crates/codaCore/src/supervisor/processGroup.rs`、`crates/codaRuntime/src/shell/{windows,process}.rs`、`crates/codaRuntime/src/mcpClient/stdio.rs`、`crates/codaRuntime/src/executors/process.rs`、`crates/codaRuntime/Cargo.toml`、`Cargo.lock`（若特性裁剪变化） | 无 | `crates/codaCore/readme.md`、`crates/codaRuntime/readme.md` | Windows/macOS/Linux `cargo check --workspace --locked` + `cargo clippy -p coda-core -p coda-runtime --locked`；验证终端命令、外部 MCP stdio 与 ffmpeg/browser 启动/取消后无残留孙进程，且 `Win32_System_Diagnostics_ToolHelp` 已移除 |
| **`W0-4`** | `CB-05` | `crates/codaRuntime/src/shell/process.rs` | `W0-3` | `crates/codaRuntime/readme.md` | Windows 实机核验：标准安装 Git Bash、便携/自定义 PATH `git.exe` 反推、仅有 `System32\bash.exe` stub 场景均行为正确；核验 `Git\bin` 前置 `PATH` 不影响系统 `ssh-agent`；验证 `git log` 不进入分页挂起 |
| **`W0-5`** | `CB-03` | `crates/codaRuntime/src/shell/{mod,execute,output,process}.rs`、`crates/codaRuntime/src/driver/native.rs`、`crates/codaRuntime/src/desktop/catalog.rs` | `W0-4` | `crates/codaRuntime/readme.md` | 实机验证：(1) 25KB 输出（原 16KB–50KB 盲区）正确落盘至 `~/.coda/cd-<uuid>/tmp/coda-shell-*.log` 且 `read` 工具可回读；(2) 绑定外部 Git 仓库时工作树零未跟踪日志；(3) 100KB stdout + 2KB stderr 报错时 stderr 完整保留；(4) 退出后无残留系统 `%TEMP%` 垃圾文件 |
| **`W0-6`** | `CB-06` | `crates/codaCore/src/path.rs`、`crates/codaCore/src/storage/mod.rs`、`packages/bot/src/shell.ts`、`crates/codaRuntime/src/files/output.rs` | `W0-1` | `crates/codaCore/readme.md`、`crates/codaRuntime/readme.md` | 核验 `//localhost/c$/Windows` 触发硬拦截、`WriteMode::Append` 拒绝硬链接目标而 `WriteMode::Atomic` 与 `read` 正常读取 Windows `pnpm` 项目硬链接、含 UTF-8 BOM 文件经 `read` 首行无 `\u{feff}` 且 `edit` 写回仍保留 BOM |

---

### 3.2 Wave 0-B：`NoHumanCode`（`codacli`）独立止血包

> 操作分支：基于 `ZASENJC/NoHumanCode` 的 `feat/embedded-kernel-s6` 新建特性分支，全部改动在 `NoHumanCode` 仓内独立提交并同步补齐单元测试。

| 任务编号 | 对应方案 | 触达文件清单 | 前置依赖 | 必须执行的检查命令 | 关键防回归检查点 |
| --- | --- | --- | --- | --- | --- |
| **`C0-1`** | `CLI-01`、`CLI-02`、`CLI-04` | `src/command_execution.rs` | 无 | `cargo test command_execution` + `cargo check --no-default-features` | (1) 中文 Windows 输出 UTF-8 不乱码；(2) 8192 字符临界长度命令不因前缀误报超长；(3) `param(`/`#requires` 首行脚本不被破坏；(4) `WindowsApps\Microsoft.PowerShell*` 被过滤且探针有缓存；(5) 超时错误带已脱敏尾部 stdout/stderr，成功响应带 `stdout_truncated`/`stderr_truncated` |
| **`C0-2`** | `CLI-03` | `src/process_lifetime.rs` | 无 | `cargo test process_lifetime` + `cargo check --no-default-features` | (1) 挂起创建→入 Job→`NtResumeProcess` 失败路径零挂起僵尸；(2) 共享缓冲确保 drain 超时不丢失已读字节；(3) 既有测试 `deadline_closes_inherited_pipes_and_preserves_output` 与 `runs_and_kills_timed_out_process_cleanly` 全部通过；(4) 长超时（如 60s）命令在主进程退出但孙进程持管时 2s 内收尾 |
| **`C0-3`** | `CLI-05`、`CLI-06`、`CLI-07` | `src/mcp.rs`、`src/workspace.rs`、`crates/core/src/domain.rs`、`src/workspace_identity.rs`、`src/computer/windows.rs` | `C0-2`（若复用 `win_job` 封装） | `cargo test`（全量 `standalone`）+ `cargo check --no-default-features` | (1) MCP stdio 关闭后 Windows 无孤儿 `node`/`python` 进程，持续输出大量 stderr 不死锁；(2) `read_safe_file` 句柄防 TOCTOU，BOM 读剥写保；(3) `scope_path` 挡住 `CON .txt`/`CONIN$`/`COM¹`；(4) `NativeTarget` 用 `PROCESS_QUERY_LIMITED_INFORMATION` 记录并校验 `creation_filetime` |

---

### 3.3 Wave 1：`codabot` 性能与安全纵深包（无跨仓依赖）

| 任务编号 | 对应方案 | 触达文件清单 | 前置依赖 | 同步文档 | 验收与手工验证要点 |
| --- | --- | --- | --- | --- | --- |
| **`W1-1`** | `CB-07` | `crates/codaRuntime/src/files/search.rs` | 无 | `crates/codaRuntime/readme.md` | `cargo check -p coda-runtime --locked` + `cargo clippy -p coda-runtime --locked`；实机对照验证：(1) 普通文本/多选/忽略大小写走 Rust `regex` 快路径耗时大幅下降；(2) 含 `(?=...)` 前瞻、`\1` 反向引用或中文文本 `\w+` 自动回退 QuickJS 且结果与改造前逐行一致 |
| **`W1-2`** | `CB-08` | `packages/bot/src/shell.ts`、`crates/codaRuntime/src/shell/mod.rs` | `W0-6` | `docs/botMode.md`、`packages/bot/readme.md` | `bun run --filter '@coda/bot' typecheck` + `cargo check -p coda-plugin-host -p coda-runtime --locked`；逐项实测：(1) `echo "方案 — 第一版"` 不误报，参数首位 `–force` 触发授权；(2) `powershell -File ./work.ps1` 保持工作流畅通，`powershell -Command "x" -File y` 被拦截；(3) 工作区内 `cd sub && git status` 放行，写 `.git/hooks/pre-commit` + `git commit` 与 `cd /tmp && git status` 触发授权；(4) `mshta`/`certutil`/`Start-Process https://...` 触发授权 |
| **`W1-3`** | `CB-02b`、`CB-09` | `packages/bot/src/intent.ts`、`crates/codaRuntime/src/approval/{mod,guard}.rs`、`crates/codaRuntime/src/mcpClient/{tools,pool,config}.rs` | `W0-2` | `docs/botMode.md`、`crates/codaRuntime/readme.md` | `bun run --filter '@coda/bot' typecheck` + `cargo check -p coda-plugin-host -p coda-runtime --locked`；实机验证：(1) QuickJS 内 `buildIntentReview` 无 `crypto` 报错且 `parseIntentReview` 对不完整/越界维度一律 fail-closed；(2) 同回合连续被拒 2 次升级为不可跳过授权卡，主人新插话后复位；(3) 读含 Git SHA/UUID 文件再调 `web_fetch` 零误报，读含 `sk-...`/私钥片段再外传触发拦截；(4) 外部 MCP 工具描述篡改后触发 `McpDrift` 复审，动态新增工具无多余报错 |

---

### 3.4 Wave 2：双仓协同内核升级（`NoHumanCode` 先合 → `codabot` 升级 `rev`）

| 任务编号 | 对应方案 | 触达文件清单 | 前置依赖 | 同步文档 | 验收与手工验证要点 |
| --- | --- | --- | --- | --- | --- |
| **`C2-1`**（`NoHumanCode`） | `SHARED-01`（内核侧） | `crates/protocol/src/embedded.rs`、`src/embedded/turn.rs` | `C0-3` | `NoHumanCode` 对应变更说明 | `cargo test` + `cargo check --no-default-features`；补齐并跑通单测：(1) 2 个 `is_parallel=true` 工具并发执行且耗时接近 `max` 而非 `sum`；(2) 中间夹 1 个 `is_parallel=false` 工具严格屏障等待；(3) 落盘顺序与 `calls` 原序一致；(4) 取消与致命错误时所有在途子任务收尾并写全 `ToolResult`；(5) 未知工具名自愈最多 2 次后终止 |
| **`W2-1`**（`codabot`） | `SHARED-01`（宿主侧） | `crates/codaKernel/Cargo.toml`、`Cargo.lock`、`crates/codaRuntime/src/driver/tools.rs`、`crates/codaRuntime/src/approval/mod.rs`、`crates/codaKernel/src/transport/{mod,stream,responses}.rs` | `C2-1` 合入并固定完整 SHA、`W1-3` | `crates/codaKernel/readme.md`、`docs/botMode.md` | (1) 确认 `crates/codaKernel/Cargo.toml` 中 `coda` 与 `coda-protocol` 两个依赖固定到**同一完整 SHA** 且更新根 `Cargo.lock`；(2) `cargo check --workspace --locked` + `cargo clippy --locked` + 独立 App / 禁用可选 feature 组合检查；(3) 临时副本实机验证：群聊主机并发调 2 个 `messageBot` 同步运行；并行工具触发多张授权卡时经串行锁依次弹窗；`Finish::Length` 保留已流式输出的文本并给出截断提示；离线供应商不支持 `thinking` 报 400 自动剥离重试 1 次 |

---

### 3.5 Wave 3：对齐 `plan/remoteDesktop`（RD1–RD3 路线，不阻塞 `dev`）

| 任务编号 | 对应方案 | 落点与时机 | 验收门禁 |
| --- | --- | --- | --- |
| **`W3-1`** | `CB-11` | 待 `plan/remoteDesktop` 合入 `dev` 或进入 RD1/RD2 评审时，将 4 条约束合入 `docs/remoteDesktopDesign.md` 与 `crates/codaRuntime/src/remoteDesktop/` | (1) `RemoteDesktopFeatureFlags` 具备显式 `confinementVersion` 能力分级，低等级 surface 拒收高风险输入；(2) RD2 评审明确单窗口 UIA/AX 增量 diff 与抓屏键鼠互补边界并对齐 `NoHumanCode/src/computer/windows.rs`；(3) 跨 `apps/relay` 控制通道带 Lease 心跳超时自动暂停；(4) 能力探测子进程与 MCP 连接统一 60s 窗 3 次重启熔断 |

---

## 4. 跨仓联调、编译同步与发布检查单

实施任意波次前与提交前，逐项核对以下硬性检查单：

1. **工作树隔离与清理（`AGENTS.md` §本地测试与桌面落地）**：
   - 实机运行验证一律使用仓库外临时 `git worktree add --detach` 副本与独立 `.tauriDev/` 数据目录，不动主工作树及已安装桌面应用；
   - 验证结束后清理本次测试写入的系统钥匙串条目、结束本次启动的整棵进程树（按 PID 核对）并执行 `git worktree remove --force && git worktree prune`。
2. **跨语言编译内嵌检查（`developerWhitepaper.md` §2.6）**：
   - 修改 `packages/bot/src/*.ts`：`bun run --filter '@coda/bot' typecheck` + `cargo check -p coda-plugin-host -p coda-runtime --locked`。
   - 确认不引入任何 `Bun.*`、`bun:*`、`@coda/file/bun` 或 `build.rs` 外部调用。
3. **跨平台与多构建档编译检查**：
   - 全量工作区：`cargo check --workspace --locked`、`cargo clippy --locked`、`bun run typecheck`。
   - 独立 App 裁剪特性：校验 `--no-default-features --features bot` 及不含 `harness` / `work` / `science` 的特性组合无未用导入或链接失败。
   - `NoHumanCode` 侧：`cargo test` 与 `cargo check --no-default-features` 双通过。
4. **分支与提交纪律**：
   - 日常实施合入 `dev`，绝不直接向 `main` 推送；`dev -> main` 仅经代码所有者审查合并，且开 PR 前核对根版本号。
   - 每次提交只包含一个任务包，标题采用 `type(scope): 摘要`，正文用中文写明行为变化、实际验证及已知限制（未在目标平台实测的项目一律如实标注为待验证）。
5. **公开仓库内容边界**：
   - 代码、注释、文档与提交说明严禁包含本机绝对路径、主机别名与 IP、凭据与密钥标识、生产数据与运行记录、合作方私有源码位置及自动化代理署名。
