# Coda Harness 远程终端会话视图立项设计（TV0–TV5）

> 状态（2026-12-08）：**规划中（TV0.1，已立项，未实施）**。立项分支 `plan/harnessTermView`。§10 的待决项待维护者拍板。本文只写「在中栏以对话形式查看并操作远程终端里的 Claude Code / Codex」这一项增量：远程侧边栏、原生 TUI 操控与人机同控以 [`harnessRemoteDesign.md`](./harnessRemoteDesign.md) 为准；中栏双内核与行样式以 [`harnessAcpDesign.md`](./harnessAcpDesign.md) 为准；视觉以 [`designSystem.md`](./designSystem.md) §11.11 为准。

## 1. 目标与决策

### 1.1 背景

业内已有「中栏对话 + 右栏终端」的双视图编程工作台：右栏跑原版 `claude` 交互界面，中栏把同一个会话画成带 Markdown、可折叠工具组、模型与权限状态的对话。它的中栏不是截取终端字符，而是读 CLI 自己写下的会话记录（JSONL）重新渲染，所以两边措辞不同（中栏「Ran 2 commands」，终端「Ran 2 shell commands」），内容同源。

Coda Harness 的特色是**远程终端**：主力 CLI Agent 跑在 VPS 的受管 tmux 里，本机侧边栏看终端、管同步与联调。本立项把双视图搬到远程终端上：中栏看到的就是右栏那个远程 CLI 会话，并尽可能做到流式。

### 1.2 目标

- **中栏即远程会话**：对远端运行 Claude Code / Codex 的终端，中栏以对话形式展示同一会话（正文 Markdown、思考、工具调用与结果、差异、图片、压缩分界、耗时），与右栏终端同步。
- **尽可能流式**：已完成的内容块写进会话记录后立即出现在中栏；还没写进会话记录的进行中内容（转圈行、耗时与 token 数、运行中工具的输出、CLI 已画到屏幕上的未完成正文）从屏幕实时层推到中栏，会话记录一到即替换。
- **中栏能操作**：输入框发消息、斜杠命令、附件，中断、排队，在中栏卡片上回答权限菜单；终端始终可以直接用。
- **终端更好看**：字号可调、留白、行高、中文等宽回退、与面板融为一体的底色。

### 1.3 非目标

- **本机终端**：不做本机 PTY。Coda Harness 的终端一律是远程终端（SSH + 可选受管 tmux），本立项不改变这一点。
- **无头模式**：不用 `claude -p`、`--output-format stream-json`、`codex exec --json` 或 Agent SDK 另起会话（沿用 `H-D13`）。
- **截获模型流量**：不设 `ANTHROPIC_BASE_URL` 代理、不读 CLI 的凭据或网络流，所以 CLI 自己不往屏幕上逐字画正文时，中栏也做不到逐字（§5.4）。
- **替代终端**：中栏是同一会话的视图和输入口，不是新的内核；终端里的原生 TUI 始终是唯一会话。
- **喂给本机模型**：中栏内容只给真人看，不自动进入 `codacli` 或 `agy` 的上下文（读远端会话记录给模型仍只经 `vpsAgentTranscript`，污点规则不变）。

### 1.4 已定决策（立项时由维护者确认的方向）

| 编号 | 议题 | 决定 | 落实章节 |
| --- | --- | --- | --- |
| `TV-D1` | 远程优先 | 只做远程终端；不做本机 PTY | §1.3 |
| `TV-D2` | 单一会话 | 终端里的原生 TUI 是唯一会话；中栏只读它的会话记录与屏幕、只经发送流水线向它输入，不另起进程（沿用 `H-D13`） | §3 |
| `TV-D3` | 双源合成 | 结构化内容取自 CLI 自己的会话记录（结构层），进行中的内容与状态取自后端屏幕模型（实时层）；中栏把实时块放在末尾，对应的会话记录条目到达即替换 | §4、§5 |
| `TV-D4` | 流式目标与边界 | 会话记录按内容块即时推送（`tail -F` 流为主、轮询兜底），实时层按约 60 ms 节流推送；逐字正文只在 CLI 自己画到屏幕上时提供；不截获流量、不碰凭据 | §4.3、§5 |
| `TV-D5` | 中栏输入是真人输入 | 中栏输入框等同真人在终端里打字：走发送流水线（清洗、分段粘贴、回显与会话记录核对），不弹借用卡；Harness 接管中时从中栏发送即收回控制权（与真人按键收回一致） | §6.3 |
| `TV-D6` | 对话框 | 权限菜单在中栏渲染成卡片，由真人点选、带画面指纹转成按键；信任、登录、引导类对话框只提示去终端完成 | §6.4 |
| `TV-D7` | 内容不落本机 | 会话记录内容只在内存里有界缓存，不写本机磁盘；渲染走宿主 `messageMarkdown`，远端图片不自动加载，网址走现有打开确认 | §8 |
| `TV-D8` | 终端观感 | 字号可调并记住、四周留白、行高、中文等宽回退、底板与停靠卡融为一体，只改前端，可单独先合入 | §7 |
| `TV-D9` | 落地方式 | 立项分支 `plan/harnessTermView`，按 TV0–TV5 分段合入 `dev`，不设预览开关，合入即默认开放 | §11 |

## 2. 现状与可复用件

| 能力 | 现有实现 | 本立项怎么用 |
| --- | --- | --- |
| 远程终端与屏幕模型 | `remote/terminal.rs` 的 `PtyHub`（唯一应答者、`vt100` 屏幕、2000 行回滚）、`stream.rs`（约 16 ms 合批的多路复用事件流） | 实时层从同一个屏幕模型取数，经同一条事件流推送 |
| 适配器与状态 | `adapter.rs`、`claudeTui.rs`、`codexTui.rs`、`tracker.rs`、`agentCtx.rs`（空闲 / 工作中 / 等人、对话框种类与稳定指纹、变化行跟踪） | 中栏的工作中状态、对话框卡片与实时块边界 |
| 会话记录 | `transcript.rs`（定位、按偏移增量读取、Claude / Codex 规范化）；`tracker.rs` 识别手动启动的 CLI 并定位文件 | 定位与增量读取直接复用；规范化另写展示级映射（§4.2） |
| 发送 | `sendPipeline.rs`、`keys.rs`（清洗、分段 bracketed paste、回显与会话记录核对、重按回车、对话框代批防护、语义按键表、`PROMPT_NOT_EMPTY`） | 中栏输入框与卡片按键 |
| 控制权 | `terminal.rs` 的我控制 / Harness 接管、`ControlLease` 与真人收回 | 中栏发送按真人输入处理 |
| 上传 | `uploads.rs`（截图与文件上传、`[Image #n]` 核对与三级清理） | 中栏附件 |
| 流式通道 | `execStream.rs`（长时流式 `exec`，现有 `Watch` / `Bulk` 两类配额） | 新增一类给会话记录跟读（§4.3） |
| 中栏行样式 | `acp/acpConversation.vue`、`acpToolStep.vue`、`acpToolMeta.ts`、`acpRow.scss`（思考、工具、时间线同一种行，`live` 块带流式 Markdown） | 抽成公共行组件，`agy` 与终端视图共用（§6.2） |
| 前端终端 | `remote/terminalView.vue`（xterm 6、WebGL、Unicode 11）、`terminalTheme.ts` | 观感改进（§7） |

## 3. 总体结构

```mermaid
flowchart LR
  subgraph VPS
    tui["Claude Code / Codex 原生 TUI（受管 tmux）"]
    jsonl["会话记录 JSONL"]
    tui --> jsonl
  end
  subgraph Rust["coda-harness（本机）"]
    pty["PtyHub + vt100 屏幕"]
    live["实时层：liveRegion"]
    tail["结构层：transcriptTail + transcriptView"]
    send["sendPipeline（真人输入）"]
  end
  subgraph Front["@coda/harness"]
    term["右栏 terminalView"]
    conv["中栏 termConversation"]
  end
  tui -- PTY --> pty
  jsonl -- "tail -F 流 / 轮询" --> tail
  pty --> live
  pty -- "term.output" --> term
  live -- "term.live" --> conv
  tail -- "term.transcript" --> conv
  conv -- "compose" --> send --> pty
```

- 一个运行 `claudeCode` / `codex` 适配器的远程终端对应中栏的一个「终端会话」。中栏订阅该终端时，后端才开始跟读它的会话记录并计算实时层；没人看时只保留现有的适配器跟踪。
- 右栏照常显示同一终端。两边共用后端的同一个 PTY 与屏幕模型，不会多开进程。

## 4. 结构层：会话记录

### 4.1 实测事实（Claude Code 2.1.339，本机会话记录，2026-12-08）

- 每条 `assistant` 记录只含**一个**内容块（`thinking`、`text` 或 `tool_use`），同一次模型回复按块拆成多条、共用同一个 `message.id`。所以内容块一结束就能读到，不必等整轮结束。
- `user` 记录里带 `tool_result`，与 `tool_use` 按 id 配对；`toolUseResult` 带结构化结果（如编辑差异）。
- 还有 `permission-mode`、`effort`、`ai-title`（会话标题）、`last-prompt`、`queue-operation`（排队消息）、`system` 的 `turn_duration`（「Baked for 1m 19s」）与 `compact_boundary`、`pr-link`、`file-history-*` 等二十多种记录类型。格式是 CLI 内部格式、随版本变化，解析一律宽容：未知类型跳过、坏行跳过，偏移只前进到完整行末尾（沿用 `transcript.rs`）。
- 正文不逐字写入会话记录。逐字内容只可能来自屏幕（§5）。

TV0 要在 Codex 上做同样的核对（`~/.codex/sessions/**/rollout-*.jsonl` 的写入时机与事件种类）。

### 4.2 展示级映射

现有 `TranscriptEntry` 是给模型看的摘要（正文截到 4000 字、工具摘要 120 字、结果 1200 字，丢弃思考），不改它。另写 `transcriptView.rs`，产出给中栏的条目，每条带来源字节偏移 `offset`：

| 条目 | 来源（Claude Code） | 展示 |
| --- | --- | --- |
| `user` | `user` 文本与图片块（去掉 `isMeta`） | 用户气泡；图片显示占位，点开再取（§4.4） |
| `text` | `assistant` 的 `text` 块 | Markdown 正文 |
| `thinking` | `assistant` 的 `thinking` 块（为空或被遮蔽时只显示「思考」与时长） | 折叠的思考行 |
| `tool` | `tool_use` + 配对的 `tool_result` / `toolUseResult` | 工具行（标题、目标、状态、差异统计），结果正文截断，展开再取全文；相邻同类工具合成「Ran N commands」类工具组 |
| `subagent` | `Task` 类工具及其结果 | 子代理行；子代理自己的记录 TV5 再展开 |
| `divider` | `compact_boundary`、`/clear` 或 `/resume` 换文件 | 分界线 |
| `turnEnd` | `turn_duration` | 回合耗时 |
| `meta` | `permission-mode`、`effort`、`message.model`、最后一条 `usage`、`ai-title` | 不入列表，汇总成输入框状态条与会话标题（§6.5） |
| `queued` | `queue-operation` | 排队中的消息，正式进会话后消失 |

Codex 按同样的条目类型映射（`transcript.rs` 已有 `response_item` / `event_msg` 的规范化可参照）。

### 4.3 增量推送

- **跟读通道**：每个被订阅的会话记录开一条长时 `exec` 流 `tail -c +<偏移> -F <路径>`（GNU、BusyBox 与 BSD `tail` 均支持；GNU 用 inotify，延迟在毫秒级）。`connection.rs` 新增流类别 `Tail`，每主机最多 4 条，不挤占终端、同步与短命令。超出配额或远端 `tail` 不可用时，退回经现有 `exec` 按偏移轮询：工作中 500 ms、空闲 3 s。
- **路径只认定位结果**：只跟读 `tracker.rs` 定位到的会话记录，且路径必须落在 `~/.claude/projects/` 或 `~/.codex/sessions/` 下，不能借此读远端任意文件。
- **换文件**：`/clear`、`/resume` 或重启 CLI 后定位到新文件时，停旧流开新流，事件带 `reset` 与新路径，中栏插入分界线。
- **事件**：`term.transcript { terminalId, path, entries, fromOffset, nextOffset, reset? }`，只发给订阅了该终端会话的流；与现有 `term.snapshot` 一样带序号，缺口时重新拉取当前页。

### 4.4 分页与按需展开

- 打开时只读末尾一页（按字节倒读完整行，默认最近 200 个条目，`GET /terminals/:terminalId/conversation`）；向上滚动加载更早的（`?before=<offset>`）。
- 工具结果全文、图片、长正文按偏移按需取（`GET /terminals/:terminalId/conversation/item?offset=`），读出那一行再取对应部分。几十 MB 的会话记录也只读需要的部分。

## 5. 实时层：屏幕

### 5.1 取什么

只取会话记录里还没有的进行中内容，来自后端 `vt100` 屏幕（不是前端 xterm）：

- **转圈行**：动词、耗时、token 数与阶段（Claude Code 如 `✢ Envisioning… (17s · ↓ 1.8k tokens · still thinking)`，已在 `claudeTui.rs` 实测记录）。
- **运行中工具**：最近一个还没有结果的 `tool_use` 在屏幕上的运行输出尾部（如 Bash 的最后几行）。
- **未完成正文 / 思考**：CLI 已画到屏幕、会话记录里还没有的文字（是否存在以 TV0 实测为准，§5.4）。
- **待办清单**等 CLI 在动态区画的状态块。

### 5.2 边界与提取

- 实时区 = 「最近一次会话记录追加之后发生变化的行」∩「输入框与转圈行之上的动态区」。变化行由 `agentCtx.rs` 的行跟踪给出，输入框与转圈行由适配器的屏幕特征定位；全屏模式与 tmux 回滚模式下同样按此取（回滚模式中暂停，沿用 `tracker.rs`）。
- 提取为纯文本行：去掉 TUI 装饰（`⏺`、`⎿`、缩进、框线），把 CLI 自己折行的段落按宽度启发式接回。不保证与最终正文逐字一致，只作临时显示。
- 适配器 `Patterns` 增加实时区所需的屏幕特征（新文件 `liveRegion.rs` 负责提取，各适配器只提供模式串）。

### 5.3 推送与合成

- 事件 `term.live { terminalId, seq, live }`，`live` 为 `{ spinner?, tool?, text?, todo? }` 或 `null`（空闲）。按约 60 ms 节流、只在内容变化时发，走现有事件流的合批。
- 中栏把实时块固定在列表末尾，用现有 `live` 行样式（`rowPulse`、`shimmer`、流式 Markdown）。会话记录到达时，按规范化文本（去 Markdown 符号与空白）比对，被覆盖的实时内容立即移除；工具结果到达即结束运行中工具块。

### 5.4 流式能力边界

| 内容 | 中栏延迟 | 来源 |
| --- | --- | --- |
| 已完成的思考、正文、工具调用 | 内容块结束后约 0.1 s 内（`tail -F` + 事件合批） | 会话记录 |
| 工具结果 | 工具结束后约 0.1 s 内 | 会话记录 |
| 转圈、耗时、token 数、运行中命令输出 | 约 60 ms | 屏幕 |
| 正文逐字 | 只在 CLI 把未完成正文画到屏幕上时有；不画则按内容块整段出现 | 屏幕 |

Claude Code 交互界面目前观察到的是转圈行实时刷新 token 数，正文倾向于在内容块结束后整段出现，以 TV0 实测为准。Codex 交互界面会边生成边把正文按行画出来，预计能逐行流式。这也是同类产品的上限：它们读的也是同一份会话记录。

## 6. 中栏视图与输入

### 6.1 入口与绑定

- 右栏远程终端的会话横条上，运行 `claudeCode` / `codex` 的终端标签可「在中栏打开」，中栏切到该终端会话；中栏打开某终端会话时，右栏远程面自动选中同一终端。
- 新建入口与左栏列法见 §10 待决项 Q1、Q2。
- 终端结束后中栏保留只读视图，可「继续」：在同一远端目录开新终端，以 `claude --resume <会话号>` / `codex resume <会话号>` 接回（TV5）。

### 6.2 行渲染

- 把 `acpConversation.vue` 里的行（用户气泡、正文、思考、工具、工具组、时间线）与 `acpToolStep.vue`、`acpRow.scss` 抽到公共目录 `src/rows/`，`agy` 与终端视图共用，保证三种来源长相一致（沿用「思考 / 工具 / 时间线同一种行」的既有约定）。
- 正文里的远端路径复用终端的路径识别（`terminalPaths.ts`），Ctrl / ⌘ 点击在远程文件查看器里打开。

### 6.3 输入框（`TV-D5`）

- 新路由 `POST /terminals/:terminalId/compose`（严格本机），动作与 `vpsTerminalSend` 相同（`message`、`files`、`command`、`key`、`queue`），走 `sendPipeline.rs`，以真人身份写入；Harness 接管中则先收回再发送，Harness 当前工具调用收到 `CONTROL_RECLAIMED`。
- 工作中发送：按 CLI 的排队行为（Claude Code 回车即排队并写 `queue-operation`）显示「排队中」，进会话后消失。
- 停止按钮发 `Escape`；斜杠命令原样作为 `command` 发送；附件走现有上传（图片核对 `[Image #n]`）。
- 终端输入框里已有半句时返回 `PROMPT_NOT_EMPTY`：中栏提示并提供「清空终端输入框后发送」或「去终端」，清空用的按键以 TV0 实测为准。
- 草稿按终端记在本机（同 `acpDrafts.ts`），不含会话内容。

### 6.4 对话框卡片（`TV-D6`）

- `permission`：卡片显示待批的工具（取最近一个无结果的 `tool_use`）与屏幕上解析出的选项（如「1. Yes」「2. Yes, and don't ask again …」「3. No, and tell Claude …」）。点选时带上适配器给的对话框稳定指纹，后端核对画面未变后再发对应按键，变了返回 `DIALOG_CHANGED` 并刷新卡片。真人在中栏点选就是主人本人作答，满足 `DialogKind::needsOwner`。
- `trust`、`signIn`、`onboarding`、`resume`、`unknownDialog`：只显示「请在右侧终端完成」，点一下聚焦终端。
- Claude Code 的多选提问类菜单先按 `unknownDialog` 处理，TV5 再做成表单。

### 6.5 输入框状态条

- 显示模型、思考强度、权限模式与上下文用量（取自 §4.2 的 `meta`；权限模式另以终端页脚为准），会话标题取 `ai-title`。
- 首期只显示，点一下聚焦终端；TV5 再做切换：权限模式发 `Shift+Tab` 并核对页脚，模型发 `/model`。
- 样式沿用 ACP 输入浮岛（模型图标、思考滑块只读态），不另做控件。

## 7. 终端观感（`TV-D8`）

现状：`terminalView.vue` 字号固定 13，字体取 `--uiFontMono`，没有留白与行高设置。改进项：

- **字号**：终端聚焦时 Ctrl / ⌘ + `=` / `-` / `0` 调整，「⋯」菜单里也有；全局记住（`localStorage` 的 `coda.harness.terminalFontSize`，11–24）；改字号后重新适配尺寸、同步 PTY 大小。
- **留白**：屏幕四周按 D70 排版留 12px，适配尺寸时扣掉。
- **行高与字形**：行高约 1.15，保留 `customGlyphs` 让框线连贯，开 `rescaleOverlappingGlyphs` 防止宽字形溢出。
- **中文等宽回退**：终端字体栈在拉丁等宽字体之后接中文等宽字体（如更纱黑体 Mono，未安装时用系统中文字体），保证中英 2:1 对齐。
- **底板**：评估终端底板与停靠卡同色、去掉内框，滚动条改细的悬浮样式；颜色只用设计 token，不加阴影与描边。
- 用户自己的 Claude Code `statusLine` 等界面由 CLI 自己画，Coda 不另做。

## 8. 安全与隐私

- **只读定位到的文件**：跟读与按需读取只接受 `tracker.rs` 定位到、且在 CLI 会话目录下的路径（§4.3）。
- **不落本机**：会话内容只在内存里按终端有界缓存（默认最多 2000 个条目，超出丢最旧的），关掉中栏即释放；不写本机磁盘，不进日志。
- **渲染安全**：经宿主 `messageMarkdown`（`remote-images=false`），HTML 不执行；网址走现有 `openRemoteUrl` 确认；图片只在点开时经路由取 base64 内容并限制大小。
- **路由守卫**：新路由与现有 68 条一样登记 `relayLocalOnly` / `pairedLocalOnly` 并过严格本机守卫，远程中继与配对设备不可用。
- **污点不变**：中栏内容不进本机模型上下文；Harness 读远端会话仍只经 `vpsAgentTranscript` 并按原规则带污点。
- **控制权**：中栏发送与真人按键同权，不能绕过 Harness 接管的收回语义，也不会替 Harness 免授权卡。

## 9. 接口与实施登记清单

- **契约**：`packages/contracts/src/harnessRemote.ts` 与 `crates/codaHarness/src/remote/api.rs` 逐字段新增条目类型、`term.transcript`、`term.live`、`compose` 请求与错误码 `DIALOG_CHANGED`；订阅请求增加 `conversation` 选项。
- **后端**：`remote/transcriptView.rs`（展示级映射）、`transcriptTail.rs`（跟读与订阅）、`liveRegion.rs`（实时区提取）、`hubConversation.rs`（分页、按需取、compose），`connection.rs` 新增 `Tail` 流类别；`crates/codaRuntime/src/routes/harnessRemote/` 新增 3 条路由并登记守卫。
- **前端**：`src/term/`（`termSession.ts` 存储与合成、`termConversation.vue`、输入框与状态条）、`src/rows/`（从 `acp/` 抽出的公共行），`harnessPage.vue` 中栏切换与绑定，`remote/terminalView.vue` 与 `terminalTheme.ts` 观感。
- **宿主契约**：预计不升 `harnessHostVersion`（只用现有 `remote` 桥）；若左栏合流需要宿主参与，再按 §10 Q2 评估。
- **文档**：实施时同步 `crates/codaHarness/readme.md`、`packages/harness/readme.md`、[`harnessRemoteDesign.md`](./harnessRemoteDesign.md) §5 的指引与 `docs/docMap.md` 状态。

## 10. 待决项（待维护者拍板）

| 编号 | 问题 | 选项 | 建议 |
| --- | --- | --- | --- |
| Q1 | 新建入口 | A：中栏顶栏内核切换加第三段「远程」，草稿态选主机、远端目录（默认取当前工程同步绑定）与 CLI 后开新终端并绑定；B：只从终端标签「在中栏打开」 | A + B 都做 |
| Q2 | 左栏怎么列 | A：只列当前开着的 CLI 终端会话（带运行状态标记）；B：同时列远端历史会话记录（读远端会话目录） | 首期 A，B 放 TV5 |
| Q3 | 右栏 | A：中栏打开终端会话时右栏自动切到同一终端并保持可见；B：允许收起右栏只看中栏（PTY 保持上次尺寸） | A 为默认，也允许 B |
| Q4 | 实时块显示什么 | A：只显示转圈行与运行中工具输出，正文等会话记录；B：额外显示从屏幕提取的未完成正文 | 视 TV0 实测：CLI 画了就 B，没画就 A |
| Q5 | Codex 范围 | A：与 Claude Code 同期；B：Claude Code 先行，Codex 在 TV5 | B |

## 11. 分期与验证

| 阶段 | 内容 | 完成标准 |
| --- | --- | --- |
| **TV0 实测与契约** | 在一次性 HOME 与受管 tmux 下实测 Claude Code 2.1.339 与 Codex 当前版：会话记录写入时机、屏幕是否画未完成正文 / 思考、权限菜单选项与按键、排队与清空输入框按键、`/clear` 与 `/resume` 换文件、后台任务记录；产出脱敏夹具（屏幕快照 + JSONL）与契约草案 | 夹具入库、§5.4 与 §10 Q4 有结论；实测需要已登录的 CLI，会消耗少量用量，由维护者执行或单独授权 |
| **TV1 终端观感** | §7 全部 | 浅深两模式下字号调整、留白、中文对齐与底板实机可用；只改前端，可先于其他阶段合入 |
| **TV2 结构层** | 展示级映射、跟读通道与轮询兜底、`term.transcript`、分页与按需取 | 夹具单元测试通过；在测试 sshd 上对真实会话记录增量推送、换文件与断线重连不丢不重 |
| **TV3 中栏视图与输入** | 公共行组件、终端会话视图、`compose`、排队、停止、附件、`PROMPT_NOT_EMPTY`、入口与左栏（按 Q1–Q3） | 中栏与终端内容一致；中栏发送一次送达并核对；Harness 接管中从中栏发送即收回 |
| **TV4 实时层** | `liveRegion.rs`、`term.live`、实时块与替换 | 工作中实时显示转圈、耗时、token 数与运行中命令输出，会话记录到达后无残留、无重复 |
| **TV5 卡片、模式与历史；Codex** | 权限卡片与指纹核对、状态条切换、提问菜单表单、子代理展开、远端历史与续接、Codex 验收 | 权限菜单在中栏作答与终端作答等效且画面变化时拒绝；Codex 达到 TV2–TV4 同等标准 |

每段合入前同步最新 `dev`，按 `CONTRIBUTING.md` 写明验证方式与边界，以 merge commit 合入。
