# Coda Harness 外部 ACP 内核接入设计（Antigravity / `agy` 与多供应商框架）

> 本文所述本机守卫约束原始内核、终端与配置路由。经电脑逐台批准的交互会话使用[可信接力专用接口](./iosNativeDesign.md)，不直接访问上述路由。

> 状态：A1–A3 与 `A-D11`～`A-D14` 均已合入 `dev`，正式构建按本机 `agy` 探测结果默认开放（无预览开关）。已验证：macOS arm64 真实 `agy` 端到端闭环、Windows 双工程进程隔离与无残留停服、远程工具包注入与污点权限卡（macOS）；待验收：Windows / Linux 上的 `--process-per-session` 与浏览器子代理委派、`A-D12` / `A-D13` 与界面交互的双平台实机复验。
> 多供应商：同一组 `/api/harness/acp/*` 路由经 `KernelHub` 以 `?vendor=agy|dsh|codex` 区分（缺省 `agy`），每个供应商各自独立维护中枢、连接池、会话、设置与持久化文件（`agy` 用 `acp*.json`，`dsh` 用 `dsh*.json`，`codex` 用 `codexSettings.json` / `codexHiddenSessions.json`）。其中 `agy` 与 `dsh` 共用 `crates/codaHarness/src/acp/`（`dsh` 适配、模型路由插件与本机模型桥以 [`harnessDshDesign.md`](./harnessDshDesign.md) 为准），本机 Codex CLI（`codex app-server --stdio`）由 `crates/codaHarness/src/codex/`（`CodexHub`）与 `crates/codaRuntime/src/modelBridge/codex.rs`（OpenAI Responses `/codex/v1/responses`）承载，详见 [`crates/codaHarness/readme.md`](../crates/codaHarness/readme.md) 与 [`crates/codaRuntime/readme.md`](../crates/codaRuntime/readme.md)；本文的 `agy` 合规红线 `C-1`～`C-6` 与「不接入模型代理」不变。
> 本机 Codex 的进程与模型通道、恢复顺序、性能边界及分期验收见[本机 Codex CLI 接入与会话性能优化](./harnessCodexDesign.md)。
> 权威边界：全仓通用红线服从 [`AGENTS.md`](../AGENTS.md)，客户端单 Rust 宿主、凭据隔离、锁语义与跨语言契约服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)，产品系列归属与双安装形态规则服从 [`docs/productFamily.md`](./productFamily.md) 第 1–6 节，前端视觉与交互服从 [`docs/designSystem.md`](./designSystem.md)，远程 VPS 与工作树镜像边界参考 [`docs/harnessRemoteDesign.md`](./harnessRemoteDesign.md)。本文档是 **Coda Harness 会话面板接入外部 ACP（Agent Client Protocol）内核** 的唯一设计文档：通用 ACP 客户端核心与官方 Antigravity CLI（`agy acp`）供应商写在这里，`dsh` 供应商见上。

---

桌面 Bot 复用 Rust 连接适配，独立执行边界见[单聊本地内核](./botLocalKernelsDesign.md)。本文的工程会话、权限预设与顶栏行为只适用于 Harness。

## 1. 产品定位与已定立项决策

### 1.1 目标场景与核心价值

Coda Harness 当前提供基于 `codacli` 进程内内核的三栏编程工作台（左栏多工程与历史会话、中栏对话舞台、右栏文件预览编辑 / Git Diff 与分支切换 / 工程记忆 / 远程 VPS 侧边栏）。

本立项允许桌面端 Coda Harness 用户在**不离开 Coda Harness 前端工作台、不破坏 `codacli` 既有能力**的前提下，于**会话面板顶栏**直接切换使用 `codacli` 或本机已安装的官方 Antigravity CLI（`agy acp`）：

1. **会话面板内双内核切换**：同一工程下，新对话草稿在顶栏一键切换 `Coda`（`codacli`）或 `Antigravity`（`agy`）；左栏统一聚合展示两类历史会话并以轻量徽章区分，点击即自动切入对应内核视图。
2. **完全走官方 `agy` 调用与原生工具链**：由 Rust 宿主以标准 **ACP v1（JSON-RPC 2.0 over `stdio`）** 驱动用户本机未修改的官方 `agy acp` 子进程，直接复用或触发官方账号登录流程，本机文件与终端使用 `agy` 原生工具与权限规则（`A-D9`）。
3. **合规优先、避免账号风险**：把 Google Antigravity 服务条款与官方 ACP 规范要求固化为 6 条不可突破的工程红线（`C-1`～`C-6`），从启动参数白名单、客户端身份声明、凭据零接触、禁止模型代理到严格本机单人守卫全链路防呆。
4. **复用三栏工作台**：中栏消息流、工具/Diff/终端卡片、权限授权卡与提问答复沿用 Coda 前端体验；右栏文件编辑、Git 变更检视与分支切换在 `agy` 回合结束后自动联动刷新。

### 1.2 关键决策

| 编号 | 议题 | 决定 | 落实章节 |
| --- | --- | --- | --- |
| `A-D1` | 适用范围与产品边界 | 仅限桌面端 **Coda Harness**（同时服务 Coda Bot 内置 Harness 模块与独立 `Coda Harness` App）；不进入 Coda Bot 主对话、Work、Science、Android 与线上 Web；不接入对外 `/mcp` | §2、§3、§5 |
| `A-D2` | Rust 分层与依赖策略 | 后端落在 `crates/codaHarness/src/acp/`（仅 `harness` Cargo feature 编译），分为「通用 ACP v1 客户端核心 + `agy` 官方供应商适配」两层；复用 workspace 既有 `tokio`、`serde_json` 与 `coda_core::supervisor`，不引入重型第三方 ACP SDK | §3、§4 |
| `A-D3` | 子进程托管与清理 | 托管本机官方 `agy acp` 子进程（支持可选 `--sandbox` 与按工程目录隔离连接池），统一纳入 `coda_core::supervisor` 跨平台进程组 / Windows Job Object，`Control::shutdownHarness()` 停服时确保无残留进程。按规范化工程目录隔离托管各自的 `agy acp` 子进程且启动 `cwd` 绑定为对应工程目录，避免单进程累积跨工程 Active Workspaces 或将宿主启动目录混入工作区与规则；无目录探测/认证/列举优先复用已有连接，必要时使用临时控制连接并在建立工程连接后自动退休；支持时启用 `--process-per-session`，同工程空闲会话 worker 超过 4 个时回收最久未访问的；连接级空闲超时尚未接入（§4.1） | §4.1 |
| `A-D4` | 会话级内核绑定与顶栏切换 | **单会话固定绑定单内核**（`codacli`、`acp:agy`、`acp:dsh`、`acp:codex`、`tui:claudeCode`、`tui:agy` 或 `tui:codex`）。**中栏顶栏 `stageTopBar` 右侧分支选择旁**常驻同高无边框滑块胶囊 `[ Coda 标志 \| Antigravity 标志 \| Claude Code 标志 \| Codex 标志 \| DeepSeek 标志 ]`（远程 TUI 段见 `harnessTermViewDesign.md` `TV-D10`，DeepSeek 由本机轻量探测决定，Codex 的本机和远程共用图标，探测到本机 CLI 或有已配置的远端主机时可见）：草稿态点击即时无损切换内核；已有历史会话点击另一侧直接以目标内核开启新对话，不混写各内核会话历史 | §6.1 |
| `A-D5` | 左栏会话列表合流 | 同一工程下合并展示 `codacli`（C3 v2 JSONL）、本机 `agy` / `dsh` / `codex` 与已连接远程主机 `tui:claudeCode` / `tui:agy` / `tui:codex` 的可读历史会话，以轻量内核徽章区分；置顶的在最前，其后进行中的在前，其余按最近活动倒序（一轮开始或结束即算活动，不等下次读取列表）；仅展示能读取到历史信息的会话，自动过滤无历史信息的空对话；外部 CLI 未安装或未登录时不影响既有功能 | §6.1 |
| `A-D6` | 探测与官方登录引导 | 切换至 `Antigravity` 时探测本机 `agy`（支持 `PATH` 自动探测与设置页指定绝对路径）并校验 `agy acp` 可用性；未登录收到 ACP `-32000` 时在会话面板直接展示官方登录引导卡，调用 ACP 官方认证方法（`oauth-personal` / `oauth-business` / `terminal-login`） | §2、§4.2、§6.2 |
| `A-D7` | 回环事件流复用 | 遵循 `crates/codaCore/src/gateway.rs` HTTP/1.1 边界（同 `harnessRemote` 的 `H-D11`），提供单条多路复用 NDJSON 事件流 `GET /api/harness/acp/events`（含空行心跳），承载所有 ACP 会话的流式输出、状态与待决交互 | §4.3、§5.1 |
| `A-D8` | 前端渲染复用与宿主契约 | 复用既有对话消息流、工具卡片与 `harnessToolMeta.ts` 的 Diff / 终端展示（现状：ACP 视图在 `packages/harness/src/acp/` 自行渲染，行样式与内置内核 Harness 视图同规格，§6.1 第 5 项）；`HarnessHost` 版本由 `5` 升至 `6`（同步 `crates/codaHarness` 的 `expectedHostVersion = 6`），经新增 `acp` 桥接通信，严守 `@coda/harness` 不导入 `apps/*` | §3.2、§6.3 |
| `A-D9` | 本机工具边界与隔离（「不桥接」部分由 `A-D11`、`A-D13`、`A-D14` 取代） | 本机文件与终端**使用 `agy` 原生工具与本机 Antigravity 权限规则**，Coda 只经 `mcpServers` 注入三类工具包，不桥接其他内部工具；工作区位于远端 VPS 镜像绑定且存在待审远端改动时，在顶栏镜像标签旁收为紧凑的「待审 N」警告胶囊，点击弹出说明并提供直达审阅入口（`agy` 独立执行，不受 Coda `SyncGate` 拦截）；`agy` 回合结束后自动刷新右栏 Git Diff | §5.2、§6.2 |
| `A-D11` | 注入 Harness 远程工具包（2026-12-06 追加，取代 `A-D9` 的「不桥接」） | 设置项 `remoteToolkit`（默认开启）打开时，`session/new` 与 `session/load` 的 ACP 公开字段 `mcpServers` 注入一条 stdio 条目 `coda-remote`：Coda 自身可执行文件的 `--coda-mcp-stdio` 桥，带一枚随会话签发的 `coda_hrt_` 授权令牌（经子进程环境变量交付，不落盘）连回本机 `/mcp`，只开放远程 VPS 工具包（终端、文件、端口、Git、同步）。会话关闭、载入失败、重新载入与断开（含 `agy` 进程意外退出）时吊销令牌；开关只影响之后新建或载入的会话，切换开关不重启 `agy`、不动已打开的会话；需主人授权的操作只在 Coda Harness 页面弹卡，`agy` 自己的确认不算数；本会话一旦读过远端不可信内容，`agy` 的权限卡标出提示并去掉「总是允许」类选项。其余本机工具仍按 `A-D9` 使用 `agy` 原生能力。设计见 [`harnessRemoteToolkitDesign.md`](./harnessRemoteToolkitDesign.md) `T-D9`、`T-D10` | §5.2 |
| `A-D13` | 注入 Coda for Work 协作空间工具包（2026-12-07 追加） | 设置项 `workspaceToolkit`（默认开启）打开且本机已下载 Work 时，`mcpServers` 另注入一条 stdio 条目 `coda-workspace`（同一 `--coda-mcp-stdio` 桥，随会话签发的 `coda_wst_` 授权令牌经子进程环境变量交付），开放协作空间工具包（全部可授权子集、全部空间、本机目录为会话工作目录）；`McpInjector::issue` 按 `InjectOptions { remoteToolkit, workspaceToolkit, browserToolkit }` 组合签发、返回多条条目，运行时的 `CombinedInjector` 以组合 ID 统一吊销与查询污点。删除、覆盖恢复、公开分享、开放调研、CSV 导入与本机文件上传由执行器弹卡，进入 Coda 桌面的协作空间外部授权收件箱；读过调研样本、附件或待审提案后同样标出污点并去掉「总是允许」。开关语义同 `A-D11`（「+」菜单「协作空间工具包」）。设计见 [`workWorkspaceToolkitDesign.md`](./workWorkspaceToolkitDesign.md) §6 | §5.2 |
| `A-D14` | 注入 Coda 受控浏览器工具包（2026-12-10 追加） | 设置项 `browserToolkit`（默认开启）打开、运行于桌面端且内置 `browser` 工具未被禁用或卸载时，`mcpServers` 另注入一条 stdio 条目 `coda-browser`（同一 `--coda-mcp-stdio` 桥，随会话签发内存态 `coda_brt_` 授权令牌经环境变量 `CODA_BROWSER_TOKEN` 交付），复用宿主 `NativeBrowserBridge` 与 `builtinTools::browser` 参数校验/结果规范化，开放单一 `browser` 工具。当 `agy` 声明支持 `_meta.antigravity.systemPrompt.append` 时，建/载会话附带静态无动态变量的提示片段（配合 `BrowserMcpSource` 的 MCP 说明）引导主模型通过 `invoke_subagent(..., Model="flash")` 将网页浏览委派给轻量浏览器子代理（实测运行于 `gemini-4-hydrogen-*` 并直接继承 `coda-browser`，带防递归护栏，零动态内容不破坏主会话前缀缓存）。会话关闭、重载、断连或停服吊销授权时自动关闭该会话打开的受控浏览器进程；除纯 `close` 外每次调用均标记会话污点（B1 网页内容即污点），使 `agy` 后续本机工具权限卡带 `tainted` 提示并去除「总是允许」；同时经 `BrowserActivitySink` 将活跃 `browserSessionId` 回传 `AcpHub` 并经 `acp.session.updated` 广播，使子代理间接调用浏览器时前端同样能于助手消息内嵌套实时浏览器预览小窗、点击在 Harness 右侧边栏动态新增并切至「浏览器」栏（零重复流共享帧同步）。开关语义同 `A-D11`（「+」菜单「受控浏览器工具包」） | §5.2 |
| `A-D12` | 权限菜单与模式记忆（2026-12-07 追加） | 输入浮岛的盾牌按钮是 `agy` 的完整权限菜单：上半部是会话模式，按 `agy` 实际提供的选项列出（官方 CLI 文档列出 `default`、`accept-edits`、`auto`（需终端沙盒与个人账号）、`plan`；`agy` 只给旧版 ACP `modes` 时由后端合成为模式配置项，切换走 `session/set_mode`），下半部是两项进程参数：终端沙盒（`--sandbox`）与**完全访问**（`--dangerously-skip-permissions`，所有工具调用直接放行、系统黑名单命令仍会拦下）。主人选定的模式存入 `acpSettings.json` 的 `mode`，之后新建与载入的会话若当前模式不同且提供该模式就切过去（修复切页回来被 `agy` 默认值覆盖）；名字像跳过审批的模式不记。两项进程参数存为 `sandbox` / `fullAccess`（都默认关闭），切换需确认并重启 `agy`，之后正在看的会话重新载入（空草稿换新会话）。完全访问的确认框如实说明：不再弹授权卡、读过远端内容后的提醒失效、官方建议只在沙盒或可丢弃环境使用；远程工具包需主人授权的操作仍走 Coda 授权卡（`T-D3`）。开启后盾牌换为 `warningIcon` 色的盾牌关闭图标 | §2 `C-1`、`C-6`，§5.2，§6.1 |
| `A-D10` | 开放方式 | 不设预览开关，正式构建按本机 `agy` 探测结果开放入口 | §8 |

---

## 2. 官方合规红线与防封禁规范（硬性约束）

基于 Google Antigravity 服务条款（含 Clause 6 界定的第三方接口边界）与官方 ACP 文档（`https://antigravity.google/docs/ide/extensions/acp`），第三方前端以 ACP 包装**未修改**的官方 `agy` 运行时属于官方明确允许的集成方式；但提取凭据、改造成底层模型代理、伪造客户端身份或共享配额均属高危违规行为。

以下 6 条红线为本立项最高优先级硬性约束，任何阶段（A1–A3）代码审查一票否决：

| 编号 | 合规红线 | 官方边界依据 | 本仓库硬性工程落实 |
| --- | --- | --- | --- |
| `C-1` | **仅调用未修改官方 `agy` 与公开参数白名单** | 仅允许调用未修改的官方运行程序与公开接口 | 只启动用户自行安装、或经主人确认由官方安装脚本装好的 `agy`（不打包、不 patch 二进制；更新只用 `agy update`，见[本机内核管理](./harnessKernelManagerDesign.md)）；会话参数严格白名单：`acp`、`usage`、`--json`、`--add-dir`、`--agent`、`--sandbox`、`--process-per-session`、`--log-file`、`--disable-telemetry`、`--login`，以及只在主人明确开启「完全访问」并确认后才附加的 `--dangerously-skip-permissions`（`A-D12`）。源码硬性禁止传入内部/调试旗标（如 `--cloud_code_endpoint`、`--use_stubby_auth`、`--is_google3_workspace`、`--override_user_agent_name`、`--worker`） |
| `C-2` | **如实申报 `clientInfo`，绝不伪装白名单 IDE** | ACP `initialize` 握手的 `clientInfo` 为标准协议自报字段，**无需向 Google 申请或注册审核**；官方仅对白名单 IDE（Zed、JetBrains、Android Studio、Xcode）开放第三方模型，所有合法 ACP 客户端均可用账号下的 Gemini 模型 | `initialize` 固定如实发送 `{"name": "Coda Harness", "version": "<codaVersion>"}`；**严禁**冒充白名单 IDE 名称或改写 User-Agent 试图解锁第三方模型；前端模型选择器如实展示 `agy acp` 返回的模型清单并简明提示来源 |
| `C-3` | **凭据零接触、零提取、零代管** | 严禁读取、抓取或复制 Antigravity OAuth Token 供外部程序使用 | Coda Rust 宿主**绝不读取** `~/.gemini/` 或 `~/.gemini/antigravity-cli/` 下的任何认证文件或令牌，也不将其写入 `coda_core::credentials::Vault`；认证全程委派 `agy`，仅在收到 `-32000` 时调用官方 ACP 认证方法（`oauth-personal`、`oauth-business`、`terminal-login`）由用户在浏览器或终端完成登录；不在 `settings.json` 存储 `GEMINI_API_KEY` |
| `C-4` | **绝不把 `agy` 用作底层模型代理** | 严禁绕过官方 Agent 回路将运行时改造成 raw model proxy | `agy` 在 Coda 中始终作为**完整官方 Agent** 运行（保留其自身提示词、工具循环与会话）；**严禁接入** `coda_core::offlineProviders` / `modelProxy`；不向 `codacli`、Coda Bot 定时/后台任务、群聊连接器、Science 圆桌或对外 `/mcp` 暴露 |
| `C-5` | **严格本机单人使用，禁止池化与共享** | 严禁多人共享、转售或跨端池化个人订阅配额 | `/api/harness/acp/*` 全部路由（含 GET 与事件流）登记入 `relayLocalOnly`、`pairedLocalOnly` 并过 `guard::strictLocal`，仅本机桌面主人可用；不做多账号轮换、不做无人值守批量高频请求，遇限流/配额错误原样展示给用户，不做激进自动重试 |
| `C-6` | **权限审批与沙盒透明可控** | 尊重用户本机 Antigravity 权限规则，不静默放行高危操作 | 默认**绝不**传 `--dangerously-skip-permissions`：只有主人在权限菜单里亲手打开「完全访问」、读完风险说明并确认后才附加（`fullAccess` 默认 `false`，Coda 从不自动开启，也不随模式记忆带到别处，`A-D12`）；未开启时 `agy` 发起 `session/request_permission` 必在前端弹授权卡由真人点击 Allow / Deny；权限菜单提供可选 `--sandbox` 开关，并在面板如实展示当前 `agy` 路径与启动参数 |

---

## 3. 总体架构与模块边界

### 3.1 总体架构图

```mermaid
flowchart TB
  subgraph fe["前端 @coda/harness 与宿主对话组件"]
    rail["左栏 harnessLeftRail: 工程与多内核历史会话"]
    topbar["中栏顶栏 stageTopBar: 内核切换胶囊"]
    stage["对话舞台: codacli 视图 或 ACP 视图"]
    inspector["右栏检视器: 文件编辑 · Git Diff · 记忆 · 远程侧栏"]
  end

  subgraph rt["crates/codaRuntime (harness feature)"]
    agentApi["/api/agent/* (codacli)"]
    acpApi["/api/harness/acp/*?vendor= (strictLocal 严格本机守卫)"]
    acpStream["单条多路复用流 GET /api/harness/acp/events"]
  end

  subgraph hc["crates/codaHarness/src/acp/"]
    hub["hub.rs AcpHub（每供应商一个）: 按工程隔离连接池 · 会话表 · 权限/提问回执"]
    mapper["mapper.rs: ACP session/update 映射为前端事件"]
    client["protocol.rs: ACP v1 JSON-RPC 2.0 over stdio"]
    launcher["vendor.rs / agy.rs: 路径探测 · 版本校验 · 公开参数白名单"]
  end

  subgraph core["crates/codaCore"]
    sup["supervisor: 跨平台进程组 / Windows Job Object"]
    gw["gateway: 唯一回环 HTTP/1.1 入口"]
  end

  subgraph ext["本机官方运行时 (未修改)"]
    agy["agy acp 子进程 (官方 OAuth · Gemini 模型 · 原生工具)"]
  end

  fe --> gw
  gw --> agentApi
  gw --> acpApi
  gw --> acpStream
  acpApi --> hub
  acpStream --> hub
  hub --> mapper
  hub --> client
  hub --> launcher
  launcher --> sup
  client <-->|"JSON-RPC 2.0 stdin/stdout"| agy
```

### 3.2 代码归属与跨包边界

| 归属位置 | 路径 | 职责与边界 |
| --- | --- | --- |
| 共享契约 | `packages/contracts/src/harnessAcp.ts` | `/api/harness/acp/*` 请求/响应、事件流帧、状态与会话列表的唯一 TS 契约 |
| Rust ACP 引擎 | `crates/codaHarness/src/acp/` | 仅随 `harness` feature 编译；实现 ACP v1 传输、供应商接口与 `agy` 探测及合规启动器、`AcpHub` 与事件映射；不依赖 `coda-runtime`，不读取任何 Antigravity 凭据文件 |
| 宿主路由与守卫 | `crates/codaRuntime/src/routes/harnessAcp/`、`routes/guard.rs` | 登记 `/api/harness/acp` 至 `relayLocalOnly` 与 `pairedLocalOnly`，复用 `guard::strictLocal` 与 `validateCodingDirectory`；由 [Kernels](../crates/codaRuntime/src/routes/harnessAcp/kernels.rs) 按供应商惰性创建中枢，复用当前宿主的模型桥，停服随 `Control::shutdownHarness()` 统一清理 |
| 宿主前端桥接 | `apps/desktop/web/src/lib/harness.ts` | 实现 `HarnessHost.acp`（`request` / `stream`），并注入 `thinkingSlider` 与 `modelIcon` 供 ACP 输入浮岛复用；不改动 `/api/agent`（`codacli`）核心路径 |
| Harness 前端模块 | `packages/harness/src/acp/`、`harnessPage.vue`、`leftRail/harnessLeftRail.vue`、`host.ts` | `HarnessHost` v6；按供应商维护 ACP 前端会话状态与事件流（`acpSession.ts`）、顶栏内核切换胶囊、左栏多内核会话合流、登录/安装引导卡与右栏刷新联动；会话视图 `acpConversation.vue` 以公共行组件 `src/rows/`（`messageRows.vue`、`messageRow.vue`、`toolStep.vue`、`toolMeta.ts`、`rowStyle.scss`，与远程 TUI 内核共用）渲染思考、工具调用、Diff 与终端块，授权卡与提问卡在包内实现 |

---

## 4. ACP v1 协议接线、子进程托管与事件映射

### 4.1 `crates/codaHarness/src/acp/` 文件布局（全部小驼峰）

- `mod.rs`：公开 `AcpHub`、`AcpError` 与注入接口 `McpInjector` / `InjectedServer`。
- `vendor.rs`：供应商接口 `AcpVendor`（探测、启动描述 `LaunchSpec`、能力声明 `VendorFeatures`、设置路径、需重启的设置项与额度查询）与 `AcpVendorId`（`agy` / `dsh`）；中枢里所有供应商专属行为都经它判断，不支持的操作返回 `404 ACP_UNSUPPORTED`。`dsh` 专属文件（`dsh.rs`、`dshHost.rs`、`dshRouter.rs`、`dshLog.rs`、`live.rs`）见 [`harnessDshDesign.md`](./harnessDshDesign.md) §3。
- `api.rs`：HTTP DTO 与事件流帧序列化结构，与 `packages/contracts/src/harnessAcp.ts` 逐字段对齐。
- `agy.rs`：
  - 探测顺序：`acpSettings.json` 里用户指定的绝对路径 `agyPath` → 系统 `PATH`（补上平台常见安装目录：macOS 常见包管理器路径、Windows 常见用户安装目录），不硬编码特定机器路径。
  - 顶栏和建连探测重新定位可执行文件，通过 `agy --version` 与 `agy acp --help` 校验版本和能力。路径和修改时间相同的成功结果复用 15 秒，失败不缓存，无法读取修改时间时每次实测。
  - 列表按登记目录优先、CLI 上报目录次之的顺序筛选，单次请求复用目录匹配结果。打开已知的 `agy` 会话时在启动工程进程前核对目录。仅向页面返回详情时复制可见历史，后台重连不构造完整详情。
  - 严格按 `C-1` 参数白名单构造参数数组（绝不拼 shell 字符串）；现附 `acp`、工作区连接在 `agy acp --help` 探测支持时附 `--process-per-session`（`control` 连接保持单进程）、可选 `--sandbox` 与经主人确认的 `--dangerously-skip-permissions`（`A-D12`）。
- `inject.rs`：工具包注入接口（`McpInjector`、`InjectedServer`、`BrowserActivitySink`，`A-D11` / `A-D13` / `A-D14`），由 `coda-runtime` 实现，本 crate 不反向依赖。
- `protocol.rs`：
  - 实现 ACP v1（`protocolVersion: 1`）JSON-RPC 2.0 换行分帧读写。
  - `stdout` 仅解析 JSON-RPC 消息；`stderr` 单独按行采集进有界环形缓冲用于诊断展示，不污染协议流。
  - 对本端请求的回复与通知、反向请求走同一条入站通道，按到达顺序交给等待方：等待方拿到回复时，它之前的通知（回合的最后几段增量、`session/load` 回放的历史）都已处理完，不会被当成回合外的输出或回放结束后的实时增量；`request()` 在 `pending` 互斥锁内原子校验连接关闭态并配 `Drop` 守卫清理发送失败、超时与取消请求，防止连接关闭竞态导致请求挂死。
  - 支持双向请求：
    - Client → Agent：`initialize`、`authenticate`、`auth/logout`、`session/new`、`session/load`、`session/resume`、`session/list`、`session/fork`、`session/close`、`session/set_config_option`（旧版 `modes` 时为 `session/set_mode`）、`session/prompt`、`session/cancel`。
    - Agent → Client 反向请求：`session/request_permission`（权限审批）与提问答复（ACP elicitation 表单，`elicitation/create`），在收到前端响应前阻塞该反向请求而不阻塞主读循环。
    - 提问能力：`initialize` 的 `clientCapabilities` 只声明 `elicitation.form`（ACP 规定缺省即不支持）。不声明时 `agy` 的 ask_question 会把问题写成「[1] (Recommended) …」编号文本并结束回合；声明后改发表单：每题一个属性 `qN`（单选 `oneOf: [{ const, title }]`，多选 `type: array` + `items.anyOf`），配一个可选自由回答 `qN_other`，推荐项标题以「(Recommended)」开头，带 `sessionId` 与 `toolCallId`。回答为 `{ action: "accept", content }`，`content` 用表单自己的键与 `const` 值，跳过为 `decline`。其他模式（如 `url`）回 `-32602`；没有 `sessionId` 的请求级提问页面无处显示，直接回 `cancel`。
- `process.rs`：
  - 借助 `coda_core::supervisor::processGroup` 创建受管子进程，纳入跨平台进程组（macOS / Linux）与 Windows Job Object（Windows x64），避免 App 异常退出遗留僵尸 `agy` 进程；`shutdown` 关闭 `stdin` 后留出约 2 秒优雅退出宽限再无条件终止进程组 / Job Object 并回收工作线程。
- `hub.rs`：
  - `AcpHub` 作为应用级常驻中枢，按规范化工程目录隔离托管 `agy acp` 连接池（每工程目录一个受管进程、启动 `cwd` 绑定为该工程目录，支持时启用公开参数 `--process-per-session` 让每条会话隔离持有各自的 `mcpServers` stdio 实例，彻底消除同工程并发会话因令牌不同触发的 `coda-browser_<8hex>` 重命名冲突与多余 stdio 子进程堆积；`status` / `authenticate` / `listSessions` 优先复用活跃工程连接，仅在无活跃工程连接或需要单进程轻量探测时使用控制连接，且在工程连接就绪且无在途借用后退休该控制连接）；支持同工作区空闲会话有界回收（`maxWarmSessionsPerWorkspace = 4`，释放多余空闲 worker 与工具包授权但保留内存 `messages`）；`spawnConnected` 在 `initialize` 完成前由 `Drop` 守卫负责清理覆盖层、释放模型桥登记并异步关闭子进程；进程参数变化或停服 `disconnectAll` 与单条连接意外退出时均以 `ACP_EXITED` 结束进行中回合、撤回未定稿实时预览、撤下待决卡片并吊销注入授权（单连接退出不影响其他工程的活跃会话）；按 `sessionId` 串行化会话载入与关闭，且 `handleSessionUpdate` 不为未知或已关闭会话新建状态；管理会话状态、活跃回合、待决权限/提问挂起表、以及面向 `GET /api/harness/acp/events` 的广播通道。消息时间取 ACP 事件里的 `timestamp` / `createdAt` / `_meta` 时间戳，实时回合缺失时用当前时间，回放缺失时记 0、不伪造；`agy` 回放缺时间时只读本机非凭据 `brain/<sessionId>/.system_generated/logs/transcript.jsonl` 的轮次时间补齐（严格校验 `sessionId`，不触碰凭据）。提示缓存边界说明：同会话跨步/跨轮与 `session/load` 重载的前缀缓存由 `agy` 与上游模型后端自动命中（实测命中率 90%–99%），而全新会话首步（Step-0）跨会话缓存复用取决于上游服务策略，遵循 `C-1`–`C-3` 不在客户端做非公开干预。
  - 载入或续接前绑定接收通知的连接，回放期间也核对连接身份。启动回合与断连收尾在同一顺序下变更状态并发出事件，排序锁外处理磁盘访问、授权吊销和网络等待。
- [单会话状态](../crates/codaHarness/src/acp/hub/session.rs) 将消息、实时片段、工具、计划和配置投影到会话。追加输入共享本轮首条消息的标识和在途计数，旧回执不能结算新回合。
- `mapper.rs`：
  - 解析 ACP 载荷中的文本、思考、工具调用、文件 Diff、Slash Commands、模型和会话模式等字段，供单会话状态生成统一前端事件。
  - 对 `agy` 工具调用与原生 Diff 载荷做标准化映射，供前端 `rows/toolMeta.ts` 渲染 Diff 与终端块；未识别工具名走通用参数/输出兜底，对协议新增未知字段宽容忽略。

### 4.2 认证流程（严守 `C-3`）

```mermaid
sequenceDiagram
  participant UI as Harness 前端
  participant Hub as AcpHub (Rust)
  participant Agy as agy acp (本机官方进程)

  UI->>Hub: GET /api/harness/acp/status
  Hub->>Agy: initialize (clientInfo: Coda Harness)
  Agy-->>Hub: capabilities + authMethods
  Hub->>Agy: session/list (探测登录态)
  alt 已存在本机缓存登录态
    Agy-->>Hub: sessions
    Hub-->>UI: status = ready
  else 未登录
    Agy-->>Hub: JSON-RPC Error -32000 (Authentication required)
    Hub-->>UI: status = authRequired + authMethods
    UI->>Hub: POST /api/harness/acp/auth (methodId: oauth-personal / oauth-business / terminal-login)
    Hub->>Agy: authenticate (methodId)
    Note over Agy: 由 agy 官方拉起浏览器 OAuth 或输出终端校验流程
    Agy-->>Hub: authenticate OK
    Hub-->>UI: status = ready (推送 acp.status 事件)
  end
```

### 4.3 多路复用事件流（`A-D7`）

- 保持 `coda_core::gateway` 仅 HTTP/1.1 且禁止 HTTP Upgrade 的边界，每页仅建立一条 `GET /api/harness/acp/events` 持久 NDJSON 流（由 `crates/codaRuntime/src/events` 的 `events::pipe` + `StreamKind::Persistent` 承接，空行心跳，连接关闭即取消订阅）。
- 事件帧按 `type` 区分、字段平铺（`AcpStreamEvent`），首帧 `hello` 返回 `streamId`，其余涵盖：
  - `acp.status`：实例探测/连接/登录/退出状态变化
  - `acp.session.updated`：标题、配置选项（模型、思考档位、会话模式）、Slash Commands、活跃 `browserSessionId`、运行态与用量变化
  - `acp.turn.start` / `acp.turn.text` / `acp.turn.thinking` / `acp.turn.tool` / `acp.turn.done` / `acp.turn.error`：与 Coda 对话流对齐的回合增量。发送消息时可带一次性 `promptId`（UUID），开始帧在原会话回传此标识。若 HTTP 响应超时但已收到对应的开始帧，前端不再把同一消息放回草稿或待发队列。该标识不落盘，不参与授权。
  - `acp.turn.toolOutput`（目前只有 `codex` 发）：命令执行中的输出增量，带 `toolCallId`、`offset`（这段之前的输出总长，UTF-16 单位）与 `delta`。前端按帧合并后，以工具的 `outputLength`（缺省为 `output` 长度）核对：已有的部分跳过，中间有缺口或找不到该工具时重新载入会话；载入途中收到的增量在快照落地后按同样规则补上。`codex` 单个工具输出超过 256 KiB 时，后端只留开头 32 KiB 与结尾 96 KiB 并注明省略了多少字符，改发完整的 `acp.turn.tool` 让前端整体替换。`agy` 与 `dsh` 按协议每次给出整份内容，仍只发 `acp.turn.tool`。
  - `acp.permission.requested` / `acp.permission.resolved`：待审批工具请求与结算状态
  - `acp.elicit.requested` / `acp.elicit.resolved`：提问答复表单与结算状态
- **后台运行态**（`background`，随 `acp.session.updated`、会话快照与列表摘要下发）：`agy` 1.5.15 起只要还有非守护的后台命令（`run_command` 超过 `WaitMsBeforeAsync` 转入后台）、子智能体或定时任务，就让 `session/prompt` 一直挂着，回合照常显示运行中；更早的版本在命令还在跑时就以 `end_turn` 结束回合，命令跑完后自己醒来接着输出（正文、思考、工具调用、授权或提问卡片），这段输出不经任何 `session/prompt`，也没有开始与结束信号。为此 `AcpHub` 在没有进行中的回合时，满足任一条件即标为后台运行：
  - 有实时收到、状态仍是 `pending` / `in_progress` 的非守护命令（`kind: "execute"` 或工具名 `run_command`，`rawInput.IsDaemon` 不为 `true`；开发服务器等守护命令本就常驻，不算，除非带了唤醒计时 `NotificationTimeoutSeconds`）；
  - `agy` 正在回合外输出或发卡片：最后一次输出后安静满 15 秒、且该会话没有待处理卡片才算说完（主人答卡后重新计时）。没有空闲信号是 ACP v1 的限制，有了再改用信号。
  - 回合以取消或出错结束、主人在后台运行时点停止（照样发 `session/cancel`，`agy` 收到会结束它的命令）、`agy` 断开或重启、会话重新载入时清掉。新回合开始时后台运行态让位给运行中，回合结束后按仍在跑的命令重新判断。
  - 工具调用的更新按 `toolCallId` 在整段会话里找（后端快照与页面缓存相同）：后台命令在主人发了新消息之后才跑完时，更新落回原先那一行，不在新消息里重复出现。
- 每条流在 `AcpHub` 里最多排队 4096 行。页面读得慢（切换工程、渲染长对话的一两秒里流式增量很密）把队列排满时，后端摘掉这条流而不是悄悄丢帧（丢了 `acp.turn.done` 会话会一直停在运行中，丢了增量会缺字）：页面读完已排队的行后流结束、自动重连，`hello` 计数加一，断开期间仍在运行的会话立即经 `sessions/open` 与后端对齐，其余本页缓存标为过期、打开时以后端快照为准。

---

## 5. 原生 HTTP 路由与安全边界

### 5.1 路由清单（`/api/harness/acp/*`）

全部路由接受可选查询参数 `vendor=agy|dsh`（缺省 `agy`，非法值 `400 ACP_VENDOR_INVALID`），归属 `coda_harness::isHarnessRoutePath` 前缀，统一走 `devicePolicy`（`relayLocalOnly` + `pairedLocalOnly`）与 `guard::strictLocal`（要求本机桌面主人，GET 与事件流同样适用；非空 JSON 正文限流，错误映射为 `{ code, data: { code }, message }`，不回显 serde 原始错误）：

| 方法与路径 | 说明 |
| --- | --- |
| `GET /api/harness/acp/status` | 探测内核安装路径与版本、返回当前连接态、认证态、可用认证方式与生效参数摘要 |
| `GET /api/harness/acp/usage` | 按需调用公开子命令 `agy usage --json` 返回当前官方账号各模型分组与时间窗剩余额度（不接触凭据，30 秒内存缓存，支持 `?force=1` 强制刷新） |
| `PATCH /api/harness/acp/settings` | 更新非机密设置（`agyPath`、`sandbox`、`remoteToolkit`、`workspaceToolkit`、`browserToolkit`、`fullAccess`）；进程参数变化时重启 `agy` |
| `POST /api/harness/acp/auth` | 触发官方 ACP 认证方法（`oauth-personal` / `oauth-business` / `terminal-login`） |
| `POST /api/harness/acp/logout` | 调用官方 ACP `auth/logout` 退出当前登录态（不接触本机凭据文件） |
| `POST /api/harness/acp/sessions/list` | 列出指定已校验 `directory` 下的 `agy` 历史会话 |
| `POST /api/harness/acp/sessions/create` | 在指定 `directory` 创建新 ACP 会话，返回 `sessionId`、模型与思考档位选项、Slash Commands |
| `POST /api/harness/acp/sessions/open` | 载入（`load`）或恢复（`resume`）既有 ACP 会话 |
| `POST /api/harness/acp/sessions/close` | 关闭并释放指定 ACP 会话 |
| `POST /api/harness/acp/sessions/:id/fork` | 调用官方 ACP `session/fork` 从当前会话分叉出新会话（需 `capabilities.fork`） |
| `POST /api/harness/acp/sessions/:id/codex` | 仅 `vendor=codex`，本机对话操作和目标见[本机 Codex 设计](./harnessCodexDesign.md#23-本机-codex-功能覆盖) |
| `POST /api/harness/acp/sessions/:id/config` | 切换该会话的配置项（Model、Thinking Level 或会话模式） |
| `POST /api/harness/acp/sessions/:id/prompt` | 发送用户输入（文本、图片、音频或工作区文件引用，支持 PDF/音视频/图片等二进制附件经 `resource.blob` 传递）；回合运行中发送自动走 ACP Steering |
| `POST /api/harness/acp/sessions/:id/cancel` | 中止正在运行的回合及所有待决权限/提问请求 |
| `POST /api/harness/acp/sessions/:id/permission` | 提交用户对指定 `requestId` 的 Allow / Deny 决定 |
| `POST /api/harness/acp/sessions/:id/elicit` | 提交用户对指定提问答复表单的回答或取消 |
| `POST /api/harness/acp/sessions/:id/models/refresh` | `dsh` 与 `codex` 重算该会话可用的模型目录；`agy` 返回 `404 ACP_UNSUPPORTED` |
| `GET /api/harness/acp/events` | 单条多路复用 NDJSON 事件流 |

### 5.2 安全边界与既有功能协同

1. **与 `harnessRemote` 镜像信任门（`SyncGate`）协同**：
   - 若当前打开的本地工作区对应一个远端 VPS 镜像绑定且存在未审的远端可执行配置 / Agent 指令文件改动，处于本机 `Antigravity`（`acp:agy`）内核时在顶栏镜像标签旁展示紧凑的「待审 N」警告胶囊（不常驻占据对话区横条高度；窄顶栏收为图标加计数），点击弹出说明弹层告知 `agy` 在独立子进程中执行本地命令并读取工作区指令、不受 Coda `SyncGate` 拦截，并提供「前往审阅」直达同步详情待审页（未开 `--sandbox` 时同时提示可开启终端沙盒）。
2. **远程 VPS 工具包注入（`A-D11`）**：
   - 会话创建与载入时由 `McpInjector`（运行时的 `CombinedInjector`，组合远程工具包、协作空间工具包与桌面受控浏览器工具包）按 `InjectOptions` 签发会话级授权并返回 `mcpServers` stdio 条目（最多三条：`coda-remote`、`coda-workspace`、`coda-browser`）；签发失败或设置关闭时照常建会话，只是不带对应工具。
   - 授权随会话结束：`session/close`、`session/new` 失败或未返回 `sessionId`、重新载入（旧令牌先吊销）、断开当前 `agy` 进程与 Harness 停服都会吊销；吊销后桥接进程的 `/mcp` 会话立即关闭。
   - 需主人授权的远程操作经远程事件流推到 Harness 页面的外部授权卡（没有打开中的 Harness 页面时直接拒绝，不挂起）；`agy` 自己的权限确认不能替代。
   - 本会话经工具包读过远端不可信内容（终端输出、远端文件、提交记录等）后，`agy` 发来的权限请求带 `tainted: true`，页面卡片标出提示，Coda 去掉 `allow_always` 类选项，只能逐次批准。
3. **文件修改与右栏同步**：
   - `agy` 独立使用原生文件与终端工具（`A-D9`），不走 Coda 的 `WriteQueue`；每个 `agy` 回合结束（`done` / `cancelled`）与后台运行态结束（§4.3）都触发 Harness 的 `turnSettled` 回调，自动刷新右栏 Git 状态与变更 Diff（已打开文本文件保存时已有 CAS `revision` 校验防止静默覆写）。
4. **非机密设置落盘**：
   - 全部 ACP 设置由 `AcpHub` 存在 Harness 数据目录的 `acpSettings.json`，不写 `settings.json`，只含非机密项：`agyPath`（默认空串，自动探测）、`sandbox`（默认 `false`）、远程工具包注入开关 `remoteToolkit`（默认 `true`，`A-D11`）、协作空间工具包注入开关 `workspaceToolkit`（默认 `true`，`A-D13`）、受控浏览器工具包注入开关 `browserToolkit`（默认 `true`，`A-D14`）、完全访问 `fullAccess`（默认 `false`）与记住的会话模式 `mode`（默认空串，沿用 `agy` 自己的默认，`A-D12`）。新草稿固定从 `Coda`（`codacli`）开始，没有可配置的默认内核。

---

## 6. 会话面板交互与前端宿主契约

### 6.1 会话面板内切换交互（`A-D4`、`A-D5`）

1. **中栏顶栏 `stageTopBar` 右侧（`packages/harness/src/harnessPage.vue`）**：
   - 在 Git 分支选择器旁常驻同等尺度（`26px` 高、无边框 `--uiFillSubtle` 胶囊）的内核切换控件（各段均使用图标，顺序见 [设计规范](./designSystem.md)；直接点选、不使用弹层，只有顶栏很窄时收成菜单，见 [切换条说明](./harnessTermViewDesign.md#61-顶栏内核切换条tv-d10)）；Antigravity 图标常驻顶栏，页面挂载时仅做轻量探测（`connect=0`）而不提前拉起本机常驻子进程（仅在切入内核、显式刷新/展开会话列表、新建或打开会话时按需建连），未安装本机 `agy` 时默认对应远程 `tui:agy`。处于 `acp:agy`（或远程 `tui:agy` / `tui:claudeCode`）时，内核切换条旁并列展示同高紧凑「账号额度」胶囊，点击展开弹层按需查询各模型分组与时间窗剩余比例及重置倒计时（不后台轮询、不落盘）。
   - **已安装但未登录提示**：检测到 `authState === "authRequired"` 时，滑块右侧 `Antigravity` 旁亮起琥珀提示点，中栏展示居中的官方账号登录引导卡（悬停内核名称可查看版本，一键触发官方 OAuth / 企业登录、终端 `agy --login` 后刷新状态与切回 Coda 入口）。
   - **新对话草稿态（尚未发送首条消息）**：点击滑块即时无损切换当前草稿使用的内核与底部模型选择器。左栏不为草稿加占位条目（由所在工程行显示为选中），再点新建对话回到同一份草稿；两种内核的输入框草稿都按「工程 + 会话」记在本次运行内，切换会话、工程、内核或离开 Harness 页面再回来都会填回。
   - **已有历史的会话**：滑块高亮当前会话所属内核；点击另一侧直接以目标内核开启新对话（原历史会话完整留在左栏），绝不将两套独立历史混写进同一会话。
   - **并发刷新与关闭**　目录当前请求负责提交列表、报告错误和结束加载。展开被普通刷新替代时，接手请求沿用展开范围。关闭成功后只让早于关闭的列表忽略该会话，撤销旧详情的写入与补载，保留用户随后发起的重开。载入期间回合状态按最后收到的开始或结束事件更新。
   - **打开会话（`acpSession.ts`）**：点击即切过去，本页缓存的会话（事件流一直在线、它的事件一条不落）直接显示，同时在后台经 `sessions/open` 让后端确认它已在 `agy` 里载入（同一 `agy` 进程内已载入的会话后端直接返回内存态，不再回放历史、不重复注入工具包，见 harnessRemoteToolkitDesign §6），期间不能发送；没有缓存时显示载入中。前端与后端均按会话串行载入（不让后端并发重放同一会话，避免覆盖工具包授权），只有最后一次选择决定显示哪个会话，失败时退回原先同工程的会话。点别的工程里的 `agy` 会话时与切换工程同时预取，不等 Coda 内核读完该工程的历史与最新对话。快照与事件流的竞态按载入途中收到的该会话事件纠正：途中回合结束了，快照可能停在运行中、缺结尾，改为已结束并立即再对齐；途中开始新回合、流式途中拍的快照或请求时事件流尚未连上，回合结束后再对齐一次。
   - **历史 Antigravity 会话加载说明**：仅在用户通过 Coda Harness 真实发出首条请求后才将 ACP 会话登记至 `<data>/harness/acpSessions.json` 并显示在左栏（单纯切换内核或空草稿不在左栏占坑）；`listSessions` 同时聚合本机 Coda Harness 登记过以及同工程 `cwd` 下由外部 `agy` 创建的会话（排除用户主动移除的 `<data>/harness/acpHiddenSessions.json`），支持可选 `limit`（左栏默认首屏传 `10`，并回传 `hasMore`；用户点击展开折叠后再探测其余会话），对尚未载入的候选会话优先以非凭据本地 `transcript.jsonl` 快检核实可读历史（避免在 `--process-per-session` 模式下为列列表频繁拉起 worker），快检未命中时再回退按 `updatedAt` 缓存的只读 `session/load`（`mcpServers: []`）+ `session/close` 探测（不写入活跃态、不向外广播），仅返回含可读历史或仍在运行/后台运行的会话，无历史信息的空对话或无法回放旧消息的外部会话自动隐藏。
   - **运行中指示（`acpConversation.vue` + `rows/harnessProgress.vue`）**：回合进行中、等待授权/回答或回合已结束但处于后台运行态（§4.3）时，不再在消息流末尾插入转圈提示行，改为在输入浮岛正上方显示与 Coda Bot 同款的像素风格状态进度行（复用宿主注入的 `pixelStatusIcon` 5 组 5×5 像素矩阵动画与左向右扫光短语，宽度 `440px ↔ 660px` 与位置自适应跟随下方输入浮岛，空闲时平滑收起）：按当前阶段展示「正在思考…」「正在读取文件…」「正在修改文件…」「正在运行命令…」「正在回复…」「正在后台执行…」「等你授权…」「等你回答…」（`update_focus` 缺省时自动回退提取实时思考摘要或当前活跃工具目标作为短语），长任务（≥ 3 步或 ≥ 15 秒）右侧附带步数与已耗时，并在右侧统一实时显示当前回合 TPS 速度（`tok/s`，工具执行间隙保留本轮最近速度，回合结束后随状态行收起）；后台运行态下输入浮岛光云同样满档、左栏同样标为运行中、末条消息按生成中渲染，`agy` 自己接着的输出照常流式显示。此时输入框为空时发送键变为「停止后台任务」（发 `session/cancel`）；直接发消息是普通新回合，不打断后台命令。重启 `agy`（终端沙盒、完全访问）前的确认同样提示后台任务会被中断。
   - **底部输入浮岛（`acpConversation.vue`，与 `ccConversation.vue` 共用 `rows/composerStyle.scss` 与 `rows/composerExpand.ts`）**：视觉与收起/展开交互与 Coda Harness `messageInput.vue`（`harnessSurface`）保持一致（440px 胶囊 ↔ 660px 卡片平滑展开、底部柔和呼吸辉光、左侧 `+` 功能下拉（含添加图片/音频、分叉当前会话 `session/fork`、退出 Antigravity 账号 `auth/logout`、`remoteToolkit` / `workspaceToolkit` / `browserToolkit` 开关及自定义 `agy` 路径）、按真实模型 ID 渲染品牌图标的模型弹层、圆形上下文窗口进度环与回合 Token/费用详情弹层、右侧复用 Coda 同款 `thinkingSlider` 思考滑块、权限盾牌按钮（会话模式 + 终端沙盒 + 完全访问，`A-D12`）与 30px 锚定发送/中止按钮簇）。`AcpHub` 在 `initialize` 建连提交、新事件流订阅及 `session/{new,load}` 刷新认证态/档位时实时推送 `acp.status`，并保留 `session/new` / `session/fork` 期间早到的 `config_option_update`、`current_mode_update`、命令与初始 `usage_update`，确保前端能力菜单与上下文进度环即时可见。
   - **原生任务清单与后台任务停靠卡（`acpPlanDock.vue`）**：兼容 `agy` 通过 `update_steps` 工具下发的原生任务清单以及标准 ACP `plan` / `plan_update` / `plan_removed` 事件（并兜底从会话消息里的 `update_steps` 调用还原，防止快照或标题形态差异漏显），停靠在输入浮岛上方（`440px ↔ 660px` 随输入浮岛同步宽度），与远程 TUI 共用一行胶囊（`rows/taskDock.vue`）：任务清单显示分段进度、完成数与当前步骤，点开看全部步骤，做完后收成一枚勾；子代理（`invoke_subagent`、`codex` 的 `spawnAgent`）、`schedule`、`run_workflow` 与后台命令里进行中的至多露出 2 个，其余收成带数量的一枚，点开在弹窗里看结果、指令、命令与输出。命令只收后台与守护的，前台命令不进这一行：`agy` 看 `IsDaemon` 参数与输出里的转后台说明；`codex` 的命令条目没有后台标记，与 `agy` 只保持「执行中」的情形一样，按「命令没结束而模型已接着输出正文或回合已结束」判断。`dsh` 没有计划能力，不显示这一行：子代理看消息流里的小块，后台任务看 `job_*` 行。`update_focus` 工具的阶段短语优先驱动进度行；非正常 `stopReason`（如 `max_tokens`、`max_turn_requests`、`refusal`）在消息区底部给出清晰提示。
2. **左栏工程与会话列表（`packages/harness/src/leftRail/harnessLeftRail.vue`）**：
   - 同一工程折叠组下合并展示 `codacli`、`acp:agy`、`acp:dsh` 与远程 TUI 会话，每条会话标题旁或尾部呈现轻量内核标识；支持 `Cmd/Ctrl+K` 全局搜索。
   - `agy` 未安装或未登录时，左栏无缝退化为现有纯 `codacli` 会话列表，零错误弹窗干扰。
3. **输入浮岛与选项联动**：
   - 处于 `Antigravity` 会话时，底部模型与思考档位下拉绑定 ACP 返回的 Model（账号可用 Gemini 模型，底部附官方 ACP 范围提示）与 Thinking Level（`Low` / `Medium` / `High` / `Extra` / `Max`），并按工程目录记忆在 `localStorage`（`coda.harness.agy.model:<目录>`），新建会话自动回填上次选择。
   - 支持斜线命令候选项、图片粘贴与 `@` 文件引用传递给 ACP。输入 `@` 后按工程文件索引筛选，选中的文件在正文里留下 `@相对路径`，并作为 `file` 附件发送；从正文删掉引用时附件一并移除。
4. **原生权限授权卡与提问答复卡**：
   - 收到 `acp.permission.requested` 时在对应工具消息下方渲染 Allow / Deny 授权卡（展示拟执行命令或文件变更预览）；收到 `acp.elicit.requested` 时渲染提问卡（`acpQuestionCard.vue`，表单解析在 `acpElicitForm.ts`）。
   - 提问卡与授权卡同形：每题一组可点选的选项行（悬停 `fillDefault`，选中 `fillStrong` + 600 + 墨色对勾，推荐项去掉「(Recommended)」前缀改标「推荐」，多选题标「可多选」并按 `maxItems` 封顶，单选再点一次取消），配对的 `qN_other` 显示为选项下方的「其他回答（可选）」输入框；扁平表单里的字符串、数字、布尔字段同样可填。答了至少一题且必答题都有效才能提交；「跳过」回 `decline`。`agy` 的套话 message（「The agent has N questions.」）不重复显示，标题写「Antigravity 有 N 个问题」。答完后卡片收起，工具行显示为「提问 · 首个问题」，展开列出问题、选项与 `agy` 回传的回答。
   - 授权卡与内置内核的 `permissionCard` 同形：`fillSubtle` 底板、`md 16` 圆角、无描边；头部一行「需要你确认：工具名」，长标题（如整条命令）另起一行等宽换行显示；一张卡最多一个主按钮（第一个「允许」类选项）。
5. **会话内容显示（与内置内核统一，公共行组件 `rows/`）**：
   - 思考与工具调用共用一种行（`rows/rowStyle.scss`，与 `messageList.vue` / `toolMessage.vue` 的 Harness 视图同规格，视觉见设计规范 §11.11）：无底板、悬停才铺 `fillSubtle`，左侧图标位（运行中换成 §9.4 品牌色光点），工具名与目标摘要靠左，尾部是增删行数、耗时与展开箭头；成功不写「已完成」，只有等待确认与失败才标出。
   - 一条助手消息里连续的思考与工具调用合并成一个过程块（通知、待答提问、受控浏览器预览与生图占位卡把它切开），排成单列步骤（设计规范 §11.13）：运行中只露最近 3 行，结束后收成一行图标计数、增删行数与总用时，点开看全部，再点单步看详情；子代理在原位显示成小块，运行中写当前动作，结束后写结果首行。
   - 还没有结果的步骤与子代理按所在回合判断：回合进行中算在跑（中途追加的输入不另起回合），停止或出错的回合里算已中断、已停止，正常结束的回合里已启动的子代理算完成。`codex` 子代理的状态由后续 `wait`、`sendInput` 等调用带回，可能隔着几条消息，取整个会话里最后一次报告。
   - 展开后：运行命令为 `--uiTerminalBg` 终端块（命令 + 输出），改文件为只留改动附近上下文的 Diff 块，其余工具为参数与输出；思考显示「思考 · N 秒」（用时由前端实时收流时记下，回放的历史没有）。
   - 助手正文与展开的思考经宿主可选组件 `messageMarkdown` 渲染，与内置内核同一实现，正在生成的最后一段按流式渲染；同时支持 `agent_message_chunk` 与工具结果中的富媒体块（图片点击用 `imageEditor` 查看、音频内联播放）、资源链接、文件行号位置（`locationDetails`）与正文里的路径（怎么识别、打开与右键菜单见 [`harnessTermViewDesign.md`](./harnessTermViewDesign.md) §6.4）以及受控浏览器内嵌实时预览小窗。
   - 消息时间：与左栏一致的紧凑相对时间（`now` / `5m` / `2h` / `3d` …），放在气泡底部操作按钮前侧，悬停显示完整秒级时间；没有真实时间（§4.1）时不显示。
   - 气泡操作栏按内核能力裁剪：`acp:agy` 的用户消息与回复可复制，并可在最新一条回复经 `session/fork` 建对话分支（需 `capabilities.fork`）；`acp:dsh` 只有复制。

### 6.2 未安装 / 未登录引导态（`A-D6`）

- **未检测到 `agy`**：中栏呈现内嵌引导卡，说明需先在系统安装官方 Antigravity CLI，提供「手动指定 `agy` 路径」与「重新检测」按钮，随时可切回 `Coda` 内核继续工作。
- **已安装但连不上（三个本机内核共用）**：显式建连时进程启动或握手失败、连上后查不出登录状态、状态请求本身失败，或新建 / 打开会话时进程没能启动，中栏显示「无法连接 …」卡：原因、「重新检测」、「切回 Coda」；手填过可执行文件路径时可在卡里改。输入框收起，重新检测成功后补建草稿。已打开的会话里有内容时不换成整页卡片，只在输入框上方给出原因与「重新检测」，对话照常可读。首屏轻量探测（`connect=0`）不建连，不据此判失败；进程用着用着退出也不走这张卡，下次发送会重新建连。
- **未登录（`-32000`）**：中栏呈现官方登录卡，提供「使用 Google 登录」「Gemini Enterprise」「终端贴码登录（`terminal-login`）」按钮，直接触发对应 ACP `authenticate` 方法，成功后自动拉取模型选项与会话列表。

### 6.3 宿主契约升级（`HarnessHost` v6）

- `packages/harness/src/host.ts` 的 `harnessHostVersion` 由 `5` 升至 `6`，同步更新 `crates/codaHarness/src/lib.rs` 的 `expectedHostVersion = 6`。
- 在 `HarnessHost` 新增 `acp: HarnessAcpBridge`（`request`、`stream`）、可选 `browser: HarnessBrowserBridge` 以及可选宿主组件 `thinkingSlider`、`modelIcon`、`messageMarkdown`、`browserPane`、`browserPreview`（可选成员不改契约版本 `harnessHostVersion = 6`）；宿主实现集中在 `apps/desktop/web/src/lib/harness.ts`，保持 `packages/harness` 与 `apps/*` 零源码穿透。

---

## 7. 风险与防御清单

| 风险 | 潜在后果 | 防御手段 |
| --- | --- | --- |
| 触碰 Antigravity 服务条款 | Antigravity / Gemini CLI 权限受限 | 严格落实 `C-1`～`C-6`；A1–A3 每阶段审查清单必检：无内部旗标、如实申报 `clientInfo`、零凭据文件读取、零模型代理入口、全路由 `strictLocal` |
| 用户误以为缺少第三方模型是故障 | 误报 Bug 或诱导不当修改 | 在模型选择器底部明确提示官方 ACP 模型范围说明（Gemini 系列模型由官方 ACP 直接提供） |
| 上游 `agy` 更新新增 ACP 字段或事件 | 反序列化失败导致流中断 | `protocol.rs` / `mapper.rs` 对未知 JSON 字段和未知 `sessionUpdate` 类型宽容忽略；未识别工具名走通用卡片兜底；`agy` 的 `stderr` 收进有界缓冲供诊断 |
| `agy` 子进程异常僵死或 App 强退残留 | 后台残留进程与句柄占用 | 统一挂入 `coda_core::supervisor` 进程组 / Windows Job Object，握手与请求设超时、停服统一清扫 |
| 镜像工作区未审文件被 `agy` 直接运行 | 绕过 Coda `SyncGate` 信任门 | 检测到当前目录为存在待审改动的远端镜像绑定时，在顶栏镜像标签旁展示紧凑「待审 N」警告胶囊，点击弹出风险说明与「前往审阅」入口（未开 `--sandbox` 时同时提示终端沙盒） |

---

## 8. 阶段与验收状态

| 阶段 | 交付范围 | 状态 |
| --- | --- | --- |
| **A1：Rust ACP 引擎与合规后端** | `crates/codaHarness/src/acp/*`、`crates/codaRuntime/src/routes/harnessAcp/*`、守卫登记与停服清理；`--no-default-features`（不含 `harness`）与全特性均可编译 | 已合入；macOS 上以真实 `agy 1.5.0` 验证 `strictLocal` 403、状态与事件流、会话创建与配置、写文件授权与 Diff、`session/load` 回放、`session/list` 与停服零残留 |
| **A2：会话面板双内核切换 UI** | `packages/contracts/src/harnessAcp.ts`、`HarnessHost` v6、顶栏切换胶囊、引导卡、模型与思考档位、授权卡 / 提问卡、左栏合流、Diff / 终端卡片、右栏 Git 刷新 | 已合入并默认开放；界面实机点测待补 |
| **A3：交互补齐** | 回合中 Steering（同一回合的在途输入计数）、图片与工作区 `@` 文件、Slash Commands、镜像目录待审胶囊、`--sandbox` 与运行参数面板 | 已合入；macOS 界面点测与 Windows x64 专项（路径探测与 Job Object 清理）待实机复验 |
| **`A-D11`～`A-D14`、进程隔离与性能** | 远程 / 协作空间 / 受控浏览器工具包注入与污点；权限菜单与模式记忆；按工程目录隔离连接池、`--process-per-session` 与空闲 worker 回收、本地 `transcript.jsonl` 快检；浏览器 Flash 子代理委派与 `browserSessionId` 预览联动；按帧增量合批与分块缓存；`agy` 按工程模型记忆 | 已合入；Windows 双工程隔离已实测；默认忽略的真机测试 `realAgyIsolatesWorkspacesAcrossProjects` 与 `realAgyProcessPerSessionAndFlashBrowserDelegation`（`hub.rs`）记为在 macOS 通过；Windows / Linux 实机复验与 `A-D12` / `A-D13` 双平台完整复验待做 |

检验边界遵循 [`CONTRIBUTING.md`](../CONTRIBUTING.md)：以类型检查、编译检查与真机端到端验证为准。
