# Coda Harness 本机 Claude Code 内核立项设计（LC0–LC4）

> 状态（2026-12-09）：**规划中，未开始实现**。立项分支 `plan/localClaudeCode`。本文接续 [`harnessTermViewDesign.md`](./harnessTermViewDesign.md) §12「MVP 之后：本机 CC 内核」，只写两项增量：中栏 Claude Code 内核的「本机」执行位置，以及把本机 CC 的模型请求接到 Coda 模型的「模型桥」。中栏会话视图、结构层与实时层、发送流水线、对话框卡片与左栏 / 右栏行为以 `harnessTermViewDesign.md` 为准；终端层与远程连接以 [`harnessRemoteDesign.md`](./harnessRemoteDesign.md) 为准；模型路由与凭据边界以 [`developerWhitepaper.md`](./developerWhitepaper.md) 和 [`crates/codaCore/readme.md`](../crates/codaCore/readme.md) 为准；视觉以 [`designSystem.md`](./designSystem.md) §11.11 为准。§9 的待决项由维护者拍板后写入 §1.4。

## 1. 目标与决策

### 1.1 背景

中栏 CC 内核（`tui:claudeCode`）目前只有远程执行位置：在 SSH 主机的受管 tmux 里运行该主机上装的 `claude`，使用该主机上 CC 自己的登录与额度（`TV-D1`）。维护者已定方向（`TV-D1`、§12）：本机也要支持 CC 内核，并且用 Coda 里的模型对话，不走用户自己的 Anthropic 订阅或 API Key。Coda 的模型包括两类：

- **账号模型**：登录 Coda 账号后在线模型网关提供的模型。
- **自定义模型**：用户在设置里添加的离线自定义供应商，协议为 Anthropic 或 OpenAI。

CC 官方支持 LLM 网关配置：`ANTHROPIC_BASE_URL` 指向兼容 Anthropic Messages 的端点，配合 `ANTHROPIC_AUTH_TOKEN` 使用。本立项因此不改 CC，只在 Coda 的 Rust 宿主里提供一个只服务本机 CC 会话的 Anthropic Messages 兼容端点（下称**模型桥**）。模型桥把 CC 的请求接到 Coda 现有的模型权威与模型代理上。

### 1.2 目标

- **本机执行位置**：中栏 CC 草稿态在「本机 / 远程主机」之间切换，与 `agy` 的本机 / 远程切换并列。选本机时，在当前 Harness 工程目录里运行用户自己安装的原版 CC TUI。
- **体验与远程一致**：中栏视图、实时层、中栏发送与排队、权限卡与提问卡、权限模式切换、左栏历史与续接、右栏终端跟随，都和远程 CC 会话相同。
- **模型来自 Coda**：账号模型与自定义模型都能用，新建时选模型与思考强度，会话中可以切换。CC 发出的全部模型请求（含后台小模型请求）都经模型桥，凭据不出 Rust。
- **三端同期**：macOS、Linux、Windows 在第一阶段一起支持（维护者 2026-12-09 选定）。

### 1.3 不做的事

- **无头模式（硬性）**：任何阶段都不用 `claude -p`、`--output-format stream-json` 或 Agent SDK，只经原生 TUI（沿用 `H-D13`、`TV-D1`）。
- **不分发、不改 CC**：Coda 不打包、不下载、不自动安装、不修改 `claude` 可执行文件。未安装时只给出安装说明。
- **不碰 CC 的凭据与配置文件**：不读取、不复用 CC 自己的登录凭据，不写入用户的 CC 配置文件。Coda 只给 Coda 启动的那个 CC 进程注入环境变量（§8）。
- **远程会话不变**：远程 CC 仍用远端自己的 CC 与登录，模型桥只服务本机会话（远程会话「不截获模型流量」的边界不变）。
- **模型桥不对外**：不进对外 `/mcp`，不经接力与配对设备，不给 Coda Bot、例行任务、IM 连接器或任何后台任务用。
- **本机不做 tmux 持久**：Coda 退出时本机 CC 随之结束，之后在左栏续接（`--resume`）。
- **本立项不做的增强**：给本机 CC 注入 Coda 工具包（Q4）、模型桥把逐字正文直推中栏（Q5）、本机 `agy` TUI（本机 `agy` 已有 ACP 内核）、Codex。

### 1.4 已定决策

| 编号 | 议题 | 决定 | 落实章节 |
| --- | --- | --- | --- |
| `LC-D1` | 内核与位置 | 仍是内核 `tui:claudeCode`，执行位置分「本机 / 远程主机」；本机会话在索引里用保留主机标识 `local`（远程主机标识是 16 位十六进制，不会冲突） | §4.1、§6.1 |
| `LC-D2` | 用哪个 CC | 用户本机自己安装的 `claude`，按 PATH 探测并显示路径与版本；Coda 不打包也不代装 | §4.3、§6.1 |
| `LC-D3` | 配置目录 | 沿用用户自己的 CC 配置目录（`CLAUDE_CONFIG_DIR`，缺省 `~/.claude`），设置、记忆、技能、MCP 与会话历史都和用户平时用 CC 时一样；Coda 只给这个 CC 进程注入环境变量，不写 CC 配置文件 | §4.3、§8 |
| `LC-D4` | 模型来源 | 只用 Coda 模型（账号模型或自定义模型）；本机 CC 发出的每个模型请求都经模型桥，不会落到用户的 Anthropic 账号上 | §5 |
| `LC-D5` | 模型桥形态 | Rust 宿主（`codaRuntime`）内一个只监听回环随机端口的 HTTP 服务，只实现 CC 需要的 Anthropic Messages 子集；每个会话一个 256 位随机令牌，只经子进程环境变量交给 CC，不进命令行、不落盘 | §5.1 |
| `LC-D6` | 协议 | 目标模型是 Anthropic 协议时原样转发（只改 `model`、过滤请求头，保留 `cache_control` 与思考签名）；其余协议（目前账号模型全部是 OpenAI Chat / Responses，以及 OpenAI 协议的自定义供应商）由模型桥转换：Anthropic 请求转成 Coda 内核传输层的请求，经 `BoundModel` 发出，结果再转回 Anthropic SSE | §5.3、§5.4 |
| `LC-D7` | 模型选择与切换 | 每个会话把一个 Coda 模型与思考强度绑定到令牌上；中栏切换即改绑定，下一个请求生效，不重启 CC。CC 自己的 `/model` 菜单与模型显示名怎么同步，按 LC0 实测结果定（§5.6） | §5.2、§6.3 |
| `LC-D8` | 思考强度 | 以 Coda 模型声明的 `reasoningLevels` 为准，由绑定决定；CC 请求里的 `thinking` / `effort` 参数不作数（CC 对非 Claude 模型名可能不发） | §5.3 |
| `LC-D9` | 上下文与输出上限 | 启动时用 `CLAUDE_CODE_AUTO_COMPACT_WINDOW` 把 CC 的自动压缩窗口设为该模型的上下文窗口，用 `CLAUDE_CODE_MAX_OUTPUT_TOKENS` 设输出上限（CC 2.1.340 可执行文件里能找到这两个变量，具体语义在 LC0 核对）；模型桥再按模型上限截断 `max_tokens` | §4.3、§5.3 |
| `LC-D10` | 本机执行层 | 本机分支实现远程层同一组能力：PTY、会话记录读取与跟读、历史扫描、会话 id 跟踪、附件。全部用原生 Rust 实现，不依赖 `sh`、`tail`、`python`、`ps`，三端共用一份代码，平台差异只在 PTY。PTY 在 Unix 用 `openpty`（`libc`），在 Windows 用 ConPTY（`windows-sys`），不新增 crate | §4 |
| `LC-D11` | 生命周期 | 普通 PTY，不用 tmux；CC 退出、在右栏关闭终端或 Coda 退出时会话结束，同时吊销令牌。左栏保留该会话，续接时以 `--resume` 开新终端并签发新令牌，沿用原绑定（`TV-D16` 流程） | §4.6 |
| `LC-D12` | 启动方式 | Unix：经用户的登录交互 shell（`$SHELL -l -i -c`）读 rc 文件得到 PATH，rc 之后再导出 Coda 注入的变量，防止被 rc 覆盖；Windows：用 ConPTY 直接启动 `claude.exe`。令牌只放在子进程环境里 | §4.3 |
| `LC-D13` | 落地方式 | 立项分支 `plan/localClaudeCode`，按阶段以 merge commit 合入 `dev`，不设预览开关，合入即默认开放 | §10 |

## 2. 现状与可复用件

| 能力 | 现有实现 | 本立项怎么用 |
| --- | --- | --- |
| 中栏 CC 视图与操作 | `packages/harness/src/cc/`（`ccConversation.vue`、`ccSession.ts`、`ccMessages.ts`），全部以 `terminalId` 为键：`/terminals/:tid/conversation*`、`/terminals/:tid/compose`、事件流 `term.transcript` / `term.live` | 原样复用；本机会话也落成一个终端，前端只在草稿态、模型选择与状态条上区分位置 |
| 终端层 | `remote/terminal.rs`（`PtyHub`、屏幕模型）只经 `remote/pty.rs` 的 `PtyIo` / `PtyControl` 读写 | 新增本机 PTY，实现同一接口 |
| 适配器、实时层、发送 | `adapter.rs`、`claudeTui.rs`、`liveRegion.rs`、`sendPipeline.rs`、`keys.rs` | 只依赖终端与屏幕，原样复用 |
| 会话记录与历史 | `transcript.rs`、`transcriptTail.rs`、`hubConversation.rs`、`ccSessions.rs`，经 `ConnectionPool::exec` / `openStream` 在远端跑 shell 与 Python 脚本 | 读取原语按主机分派，本机走原生实现（§4.4）；解析与展示映射（`transcriptView.rs`、`parseLine`）原样复用 |
| 进程跟踪 | `procTree.rs`（远端 `ps`）、`tracker.rs` | 本机知道子进程 pid，只读 `<配置目录>/sessions/<pid>.json` 跟踪 `/clear` 与 `/resume`，不做进程快照 |
| 会话索引 | `ccSessions.rs` 的 `<data>/harness/ccSessions.json` | 加 `local` 主机与 Coda 模型绑定字段 |
| 模型权威 | `codaRuntime::model`：`ModelAuthority::open` → `BoundModel`（每次调用前后复核授权、记录用量），`DesktopModelTransport` 支持 OpenAI Completions / Responses 与 Anthropic Messages | 模型桥的转换分支直接用 `BoundModel::complete`；先例是远程联调的判断模型（`routes/harnessRemote/link.rs` 的 `JudgeInputs`） |
| 模型代理 | `coda_core::modelProxy` 的 `onlineRouter` / `customRouter`（`/m/online/v1/messages`、`/m/custom/<id>/anthropic/...`），凭据只在 Rust | 原样转发分支沿用同一组路由与预检 |
| 前端模型列表 | 宿主 `GET /api/ai/models`（`ResolvedAiModel`：`modelId`、`customProviderId`、`protocol`、`reasoningLevels` 等），`HarnessHost` 目前没有提供 | `HarnessHost` 新增模型列表桥（v7） |
| 本机 / 远程切换 UI | `agy` 草稿态的「本机 (ACP) / 远程主机 (TUI)」 | CC 草稿态用同一样式 |

## 3. 总体结构

```mermaid
flowchart LR
  subgraph Web["前端（packages/harness）"]
    Draft["CC 草稿态\n本机 / 远程主机\nCoda 模型 + 思考强度"]
    View["中栏会话视图\n（按 terminalId，复用）"]
  end
  subgraph Rust["Rust 宿主"]
    Hub["RemoteHub\n主机 local 分派"]
    Local["本机执行层\nPTY + 原生读取"]
    Bridge["模型桥（codaRuntime）\n127.0.0.1:随机端口\n每会话令牌"]
    Auth["ModelAuthority / BoundModel\nmodelProxy（凭据不出 Rust）"]
  end
  CC["本机 claude TUI\nANTHROPIC_BASE_URL=桥\nANTHROPIC_AUTH_TOKEN=会话令牌"]
  Up["在线模型网关 / 自定义供应商"]
  Draft -->|"POST /cc/sessions\nhostId=local"| Hub
  Hub --> Local --> CC
  View <-->|"会话记录 / 实时层 / compose"| Hub
  CC -->|"POST /v1/messages"| Bridge --> Auth --> Up
  Hub -. "开终端前签发令牌\n终端结束吊销" .-> Bridge
```

- **`crates/codaHarness`**：新增 `remote/local/`，包含 `pty.rs`（Unix / Windows）、`files.rs`（会话记录与历史的原生读取）、`launch.rs`（探测、启动命令与环境）。`RemoteHub` 只在开终端、读取原语、历史扫描与附件处按 `local` 分派，其余逻辑不分支。模型桥在 codaHarness 一侧是一个宿主接口 `LocalModelHost`，写法同联调的 `LinkHost`：开本机终端前向它申请令牌与环境变量，终端结束时通知吊销。
- **`crates/codaRuntime`**：新增模型桥模块（实现 `LocalModelHost`、监听与路由、协议转换），并在 `routes/harnessRemote` 为本机会话补两条路由（§7）。
- **`packages/harness` 与宿主 `apps/desktop/web`**：CC 草稿态的位置切换与 Coda 模型选择、状态条，以及 `HarnessHost` 的模型列表桥。

## 4. 本机执行层（LC1）

### 4.1 本机主机

- 保留主机标识 `local`。它不进主机列表、不能编辑或删除，状态恒为已连接。不提供同步绑定、远程联调、端口转发、文件浏览与远端助手，这些都是远程专属能力。
- 新建会话时必须给出一个本机绝对路径作为 `cwd`，并且必须是当前 Harness 工程目录或其子目录。路径经 `coda_core::path` 规范化后校验为已存在的目录；Windows 下按盘符路径处理，与远程的 `/` 开头校验分开。

### 4.2 PTY

- **Unix（macOS / Linux）**：用 `openpty` 建伪终端。子进程 `setsid`，并把从端设为控制终端；`TERM=xterm-256color`。读主端由阻塞线程完成，送入 `PtyEvent`；`TIOCSWINSZ` 调尺寸；`waitpid` 取退出码；关闭时先挂断进程组，宽限后再强制结束。
- **Windows**：`CreatePseudoConsole` 配两条管道，`CreateProcessW` 带 `PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE`，尺寸用 `ResizePseudoConsole`。子进程放进 Job Object（关闭即结束，同 `coda_core::supervisor::processGroup` 的口径），关闭用 `ClosePseudoConsole`。
- 两端都实现 `PtyIo` / `PtyControl`。读循环始终及时读空输出，不因终端层慢而阻塞（同远程通道的要求）。

### 4.3 探测与启动

- **探测**：Unix 在登录交互 shell 里执行 `command -v claude` 与 `claude --version`，与远程口径一致；Windows 按 PATH 查找 `claude.exe` / `claude.cmd`。结果带路径与版本，按应用会话缓存，草稿态可手动重新探测。CC 在 Windows 上自身的运行要求（如 Git for Windows）由 CC 负责，Coda 只如实显示 CC 的报错。
- **启动参数**：只用 `--session-id <id>`（新建）或 `--resume <id>`（续接）。模型不经命令行传，走环境变量。
- **注入的环境变量**（只给这一个子进程）：
  - `ANTHROPIC_BASE_URL`：`http://127.0.0.1:<端口>`。
  - `ANTHROPIC_AUTH_TOKEN`：会话令牌。
  - `ANTHROPIC_MODEL`、`ANTHROPIC_DEFAULT_OPUS_MODEL`、`ANTHROPIC_DEFAULT_SONNET_MODEL`、`ANTHROPIC_DEFAULT_HAIKU_MODEL`、`CLAUDE_CODE_SUBAGENT_MODEL`：都设为绑定的 Coda 模型标识，让 CC 的各个档位都落到同一个绑定上（Q1 可另选小模型）。
  - `CLAUDE_CODE_AUTO_COMPACT_WINDOW`、`CLAUDE_CODE_MAX_OUTPUT_TOKENS`（`LC-D9`）。
  - `FORCE_HYPERLINK=0`：与远程一致，屏幕快照不保留 OSC 8。
  - Q2 拍板后另加 `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC`。
- **清掉的环境变量**：从子进程环境里删去 `ANTHROPIC_API_KEY`，以及把请求改道到其他云厂商的开关（如 `CLAUDE_CODE_USE_BEDROCK`、`CLAUDE_CODE_USE_VERTEX`）。
- **Unix 启动包装**：令牌等值先以 `CODA_CC_*` 变量交给登录 shell。rc 读完之后，内层命令再 `export ANTHROPIC_…="$CODA_CC_…"`，`unset CODA_CC_*`，最后 `exec claude …`。这样值始终不出现在命令行里，rc 文件也覆盖不了。`exec` 让 CC 沿用 shell 的 pid，用于读取 `sessions/<pid>.json`。
- **配置文件里的 `env`**：用户 CC 配置文件（`settings.json`）的 `env` 如果也设了 `ANTHROPIC_BASE_URL` / `ANTHROPIC_AUTH_TOKEN`，可能盖过注入值（LC0 核对优先级）。启动前只读检查这两个键，存在时在草稿态提示并拒绝启动，免得请求绕开 Coda。只读这两个键名，不读其他内容。

### 4.4 会话记录与历史的本机读取

本机把远程的脚本原语换成同名的原生函数，返回值与截断上限和远程一致，上层不分支：

| 远程原语（`transcript.rs` 等） | 本机实现 |
| --- | --- |
| `readRaw` / `readTail` / `fileSize` / `readPage` / `readUsers` | `std::fs` 按偏移读，大小上限与远程相同 |
| `locateClaudeBySessionHint` | 先测 `<配置目录>/projects/<目录编码>/<sid>.jsonl`，再扫 `projects/*/<sid>.jsonl`；目录编码规则（非字母数字一律换成 `-`）在 Windows 盘符路径上的写法由 LC0 核对 |
| `claudeSessionOfPid` | 读 `<配置目录>/sessions/<pid>.json` 的 `sessionId`（Windows 上是否同样写入由 LC0 核对） |
| `readClaudeTitle` / `readWorkDir` / `readSessionTitle` | 原生读首尾记录 |
| 跟读（`tail -F` 流 / 轮询兜底） | 原生跟读：`notify` 监听文件变化，配合轮询兜底（工作中 250 ms、空闲 1 s），推送事件与偏移规则不变 |
| 历史扫描（`ccSessions.rs` 的 Python / POSIX 脚本） | 原生移植：跳过 `agent-*.jsonl`、`isSidechain` / `agentId` 子代理、空文件与只有元数据的记录，按修改时间倒序早停，`limit` 语义不变 |
| 子代理记录（`<sid>/subagents/agent-<id>.jsonl`） | 原生读，上限同远程 |

`procTree` 与「手动启动的 CLI」识别不用于本机：本机终端只运行 CC。用量胶囊（`claude auth status`）不用于本机，因为模型不走 CC 账号（§6.3）。

### 4.5 附件

`/terminals/:tid/files` 对本机终端把文件写到 `<data>/harness/localUploads/<terminalId>/`，然后把本机绝对路径交给 CC。终端结束时删除该目录，Coda 启动时清扫残留。附件不经网络传输，只会作为 CC 读取的本机文件、在 CC 发起的模型请求里发给用户所选的模型。

### 4.6 生命周期

- **新建**：校验目录与模型 → 向模型桥申请令牌与环境变量（预占，尚无终端号）→ 开 PTY → 登记终端号 → 写索引。任一步失败都撤销预占的令牌。
- **结束**：CC 退出、在右栏关闭终端、在左栏结束或删除会话、Coda 退出，都会结束终端并吊销令牌；索引保留（`TV-D16`）。
- **续接**：在原目录以 `--resume` 开新终端，签发新令牌，沿用索引里记下的 Coda 模型与思考强度；原会话的终端还开着时返回 `409 CC_SESSION_OPEN`（同远程）。

## 5. Coda 模型桥（LC2）

### 5.1 监听与鉴权

- **监听**：首个本机会话启动时在 `127.0.0.1:0` 起监听，随 Coda 进程退出。它不是 WebView 入口，不挂任何其他路由。
- **路由**：只有 `POST /v1/messages` 与 `POST /v1/messages/count_tokens`；`GET /v1/models` 视 LC0 结论决定是否提供（§5.6）。其他路径一律返回 `404`。
- **鉴权**：认 `Authorization: Bearer <令牌>` 或 `x-api-key: <令牌>`，常量时间比较；令牌未知或已吊销返回 `401`，错误体用 Anthropic 格式。
- **请求校验**：`Host` 必须等于 `127.0.0.1:<端口>`；带 `Origin` 头的请求一律拒绝，挡住浏览器与 DNS 重绑定；不提供 CORS。请求体上限 32 MiB，与 `modelProxy` 相同；每个会话最多 4 个并发请求，超出返回 `429`。
- **日志**：只记状态码、绑定的模型、耗时与用量，不记请求体与令牌。

### 5.2 会话绑定

- **绑定内容**：令牌 → { 会话索引 id、终端号、工程绑定、Coda 模型标识、思考强度、复用的 `BoundModel` }。
- **工程绑定**：与同一目录下的 Coda 会话相同，即 `desktop::model::Inputs`：有 `.coda.json` 的工程按清单绑定，没有清单的目录按「不在工程内」处理（同 `JudgeInputs`）。设备访问级别固定为 `LocalOwner`。云端工程的站点 / 账号不一致、未登录、权益变化时，`BoundModel` 每次调用前后的复核会拒绝请求。
- **切换**：中栏切换模型或强度即替换绑定（`POST …/localModel`，§7），新的 `BoundModel` 打开成功才替换，下一个请求生效；正在进行的请求不受影响。

### 5.3 转换分支（非 Anthropic 协议目标）

**请求**（Anthropic Messages → `coda::embedded::ModelRequest`）：

| Anthropic 请求 | 转换 |
| --- | --- |
| `system`（字符串或文本块） | 拼成 `system_prompt` |
| 用户文本 / 图片（base64） | `Content::Text` / `Content::Image`；模型不支持图片时换成说明文字 |
| 图片 URL、`document`（PDF 等） | 换成说明文字 |
| `tool_result` | 拆成 `Message::Tool`（工具名取自前面对应的 `tool_use`，含文本与图片，带 `is_error`） |
| 助手 `text` / `thinking` / `tool_use` | `Block::Text` / `Block::Thinking`（丢签名）/ `Block::ToolCall`；`redacted_thinking` 丢弃 |
| `tools` | 自定义工具（`input_schema`）→ `ToolDefinition`；Anthropic 服务端工具（带 `type` 的网页搜索等）丢弃，CC 相应能力在非 Anthropic 模型上不可用（LC0 核对 CC 的表现） |
| `max_tokens` | 按模型 `maxOutputTokens` 截断后作 `max_output_tokens` |
| `thinking` / `effort` / `temperature` 等 | 不作数，思考强度取自绑定（`LC-D8`） |
| `tool_choice` | 只支持 `auto`，其余按 `auto` 处理（已知限制） |
| `cache_control`、`metadata` | 不转发 |

**响应**（`ModelDelta` / `ModelReply` → Anthropic SSE）：

- **事件顺序**：先 `message_start`；文字与思考增量按块发 `content_block_start` / `_delta` / `_stop`，序号连续；回合结束后按 `ModelReply` 补发 `tool_use` 块（`input_json_delta` 一次给出完整参数），再发 `message_delta`（`stop_reason` 为 `tool_use` 或 `end_turn`，`usage` 含输入、输出与缓存读写）和 `message_stop`。
- **心跳**：等待首字期间每 15 秒发一次 `ping`。
- **非流式**：`stream: false` 时聚合成一条完整消息返回。
- **截断**：`ModelReply` 对截断与失败的生成都报错，因此模型桥目前给不出 `stop_reason: max_tokens`，只能返回错误。CC 遇到时如何表现在 LC2 核对，必要时在转换层区分截断。
- **用量与计费**：用量由 `BoundModel` 记入 Coda 用量统计；账号模型的扣费由在线网关完成，与 Coda 其他会话相同。

### 5.4 原样转发分支（Anthropic 协议目标）

- **适用范围**：目标解析为 `AnthropicMessages` 协议时（当前即 Anthropic 协议的自定义供应商）走本分支。将来在线网关在模型元数据里声明 Anthropic 端点后，账号模型也走本分支。
- **转发方式**：复核授权后，把请求体的 `model` 改成上游模型 ID，经同一 `modelProxy` 路由与预检转发。请求头只放行 `content-type`、`accept`、`anthropic-version` 与白名单内的 `anthropic-beta`。响应 SSE 原样回传，沿用 `modelProxy` 现有的上游错误脱敏。
- **用量**：从 `message_start` / `message_delta` 解析后记入用量统计。
- **新增接口**：需要给 `BoundModel` 新增一个原样转发方法，复用它的复核与代理，不另开凭据通道。

### 5.5 `count_tokens`

原样转发分支在上游支持时转发。转换分支在本地估算：按请求中系统提示、消息与工具的 UTF-8 字节数除以 4，返回 `{ "input_tokens": n }`。

### 5.6 CC 的模型菜单（待 LC0）

CC 2.1.340 可执行文件里能找到 `ANTHROPIC_CUSTOM_MODEL_OPTION*` 与「gateway-discovered models」相关文字，可能会从网关读取模型列表并显示在 `/model` 菜单里。LC0 核对后二选一：

- **CC 会读模型列表**：模型桥提供 `GET /v1/models`，列出本会话可用的 Coda 文本模型。CC 菜单里选中的模型标识随请求带来，模型桥据此改绑（只接受列表内的标识）。中栏切换模型则经现有的 `/model` 菜单操作完成，CC 的显示名与实际模型一致。
- **CC 不读**：以绑定为准，中栏切换只改绑定。启动时用 `ANTHROPIC_CUSTOM_MODEL_OPTION_NAME` 等变量让 CC 显示 Coda 模型名；会话中改绑后 CC 顶栏的模型名可能与实际不符，中栏状态条以绑定为准。

### 5.7 错误映射

| 来源 | 返回给 CC |
| --- | --- |
| 未登录或已退出 Coda 账号、令牌失效 | `401 authentication_error`，提示在 Coda 里登录 |
| 余额不足 | 原状态 `402`，提示到 Coda 账号充值 |
| 模型未开放或权益变化 | `403 permission_error` |
| 过频、并发超限 | `429 rate_limit_error` |
| 上游不可达或响应无效 | `503` / `502`，类型为 `api_error` |

- **文案**：错误文字用中文，与 Coda 其他界面一致。
- **重试**：CC 会自动重试 `429` 与 `5xx`，对其余 `4xx` 直接显示错误，这与 Coda「不做激进自动重试」的口径一致。
- **流式中途失败**：发 `event: error` 后结束流。

## 6. 中栏与前端（LC3）

### 6.1 草稿态

- **位置切换**：CC 草稿态顶部加「本机 / 远程主机」切换，样式同 `agy`。位置按工程目录记住，沿用 `coda.harness.cc.location:<dir>`，新增取值 `local`。
- **选本机后**：目录固定为当前 Harness 工程目录；模型弹层列出 Coda 模型，分「账号模型 / 自定义模型」两组，只列支持流式与工具调用的文本模型；思考强度滑块取该模型的 `reasoningLevels`。选择按目录记住（`coda.harness.cc.localLaunch:<dir>`）。
- **本机不可用时**（按钮仍显示，原因写在说明里）：未找到 `claude` 时显示安装说明链接与「重新检测」；没登录账号、也没有可用的自定义模型时，提示登录或去设置添加；用户 CC 配置文件里设了网关地址时，给出 §4.3 的提示。
- **首次选本机**：草稿态写明「本机 CC 可以读写本机文件，工具权限按 CC 自己的权限模式与中栏授权卡执行」。

### 6.2 左栏与右栏

- **左栏**：本工程目录下的本机 CC 会话与远程会话合列，带 CC 标志与「本机」小标记。历史由本机原生扫描（§4.4）提供，规则同远程（只列有可读历史的主会话、默认 10 条、展开更多）。
- **右栏**：右栏远程面板的终端条加「本机」分组，本机终端跟随规则同 `TV-D12`。本机分组只有终端，没有文件、端口与同步。

### 6.3 状态条

- **模型与强度**：模型位显示 Coda 模型名与供应商图标，切换模型和思考强度走 §5.2 的改绑（或 §5.6 的 `/model` 菜单）。
- **权限模式**：权限模式菜单与远程相同，由 CC 自己执行。
- **额度胶囊**：本机会话不显示 CC 订阅的额度胶囊，因为模型不走 CC 账号。

## 7. 接口与登记清单

- **契约（`@coda/contracts`）**：
  - `HarnessCcCreate.hostId` 接受 `"local"`，新增 `codaModel?: { modelId, thinkingLevel? }`，只用于本机，此时 `model` / `effort` 必须为空。
  - `HarnessCcSession` 新增 `codaModel?`。
  - 新增本机状态与改绑的请求 / 响应类型。
- **路由**（都在 `/api/harness/remote/*` 下，沿用 `relayLocalOnly`、`pairedLocalOnly` 与 `guard::strictLocal`）：
  - 新增 `GET /local/status`：返回平台、`claude` 路径与版本、配置文件网关检查结果。
  - 新增 `POST /cc/sessions/:id/localModel`：改绑模型与强度。
  - 现有 `/cc/sessions`、`/cc/attach`、`/hosts/local/cc/history*`、`/terminals/*` 按 `local` 分派。
- **宿主接口**：`HarnessHost` v6 → v7，新增模型列表桥（复用宿主 `/api/ai/models` 与 `ResolvedAiModel`）。
- **不登记的东西**：不新增工具，不进对外 `/mcp`，不改 `reviewToolCall()`。
- **依赖**：不新增 crate。`libc`、`windows-sys` 已在依赖树中，只给 `codaHarness` 加依赖与 `windows-sys` 的 `Win32_System_Console` 等特性；`tokio` 按需加 `process` 特性。
- **同一改动内须同步的文档**：
  - `AGENTS.md`：在「唯一的外部内核例外」处登记本机 CC TUI 内核与模型桥边界；在「在线网关与离线供应商隔离」处说明模型桥只服务本机 CC 会话。
  - `docs/productFamily.md` 第 4.4 节与相关路线。
  - `docs/developerWhitepaper.md`：回环入口说明里写明模型桥不是 WebView 入口。
  - `crates/codaHarness/readme.md`、`crates/codaRuntime/readme.md`、`packages/harness/readme.md`。
  - `harnessTermViewDesign.md` §12 改为指向本文。
  - `docs/docMap.md`、`docs/readme.md`。

## 8. 安全、合规与隐私

| 编号 | 约束 | 落实 |
| --- | --- | --- |
| `LC-C1` | 只调用用户自行安装的未修改 CC，只经原生 TUI | 不打包、不下载、不改二进制；只用 `--session-id` / `--resume` 与 CC 公开的网关配置类环境变量（`ANTHROPIC_BASE_URL` 等）；不用 `-p` |
| `LC-C2` | 凭据零接触 | 不读 CC 的登录凭据（`.credentials.json`、系统钥匙串里的 Claude 条目）与账号文件；Coda 上游凭据只在 `modelProxy` 内；会话令牌只在内存与子进程环境，不进命令行、不落盘、不进日志 |
| `LC-C3` | 模型桥只服务本机 CC 会话 | 回环监听、每会话令牌、`Host` / `Origin` 校验、并发上限；不进 `/mcp`、不经接力与配对设备、不给后台任务；终端结束即吊销 |
| `LC-C4` | 不冒充、不越权 | 上游请求沿用 Coda 产品 User-Agent 与 `modelProxy` 的出站规则（禁止重定向、阻断私网 SSRF）；Anthropic 专有的 `anthropic-beta` 只在原样转发分支按白名单放行；在线模型仍只用 `aud="codaGateway"` 的令牌 |
| `LC-C5` | 隐私 | 会话记录由 CC 自己写在用户的配置目录里，Coda 不另存内容，中栏内容只在内存有界缓存（`TV-D7`）；模型请求只发往用户选的 Coda 模型 |
| `LC-C6` | 权限透明 | 本机 CC 的工具调用按 CC 自己的权限模式与中栏授权卡执行，Coda 不替它放行；草稿态写明本机 CC 能读写本机文件 |

**远程隔离不受影响**：模型桥与本机终端都不对远端开放，远程联调的单向隔离规则（`L-D11` 等）不变。

## 9. 待拍板

| 编号 | 问题 | 建议 |
| --- | --- | --- |
| Q1 | CC 的后台与小模型请求（标题、摘要、子代理等，CC 默认用 Haiku 档）是否允许单独选一个更便宜的 Coda 模型 | 默认与主模型相同；状态条「⋯」里可另选「后台模型」，映射到 `ANTHROPIC_DEFAULT_HAIKU_MODEL`，LC0 确认这些请求能区分后再做 |
| Q2 | 是否对 Coda 启动的本机 CC 进程设 `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`（关掉该进程的遥测、错误上报与更新检查；用户自己运行的 CC 不受影响） | 设置。模型不走 Anthropic 时，不再从这个进程向 Anthropic 发非必要流量 |
| Q3 | 左栏是否也列出本工程目录下、用户在 Coda 之外用自己账号跑过的 CC 会话（同一配置目录） | 列出并可续接；续接后改用 Coda 模型，续接前在草稿态说明 |
| Q4 | 是否给本机 CC 注入 Coda 工具包（远程工具包、协作空间工具包，经 `--mcp-config` 挂 stdio 桥，与 `agy` 的 `A-D11` 对等） | 本立项不做，另行立项 |
| Q5 | 模型流经过模型桥，可以把逐字正文直接推到中栏，不依赖屏幕实时层。是否纳入本立项 | 不纳入；屏幕实时层已能显示未完成正文（`TV-D13`），留作后续 |

## 10. 分期与验证

| 阶段 | 内容 | 验收 |
| --- | --- | --- |
| **LC0 实测与契约** | 用一次性配置目录（`CLAUDE_CONFIG_DIR` 指向临时目录，不碰用户的登录与设置），让 CC 2.1.340 指向一个只回固定内容的本机桩端点，记录以下各项。macOS、Linux、Windows 各测一遍 | 脱敏请求夹具入库，§5.6、Q1、`LC-D9` 与 §4.4 中标「LC0 核对」的项都有结论；全程不调用真实模型，不消耗额度 |
| **LC1 本机执行层** | 后端：`local` 主机，Unix / Windows PTY，原生读取与跟读，历史扫描，附件，探测与 `GET /local/status`，`ccCreate` / 续接按 `local` 分派，令牌预占与吊销接口 | 三端各自在本机终端里跑模拟 TUI 与真实 CC（不发消息），会话记录增量推送、`/clear` 换文件、续接、关闭清理全部正确；`cargo clippy`（含 Windows 目标）通过 |
| **LC2 模型桥** | 监听与鉴权、绑定与改绑、转换分支、原样转发分支、`count_tokens`、错误映射、用量记录 | 真实 CC 分别接本机模拟的 OpenAI 兼容供应商与 Anthropic 兼容供应商（自定义模型），完成多轮带工具调用的对话；账号模型需维护者授权后用真实账号小额验证；令牌错误、`Host` 不符、带 `Origin`、并发超限都被拒绝 |
| **LC3 中栏与前端** | 草稿态位置切换、Coda 模型与强度选择、状态条改绑、左栏本机会话与历史、右栏本机分组、`HarnessHost` v7 | `vue-tsc`、harness 与桌面前端构建通过；界面实机走查 |
| **LC4 三端验收与收口** | macOS、Windows、Linux 实机端到端；§7 文档全部同步；`docs/docMap.md` 状态更新 | 维护者实机验收 |

**LC0 要记录的项**：

- CC 实际请求哪些端点（`messages`、`count_tokens`、`models`），带哪些请求头与 `anthropic-beta`。
- 模型名不是 Claude 时，是否发送 `thinking` / `effort`，`max_tokens` 取多少。
- 后台小模型请求能否与主请求区分。
- `/model <名称>` 的行为，以及是否从网关读取模型列表。
- 环境变量注入的令牌与已有登录的优先级（在临时配置目录里模拟已登录状态，不用真实账号）。
- 配置文件 `env` 的覆盖关系。
- 首次启动的引导与信任对话框。
- `sessions/<pid>.json` 与项目目录编码在三平台上的写法。
- Windows 上 CC 的启动前提。

**合入顺序**：LC1 与 LC2 只有后端、没有入口，可以先后合入 `dev`；LC3 合入时开放入口；LC4 收口。每段合入前同步最新 `dev`，按 `CONTRIBUTING.md` 写明验证方式与边界。验证用的临时脚本放在仓库外，不新增测试模块。

## 11. 风险

- **CC 版本变化**：环境变量名、请求形态或模型菜单行为可能随版本变化。LC0 夹具记下版本；模型桥对未知字段宽容，只拒绝不安全的输入。草稿态显示 CC 版本，便于对照。
- **转换保真度**：非 Anthropic 模型上，图片 URL、PDF、服务端工具、`tool_choice` 与思考签名有损失（§5.3）。CC 依赖这些能力的功能在这类模型上可能不可用，草稿态与文档如实说明。
- **提示缓存**：转换分支不带 `cache_control`。OpenAI 协议上游多数自动做前缀缓存；Anthropic 协议上游走原样转发，不受影响。
- **小上下文模型**：`CLAUDE_CODE_AUTO_COMPACT_WINDOW` 不生效或不被尊重时，CC 可能超出模型上下文。模型桥在上游返回上下文超限时给出明确错误，LC2 核对 CC 是否据此压缩。
