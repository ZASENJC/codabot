# Coda Harness 远程终端会话视图立项设计（TV0–TV6）

> 状态（2026-12-08）：**TV0–TV5 已合入 `dev`，待实机验收（TV0.4）**；同日增补直接切换模型与思考强度、提示不进会话、会话历史保留与续接、输入浮岛与 `agy` 统一（`TV-D14`～`TV-D17`），待实机验收；2026-12-10 增补空闲终端自动结束、从历史会话打开终端、中栏会话记录缓存到本机并可离线查看（`TV-D18`～`TV-D20`，`TV-D20` 取代 `TV-D7` 的「内容不落本机」），待实机验收；TV6（Codex）未开始；实施记录见 §14。立项分支 `plan/harnessTermView` 已随 `336e2a4b` 合入 `dev` 并删除。TV0.1 的 5 项待决已由维护者拍板并写入 §1.4（`TV-D10`～`TV-D13`），拍板记录见 §10。MVP 为 TV0–TV4：只做 Claude Code、只做由中栏新建的远程会话。本文只写「在中栏以对话形式查看并操作远程终端里的 Claude Code」这一项增量：远程侧边栏、原生 TUI 操控与人机同控以 [`harnessRemoteDesign.md`](./harnessRemoteDesign.md) 为准；中栏内核切换与行样式以 [`harnessAcpDesign.md`](./harnessAcpDesign.md) 为准；视觉以 [`designSystem.md`](./designSystem.md) §11.11 为准。

## 1. 目标与决策

### 1.1 背景

业内已有「中栏对话 + 右栏终端」的双视图编程工作台：右栏跑原版 `claude` 交互界面，中栏把同一个会话画成带 Markdown、可折叠工具组、模型与权限状态的对话。它的中栏不是截取终端字符，而是读 CLI 自己写下的会话记录（JSONL）重新渲染，所以两边措辞不同（中栏「Ran 2 commands」，终端「Ran 2 shell commands」），内容同源。

Coda Harness 的特色是**远程终端**：主力 CLI Agent 跑在 VPS 的受管 tmux 里，本机侧边栏看终端、管同步与联调。本立项在中栏顶栏的内核切换里加入 Claude Code（下称 CC）：MVP 中，选 CC 内核新建的会话跑在远程终端的原生 TUI 里，中栏看到的就是这个远程会话，并尽可能做到流式。

### 1.2 目标（MVP）

- **中栏 CC 内核**：顶栏内核切换加入 CC；草稿态选远程主机与远端目录，发出第一条消息即在该主机开远程终端、启动 CC 并绑定。
- **中栏即远程会话**：中栏以对话形式展示同一会话（正文 Markdown、思考、工具调用与结果、差异、图片、压缩分界、耗时），与右栏终端同步。
- **尽可能流式**：已完成的内容块写进会话记录后立即出现在中栏；还没写进会话记录的进行中内容（转圈行、耗时与 token 数、运行中工具的输出，以及 CLI 已画到屏幕上的未完成正文）从屏幕实时层推到中栏，会话记录一到即替换。
- **中栏能操作**：输入框发消息、斜杠命令、附件，中断、排队；对话框出现时提示并一键跳到终端作答。终端始终可以直接用。
- **终端更好看**：字号可调、留白、行高、中文等宽回退、与面板融为一体的底板。

### 1.3 不做的事

- **无头模式（硬性）**：任何阶段都不用 `claude -p`、`--output-format stream-json`、Agent SDK 或 `codex exec --json` 另起会话，只经原生 TUI（沿用 `H-D13`）。
- **MVP 不做本机**：本机 CC 内核（像 `agy` 那样在顶栏切换，在本机跑原版 TUI，并用 Coda 里的代理模型对话）是 MVP 之后的方向（§12），MVP 只做远程。
- **远程会话不截获模型流量**：不在远端设代理、不读 CLI 的凭据或网络流。所以 CLI 自己不往屏幕上逐字画正文时，远程会话的中栏也做不到逐字（§5.4）。
- **替代终端**：中栏是同一会话的视图和输入口，终端里的原生 TUI 始终是唯一会话。
- **喂给本机模型**：中栏内容只给真人看，不自动进入 `codacli` 或 `agy` 的上下文（读远端会话记录给模型仍只经 `vpsAgentTranscript`，污点规则不变）。
- **MVP 范围外**：接入已有终端或手动启动的 CLI、远端历史会话与续接、权限菜单卡片作答、模型与权限模式切换（TV5），Codex（TV6）。

### 1.4 已定决策

| 编号 | 议题 | 决定 | 落实章节 |
| --- | --- | --- | --- |
| `TV-D1` | 只用 TUI，MVP 做远程 | 不用无头模式，只经原生 TUI；MVP 只做远程终端（SSH + 可选受管 tmux），本机 CC 内核在 MVP 之后 | §1.3、§12 |
| `TV-D2` | 单一会话 | 终端里的原生 TUI 是唯一会话；中栏只读它的会话记录与屏幕、只经发送流水线向它输入，不另起进程 | §3 |
| `TV-D3` | 双源合成 | 结构化内容取自 CLI 自己的会话记录（结构层），进行中的内容与状态取自后端屏幕模型（实时层）；中栏把实时块放在末尾，对应的会话记录条目到达即替换 | §4、§5 |
| `TV-D4` | 流式目标与边界 | 会话记录按内容块即时推送（`tail -F` 流为主、轮询兜底），实时层按约 60 ms 节流推送；逐字正文只在 CLI 自己画到屏幕上时提供 | §4.3、§5 |
| `TV-D5` | 中栏输入是真人输入 | 中栏输入框等同真人在终端里打字：走发送流水线（清洗、分段粘贴、回显与会话记录核对），不弹借用卡；Harness 接管中时从中栏发送即收回控制权（与真人按键收回一致） | §6.4 |
| `TV-D6` | 对话框 | MVP 中对话框出现时，中栏显示「需要在终端作答」并一键打开右栏到该终端；权限菜单的中栏卡片作答放 TV5 | §6.5 |
| `TV-D7` | 内容不落本机（已由 `TV-D20` 取代） | 原定会话记录内容只在内存里有界缓存、不写本机磁盘，本机只存会话索引；2026-12-10 起中栏会话的记录按 `TV-D20` 缓存到本机。渲染走宿主 `messageMarkdown`，远端图片不自动加载，网址走现有打开确认（不变） | §6.2、§8 |
| `TV-D8` | 终端观感 | 字号可调并记住、四周留白、行高、中文等宽回退、底板与停靠卡融为一体，只改前端，可单独先合入 | §7 |
| `TV-D9` | 落地方式 | 立项分支 `plan/harnessTermView`，按阶段合入 `dev`，不设预览开关，合入即默认开放 | §11 |
| `TV-D10` | 顶栏内核切换条（Q1） | 切换条为 `[ Coda \| Antigravity 标志 \| Claude Code 标志 ]`：除 Coda 用文字外，其他内核一律只显示图标标志（悬停与读屏给全名）；CC 是独立内核 `tui:claudeCode`，MVP 中新建的就是远程会话 | §6.1 |
| `TV-D11` | MVP 会话范围（Q2） | MVP 只做由中栏 CC 内核新建的远程会话；左栏只列本工程里这样新建、终端仍开着的会话；接入已有终端与远端历史放 TV5（「只列开着的」已由 `TV-D16` 改为终端结束后保留） | §6.2 |
| `TV-D12` | 右栏跟随（Q3） | 中栏切到某个 CC 会话时，右栏远程面正开着终端视图就自动切到该会话的终端；右栏收起或在看文件 / 检视时不动它 | §6.3 |
| `TV-D13` | 实时块正文（Q4）与范围（Q5） | TV0 实测 CC 会画未完成正文，实时块显示它，会话记录到达后替换；MVP 只实现 CC，Codex 在 TV6 | §5.4、§11、§13 |
| `TV-D14` | 模型与思考强度 | 会话中从输入浮岛直接切换：后端自己发 `/model`、按名称把高亮移到目标、用 `←` / `→` 把思考强度调到目标、核对后按 `s`（只改本会话），出错按 `Esc` 关掉；绝不回车（会存成新会话的默认值），也不用 `/effort`（同样会存成默认值）。新建与续接时可选模型与思考强度，作启动参数 `--model` / `--effort` | §6.6 |
| `TV-D15` | 提示不进会话 | 切换模型、思考强度等只改设置的命令与它们的输出、转圈行下的 `Tip:` 提示、会话记录里的 `informational` 系统提示（用法提示、插件公告等），都不进中栏会话；模型与强度的变化折进状态，立即显示在输入浮岛上 | §4.2、§5.2、§6.6 |
| `TV-D16` | 会话历史保留与续接 | 终端结束（右栏关掉、CC 退出、远端 tmux 会话已不在）不从左栏移除：会话记录按索引只读，发消息或「继续会话」即在原主机与目录 `--resume` 续接，左栏仍是同一个会话；只有左栏菜单「删除」才移出索引（终端开着时一并结束），远端会话记录文件始终保留 | §6.2 |
| `TV-D17` | 输入浮岛统一 | CC 的输入浮岛与 `agy` 同一结构、同一套样式与展开 / 收起（与 Coda Harness `messageInput.harnessSurface` 一致）：`+` 菜单、模型弹层、思考强度滑块、上下文用量、权限模式图标菜单、发送 / 停止按钮簇；样式与展开逻辑抽成两个内核共用的一份 | §6.4、§6.6 |
| `TV-D18` | 空闲终端自动结束 | 按主机设置（缺省 2 小时，可关）：本机接着的远程终端屏幕内容不变、也没有输入、改尺寸与接回超过时长，且确认没在干活才结束——Harness 没在接管；CLI 空闲、输入框里没有没发出的草稿、页脚没有后台任务；远端进程树确认没有别的作业（普通 shell 停在提示符），取不到或看不懂按忙；等人作答的对话框不结束。受管 tmux 终端连同远端会话一起结束，普通终端关闭；中栏会话结束前先同步本机缓存，左栏照常保留、可续接 | §6.2 |
| `TV-D19` | 从历史会话打开终端 | 左栏远程 TUI 会话的菜单与已结束会话的横幅、`+` 菜单都有「打开终端」：终端还开着就在右栏切到它；已结束就在原主机与目录续接（CC `--resume`、`agy --conversation`）后在右栏打开新终端，中栏仍是同一个会话 | §6.2 |
| `TV-D20` | 中栏会话缓存到本机 | 由中栏打开、入了本机索引的远程会话，会话记录增量缓存到本机（展示级条目，与远端分页同形）；主机没连上或远端读不到时按缓存只读分页，中栏标明在看本机缓存与同步时间。远端终端结束、tmux 会话没了、主机离线都还能看；左栏删除会话、删除主机时一并删；未入索引的远端历史不缓存 | §6.2、§8 |

## 2. 现状与可复用件

| 能力 | 现有实现 | 本立项怎么用 |
| --- | --- | --- |
| 远程终端与屏幕模型 | `remote/terminal.rs` 的 `PtyHub`（唯一应答者、`vt100` 屏幕、2000 行回滚）、`stream.rs`（约 16 ms 合批的多路复用事件流） | 实时层从同一个屏幕模型取数，经同一条事件流推送 |
| 开终端与启动 CC | 远程面板新建终端（`launch: claudeCode`，以 `--session-id` 启动）、主机连接流程、受管 tmux 持久化与断线接回 | 中栏新建会话复用 |
| 适配器与状态 | `adapter.rs`、`claudeTui.rs`、`tracker.rs`、`agentCtx.rs`（空闲 / 工作中 / 等人、对话框种类与稳定指纹、变化行跟踪） | 中栏的工作中状态、对话框提示与实时块边界 |
| 会话记录 | `transcript.rs`（定位、按偏移增量读取、Claude / Codex 规范化） | 定位与增量读取直接复用；规范化另写展示级映射（§4.2） |
| 发送 | `sendPipeline.rs`、`keys.rs`（清洗、分段 bracketed paste、回显与会话记录核对、重按回车、对话框代批防护、语义按键表、`PROMPT_NOT_EMPTY`） | 中栏输入框 |
| 控制权 | `terminal.rs` 的我控制 / Harness 接管、`ControlLease` 与真人收回 | 中栏发送按真人输入处理 |
| 上传 | `uploads.rs`（截图与文件上传、`[Image #n]` 核对与三级清理） | 中栏附件 |
| 流式通道 | `execStream.rs`（长时流式 `exec`，现有 `Watch` / `Bulk` 两类配额） | 新增一类给会话记录跟读（§4.3） |
| 中栏内核切换与行样式 | `harnessPage.vue` 的 `kernelSwitcher`（现为文字 `Coda` / `Antigravity`）；`acp/acpConversation.vue`、`acpToolStep.vue`、`acpToolMeta.ts`、`acpRow.scss`（思考、工具、时间线同一种行，`live` 块带流式 Markdown） | 切换条图标化并加 CC 段；行抽成公共组件，`agy` 与 CC 共用（§6） |
| 标志 | `acp/antigravityLogo.svg`；已有依赖 `@lobehub/icons-static-svg` 含 `claudecode` 图标 | 切换条与左栏标记 |
| 前端终端 | `remote/terminalView.vue`（xterm 6、WebGL、Unicode 11）、`terminalTheme.ts` | 观感改进（§7） |

## 3. 总体结构

```mermaid
flowchart LR
  subgraph VPS
    tui["Claude Code 原生 TUI（受管 tmux）"]
    jsonl["会话记录 JSONL"]
    tui --> jsonl
  end
  subgraph Rust["coda-harness（本机）"]
    pty["PtyHub + vt100 屏幕"]
    live["实时层：liveRegion"]
    tail["结构层：transcriptTail + transcriptView"]
    send["sendPipeline（真人输入）"]
    index["CC 会话索引（元数据）"]
  end
  subgraph Front["@coda/harness"]
    term["右栏 terminalView"]
    conv["中栏 CC 内核视图"]
  end
  tui -- PTY --> pty
  jsonl -- "tail -F 流 / 轮询" --> tail
  pty --> live
  pty -- "term.output" --> term
  live -- "term.live" --> conv
  tail -- "term.transcript" --> conv
  conv -- "compose" --> send --> pty
  conv -- "新建" --> index
```

- 每个由中栏 CC 内核新建的远程终端对应中栏的一个 CC 会话，会话号就是启动时传给 CC 的 `--session-id`。
- 中栏订阅该终端时，后端才开始跟读它的会话记录并计算实时层；没人看时只保留现有的适配器跟踪。
- 右栏照常显示同一终端。两边共用后端的同一个 PTY 与屏幕模型，不会多开进程。

## 4. 结构层：会话记录

### 4.1 实测事实（Claude Code 2.1.339，本机会话记录，2026-12-08）

- 每条 `assistant` 记录只含**一个**内容块（`thinking`、`text` 或 `tool_use`），同一次模型回复按块拆成多条、共用同一个 `message.id`。所以内容块一结束就能读到，不必等整轮结束。
- `user` 记录里带 `tool_result`，与 `tool_use` 按 id 配对；`toolUseResult` 带结构化结果（如编辑差异）。
- 还有 `permission-mode`、`effort`、`ai-title`（会话标题）、`last-prompt`、`queue-operation`（排队消息）、`system` 的 `turn_duration`（「Baked for 1m 19s」）与 `compact_boundary`、`pr-link`、`file-history-*` 等二十多种记录类型。格式是 CLI 内部格式、随版本变化，解析一律宽容：未知类型跳过、坏行跳过，偏移只前进到完整行末尾（沿用 `transcript.rs`）。
- 正文不逐字写入会话记录。逐字内容只可能来自屏幕（§5）。

### 4.2 展示级映射

现有 `TranscriptEntry` 是给模型看的摘要（正文截到 4000 字、工具摘要 120 字、结果 1200 字，丢弃思考），不改它。另写 `transcriptView.rs`，产出给中栏的条目，每条带来源字节偏移 `offset`：

| 条目 | 来源 | 展示 |
| --- | --- | --- |
| `user` | `user` 文本与图片块（去掉 `isMeta`；自动解包 CC 为折叠粘贴写入的成对 `<pasted_content id="…">` 标签及首尾多余空行，同时保留正文内提及的字面量） | 用户气泡；图片显示占位，点开再取（§4.4） |
| `text` | `assistant` 的 `text` 块 | Markdown 正文 |
| `thinking` | `assistant` 的 `thinking` 块（为空或被遮蔽时只显示「思考」与时长） | 折叠的思考行 |
| `tool` | `tool_use` + 配对的 `tool_result` / `toolUseResult` | 工具行（标题、目标、状态、差异统计），结果正文截断，展开再取全文；相邻同类工具合成「Ran N commands」类工具组 |
| `subagent` / `taskNotification` | CC 的 `Task` / `Agent` 工具、后台 `Bash` 与 `<task-notification>`；`agy` 的 `invoke_subagent`、后台 `run_command` / `schedule`、`manage_subagents` / `manage_task` 与 `SYSTEM_MESSAGE` | 不直接把通知正文塞进消息流或排队列表；统一收进输入框上方的固定任务状态槽（运行中就地展示实时动作与耗时，结束后收敛为摘要条），点击展开列表或打开详情弹窗（含返回结果、按偏移补取全文与实时同步的子代理会话记录） |
| `divider` | `compact_boundary`、`/clear` 或 `/resume` 换文件 | 分界线 |
| `turnEnd` | `turn_duration` | 回合耗时 |
| `meta` | `permission-mode`、`effort`、`message.model`、最后一条 `usage`、`custom-title` / `ai-title`（`custom-title` 优先于 `ai-title`），以及 `/model`、`/effort` 输出里的新模型与强度 | 不入列表，汇总成输入框状态条与会话标题（§6.6） |
| `queued` | `queue-operation` | 排队中的消息，正式进会话后消失 |

`/model`、`/effort`、`/fast` 等只改设置的命令与紧跟的输出不显示（`TV-D15`，前端合成消息时去掉，输出本身也认得出）；`system` 记录里 `informational` 一类（用法提示、插件已装好、空闲时已压缩等）不映射，`warning` 与 `api_error` 照常作提示条。

映射接口按「格式」分开实现，TV6 加 Codex 时只加一个格式。

### 4.3 增量推送

- **跟读通道与内存热缓存**：每个被订阅的会话记录开一条长时 `exec` 流 `tail -c +<偏移> -F <路径>`（GNU、BusyBox 与 BSD `tail` 均支持；GNU 用 inotify，延迟在毫秒级），无人订阅后保留 20 秒宽限期（与实时层共用，宽限期内切回立即复用不重建通道）。`connection.rs` 新增流类别 `Tail`，每主机最多 4 条，不挤占终端、同步与短命令。超出配额或远端 `tail` 不可用时，退回经现有 `exec` 按偏移轮询：工作中 500 ms、空闲 2 s。后端同时为活跃跟读终端维护有界纯内存热缓存（至多 16 个终端、每终端最近 300 条，热缓存本身只在内存；中栏会话的本机磁盘缓存是另一层，见 `TV-D20`），仅当活跃 `tail -F` 无缺口紧跟时允许首屏或 `?after=` 零 SSH 命中。
- **路径只认定位结果**：只跟读 `tracker.rs` 定位到的会话记录，且路径必须落在 `~/.claude/projects/` 下，不能借此读远端任意文件。
- **换文件**：`/clear`、`/resume` 或重启 CLI 后定位到新文件时，停旧流开新流，事件带 `reset` 与新路径，中栏插入分界线。
- **事件**：`term.transcript { terminalId, path, entries, fromOffset, nextOffset, reset? }`，只发给订阅了该终端会话的流；与现有 `term.snapshot` 一样带序号，缺口时重新拉取当前页。

### 4.4 分页与按需展开

- 打开时只读末尾一页（首屏默认最近 60 个条目，向上翻页按 150 条，`GET /terminals/:terminalId/conversation`；首次拉末页一次往返合并 `wc -c` + 末尾 512 KiB 读取 + `gzip -1` 压缩传输，续读按块长加倍倒扫）；向上滚动加载更早的（`?before=<offset>`）；切回已载入会话、事件流重连或推送出现偏移缺口时，前端保留现有列表不闪加载态，改为通过 `?after=<offset>` 增量追平（后端命中内存热缓存时零 SSH 直接返回，未命中时单次压缩正向读取增量，文件变短或增量超过 2 MiB 时自动回退返回最新末页）。
- 工具结果全文、图片、长正文按偏移按需取（`GET /terminals/:terminalId/conversation/item?offset=`），读出那一行再取对应部分。几十 MB 的会话记录也只读需要的部分。

## 5. 实时层：屏幕

### 5.1 取什么

只取会话记录里还没有的进行中内容，来自后端 `vt100` 屏幕（不是前端 xterm）：

- **转圈行**：动词、耗时、token 数与阶段（如 `✢ Envisioning… (17s · ↓ 1.8k tokens · still thinking)`，已在 `claudeTui.rs` 实测记录）。
- **运行中工具**：最近一个还没有结果的 `tool_use` 在屏幕上的运行输出尾部（如 Bash 的最后几行）。
- **未完成正文 / 思考**：CLI 已画到屏幕、会话记录里还没有的文字（是否存在以 TV0 实测为准，`TV-D13`）。
- **待办清单**等 CLI 在动态区画的状态块。

### 5.2 边界与提取

- 实时区 = 「最近一次会话记录追加之后发生变化的行」∩「输入框与转圈行之上的动态区」。变化行由 `agentCtx.rs` 的行跟踪给出，输入框与转圈行由适配器的屏幕特征定位；全屏模式下同样按此取，tmux 回滚模式中暂停（沿用 `tracker.rs`）。
- 提取为纯文本行：去掉 TUI 装饰（`⏺`、`⎿`、缩进、框线），把 CLI 自己折行的段落按宽度启发式接回。不保证与最终正文逐字一致，只作临时显示。
- 适配器 `Patterns` 增加实时区所需的屏幕特征（新文件 `liveRegion.rs` 负责提取，适配器只提供模式串）。
- 实现（TV4）：不依赖变化行跟踪，按屏幕结构取——输入框上分隔线以上，自下而上先收排队块（`❯ 文字` + `⎿  Queued`），第一条非排队的 `❯` 用户行之后为当前回合；回合里只取最后一个进行中的块（`●` 起头的正文，或 `⎿` 行及其上一行说明构成的工具；`● Background command …`、`● Agent "…" completed` 等后台任务提示行不作为正文），遇到回合结束行（`✻ … done`）即无进行中块；回合开头已滚出屏幕时整屏续行按正文。正文按「上一行写满即软折行」接回（CJK 不加空格）。受管 tmux 客户端本身画在备用屏上，所以不以 `alternateScreen` 排除；tmux 回滚模式中保持上一次结果。转圈行之下到输入框之间是转圈行自己的附注（`⎿  Tip: …` 提示等），一概不取（`TV-D15`）。终端页脚上的运行中后台任务 / 子代理计数片段（如 `1 shell`、`2 local agents`、`2 subagent(s)`）随实时层带到 `live.background`，`agy` 输入框下方状态槽里的实时子代理 / 后台任务行（类型、角色、当前动作与耗时）随实时层带到 `live.tasks`，输入框定位同时跳过该状态槽以保持空闲 / 工作中判定准确。

### 5.3 推送与合成

- 事件 `term.live { terminalId, seq, live }`，`live` 为 `{ spinner?, tool?, text?, todo? }` 或 `null`（空闲）。按约 60 ms 节流、只在内容变化时发，走现有事件流的合批。
- 中栏把实时块固定在列表末尾，用现有 `live` 行样式（`rowPulse`、`shimmer`、流式 Markdown）。会话记录到达时，按规范化文本（去 Markdown 符号与空白）比对，被覆盖的实时内容立即移除；工具结果到达即结束运行中工具块。

### 5.4 流式能力边界

| 内容 | 中栏延迟 | 来源 |
| --- | --- | --- |
| 已完成的思考、正文、工具调用 | 内容块结束后约 0.1 s 内（`tail -F` + 事件合批） | 会话记录 |
| 工具结果 | 工具结束后约 0.1 s 内 | 会话记录 |
| 转圈、耗时、token 数、运行中命令输出 | 约 60 ms | 屏幕 |
| 正文逐字 | 只在 CC 把未完成正文画到屏幕上时有；不画则按内容块整段出现 | 屏幕 |

TV0 实测（§13）：CC 会把正在生成的正文逐行画到屏幕上，比会话记录早约 3–5 秒；画正文期间转圈行不显示。所以实时块显示屏幕上的未完成正文（`TV-D13` 已定），会话记录到达后替换。同类产品只读会话记录，正文要等内容块结束才整段出现。

## 6. 中栏 CC 内核

### 6.1 顶栏内核切换条（`TV-D10`）

- 切换条为 `[ Coda | Antigravity 标志 | Claude Code 标志 ]`。Coda 保持文字；`agy` 改为 `acp/antigravityLogo.svg`；CC 用 `claudecode` 标志（取自已有依赖 `@lobehub/icons-static-svg`，经宿主 `modelIcon` 或像 Antigravity 那样随包放一份）。标志 16px、与胶囊同高，`title` 与 `aria-label` 给全名（「Antigravity」「Claude Code」）；`agy` 未登录的提示点保留在标志角上。
- 显示规则：`agy` 段沿用「探测到本机 `agy` 才显示」；CC 段常驻（MVP 中即远程，没有主机时草稿态引导添加主机）；只剩 Coda 一段时整条隐藏。滑块、子代理与引导预览下的隐藏规则不变。
- 内核标识新增 `tui:claudeCode`（`HarnessKernelId` 与 `HarnessAgentHistory.kernel`）；与 `agy` 一样单会话固定单内核，草稿态可切，已有会话不可切。
- 顶栏账号额度胶囊：处于 `acp:agy`、`tui:agy` 或 `tui:claudeCode` 时，内核切换条旁展示同高 `26px` 紧凑额度胶囊，点击弹层按需查询账号剩余额度（不后台轮询、不落盘，严格零凭据读取）：`tui:agy` 经 `GET /api/harness/remote/hosts/:hostId/usage?adapter=agy` 通过 SSH `exec` 通道运行 `agy usage --json`（不干扰终端）；`tui:claudeCode` 经 `GET /api/harness/remote/hosts/:hostId/usage?adapter=claudeCode` 先以 `claude auth status --json` 读取非隐私订阅档位，再在空闲且输入框为空、由我控制的远端 CC 终端里按需执行 `/usage` 读屏解析并按 `Esc` 关闭（期间抑制中栏瞬时对话框提示；忙碌、未开终端或遇限流时回退该主机内存缓存并给出提示）。

### 6.2 新建与左栏（`TV-D11`）

- **草稿态**：输入浮岛上方一行选执行位置：远程主机（带连接状态点）与远端目录。目录默认取当前工程在该主机上的同步绑定远端路径，没有就用主机的默认远端目录；可「浏览…」（复用 `dirTreePicker.vue`）。
- **发出第一条**：主机未连接时走现有连接流程（含指纹确认）；在所选目录开新终端（`launch: claudeCode`，持久化按主机偏好，以新的 `--session-id` 启动）；等适配器空闲后经 compose 发出第一条消息并绑定。启动时遇到信任目录、登录、引导等对话框按 §6.5 提示去终端完成，完成后自动发出。
- **会话索引**：本机 `<data>/harness/ccSessions.json` 只记元数据：会话号、适配器（`claudeCode` / `agy`）、主机、终端号、受管 tmux 会话名、远端目录、所属工程目录、创建时间、最近一次启动选的模型与思考强度、`/clear` 后的最新会话号（`lastSessionId`）及是否确认存在可读历史（`hasHistory`），不记任何会话内容。重启 Coda 后受管 tmux 终端接回时，凭索引认回会话；只接回索引里没认领到终端的会话，后端对同一个 tmux 会话的并发接回只开一个终端，远端会话已不在时记为已结束（清掉 tmux 会话名，不再尝试）。
- **左栏**：列本工程下含可读历史的远程 TUI 主会话（`tui:claudeCode` 与 `tui:agy`），带内核标志与运行状态标记（沿用左栏现有的进行中转圈与等人标记），自动过滤无可读历史信息的空对话与远端主会话拉起的子会话。连上远程主机后，前端经 `remoteHistoryScheduler.ts` 按主机与已绑定工作区归组，调用 `POST /hosts/:hostId/cc/history/batch`（缺省 `limit: 10`，返回 `groups`、`hasMore` 与 `durationMs`）默认只读取各已绑定工作区的前 10 条主会话；后端在单次 SSH 内合并扫描一批工作区与多内核（字节预过滤减少 JSON 解析、一次打开只读 `conversation_summaries.db` 按时间倒序流式早停，Claude Code 跳过 `agent-*.jsonl` 与 `isSidechain` / `agentId` 子代理文件并筛掉空文件与仅含元数据/隐藏设置命令的记录，`agy` 按 `parent_conversation_id` / `nesting_depth` / `agent_name` / `conversation_parents` 排除子代理并在 `transcript.jsonl` 与无 Python 回退层双重拦截 `SYSTEM_MESSAGE` 起步且要求存在真实 `USER_INPUT`），并与前端一起根据实时 RTT、SSH 通道余量与请求耗时 EWMA 自适应调节单机/跨主机并发度与分批大小（当前激活工程与用户点击展开优先调度）。左栏每个项目默认仅展示最近 10 条会话，其余折叠，用户点击「展开更多」后再按需读取该工程的其余本机 ACP 与远端主会话。标题优先取远端权威会话标题（Claude Code 严格按 `custom-title` > `ai-title` 并辅以输入框顶分隔线会话名即时同步，`agy` 只读 `conversation_summaries.db` 的 `title`，首屏、终端跟踪与跟读流异步生成时均实时同步至中栏顶栏、左栏与右栏终端标签，不落盘对话正文），缺省回退 `preview` 或首条可读用户消息，还没有时用远端目录名与时间；右栏远端后台受管 tmux 会话亦优先展示索引标题或 CLI 窗格标题。
- **终端结束与未入索引远端历史**（`TV-D16`）：已结束的索引会话与左栏自动发现的远端历史会话均可直接点击只读查看。主机连着时经 `GET /cc/sessions/:sessionId/conversation[?before=&limit=&hostId=&adapter=&cwd=]` 在远端定位会话记录（索引会话用 `lastSessionId`，未入索引的远端历史按查询参数里的 `hostId` / `adapter` / `cwd` 定位）只读分页，不推送也不先开终端；没连上时，入了索引且有本机缓存的会话按缓存离线只读（`TV-D20`），否则提示连接。发消息或「继续会话」即在原主机与目录以 `--resume` / `--conversation` 新开受管 tmux 终端（可带新选的模型与思考强度），后端换掉原条目或新登记索引并沿用标题、创建时间与所属工程；有消息就等就绪后发出。原会话其实还在跑（终端还开着，或 Coda 重启后尚未接回而远端受管 tmux 会话仍在）时不另开，返回 `409`（`CC_SESSION_OPEN` / `CC_SESSION_ALIVE`），免得两个 CLI 写同一份会话记录。左栏菜单「删除」移出索引并在本机记下隐藏名单（`coda.harness.cc.hiddenHistory`），终端开着时一并结束（远端结束失败时条目保留并报错，主机已删除时照常移出），远端会话记录文件保留，仍可在草稿态「历史会话」里续接并自动取消隐藏。
- **空闲自动结束**（`TV-D18`）：主机设置里的「空闲终端自动结束」（`idleCloseMinutes`：缺省 120 分钟，`0` 为不自动结束，接口接受 10 分钟～7 天；界面给 30 分钟、1、2、4、8 小时与 1 天）。后端每分钟巡检本机接着的远程终端，空闲时长取屏幕内容（巡检时比对内容哈希，TUI 原样重画不算变化）与最近一次输入、改尺寸、接回、控制权换手里较近的那个；到点后只在确认安全时结束：终端在运行且没在关闭、Harness 没在接管；CLI 终端还须适配器为空闲、输入框为空（幽灵补全不算）、页脚没有后台任务（等人作答、工作中都不结束）；再经远端进程树核对（`procTree::quietForIdleClose`，只用 POSIX `ps -o pid=,ppid=,args=`，命令失败、输出被截断或缺结束标记、找不到根进程、看不到 PID 1（`hidepid` 之类看不全）一律按忙）：受管 tmux 会话只能有一个窗格；普通 shell（tmux 为窗格进程，普通终端为包装 `sh` 唯一的子进程）须是交互 shell（程序名认得、后面只有选项且没有 `-c`），除 powerlevel10k 的 `gitstatusd` 外没有子进程（前台作业、`&` 后台作业、被 `exec` 换成别的程序或脚本都不算空闲）；CLI 终端里除了通往 CLI 的祖先链与 CLI 自己的后代，不能有别的进程，Claude Code 的后代里还有 Bash 工具命令（`shell-snapshots/snapshot-`）也按忙。Codex 在 TV6 认得后台终端之前不自动结束。普通 shell 敲了没回车的命令行看不出来，会随终端结束；zsh 的 pure 等主题常驻异步子进程时 shell 永远不算空闲（安全方向，不会误杀）。还在干活的过 15 分钟再核对，期间有新动静则重新计时。中栏会话结束前先把记录同步进本机缓存（最多等 60 秒），同步期间屏幕变了或有了输入就不结束。受管 tmux 终端连同远端会话一起结束，普通终端关闭通道；随后广播 `term.idleClosed`（终端、主机、标题、时长，中栏会话带会话号），前端提示「空闲超过 N，已自动结束」。只在 Coda 运行且主机连着时生效；没在本机接着的远端后台受管会话不处理；Coda 重启或接回后重新计时。
- **打开终端**（`TV-D19`）：左栏远程 TUI 会话（CC 与 `agy`）菜单「打开终端」，已结束会话横幅与 `+` 菜单里的「打开终端」，前端 `ccSession.openInTerminal`：终端开着直接用；主机没连上时提示先连接；否则按「继续会话」同一路径续接（遵守 `CC_SESSION_OPEN` / `CC_SESSION_ALIVE`），拿到新终端后在右栏远程面切到它（展开右栏、选中主机与终端）。同一会话同时只续接一次：前端按会话合并正在进行的打开，后端 `ccCreate` 对正在续接的同一会话返回 `409 CC_SESSION_OPEN`。
- **本机缓存**（`TV-D20`）：只缓存入了索引的会话，按远端会话记录文件分开存（`/clear`、`/new` 换文件后只保留最新那份，即 `lastSessionId` 对应的文件）。同步时机：中栏读末页成功后、终端开着且有动静时至多每 2 分钟一次、终端结束后补一次、空闲自动结束前一次；每次从上次缓存到的偏移起经现有 `readRaw` 与展示级映射追平（一次至多读 64 MiB，余下下一轮接着），远端文件变短或换了文件就从头重建，超过 16 MiB 的单行与远端分页一样跳过。读取：主机没连上、或远端定位 / 读取失败时，`GET /cc/sessions/:sessionId/conversation` 与 `?after=` 增量改按缓存切页，响应带 `cachedAt`（上次同步时间，毫秒）；往前翻到缓存还没同步到的位置（末页是从远端读的、缓存还差一段）时报 `409 CACHE_BEHIND`，不跳过中间那段。中栏横幅写明「正在离线查看本机缓存的记录（同步于 …）」，连上后照常读远端并恢复推送（读缓存途中连上的，读完自动向远端追平）。缓存文件只追加完整的行：追加接在记下的有效长度之后，先截掉上次写到一半的残行，写失败也截回；文件被删后不另建缺头的文件，下次从头重建。同一文件同时只有一个同步在写，同步期间又有人要同步时跑完再跑一遍（终端结束后的补同步不会被正在跑的那次吞掉）；同步期间会话或主机被删，写入与删除互斥，删后不会再写回。跳过超长行读的字节不计入单次预算。离线时不能发消息、续接或打开终端。只缓存展示级条目与元数据（单条全文、子代理记录、图片不缓存，离线时点开会报未连接）。

### 6.3 右栏跟随（`TV-D12`）

- 中栏切到某个 CC 会话（或新建完成）时，右栏远程面正开着终端视图，就把它切到该会话的主机与终端；右栏收起、在看文件或在检视面时不动它。
- 从右栏点终端标签时中栏是否跳转，沿用现有规则（默认不跳）。

### 6.4 行渲染与输入框（`TV-D5`）

- 把 `acpConversation.vue` 里的行（用户气泡、正文、思考、工具、工具组、时间线）与 `acpToolStep.vue`、`acpRow.scss` 抽到公共目录 `src/rows/`，`agy` 与 CC 共用，保证几种内核长相一致。
- 正文里的远端路径复用终端的路径识别（`terminalPaths.ts`），Ctrl / ⌘ 点击在远程文件查看器里打开。
- 新路由 `POST /terminals/:terminalId/compose`（严格本机），动作与 `vpsTerminalSend` 相同（`message`、`files`、`command`、`key`、`queue`），走 `sendPipeline.rs`，以真人身份写入；Harness 接管中则先收回再发送，Harness 当前工具调用收到 `CONTROL_RECLAIMED`。发给 Claude Code 的常规多行消息（不超过 80 行且不超过 8000 UTF-16 单元）按行拆成不超 600 单元的短 bracketed paste 并以 `Ctrl+J`（`0x0a`）换行，避免触发 CC 折叠粘贴与 `<pasted_content>` 外部粘贴包裹；同时适配器识别滚动输入框（`─── ↑ N more ───`）与输入框内的多行编号清单，防止回显确认误判。
- 工作中发送按 CC 的排队行为（回车即排队并写 `queue-operation`）显示「排队中」，进会话后消失；停止按钮发 `Escape`；斜杠命令原样作为 `command` 发送；附件走现有上传（图片核对 `[Image #n]`）。
- 终端输入框里已有半句时返回 `PROMPT_NOT_EMPTY`：中栏提示并提供「清空终端输入框后发送」或「去终端」，清空用 `Ctrl+U` 加退格循环（工作中也安全；不用 `Esc`，工作中会打断、空输入框连按两次会打开回退菜单），每轮核对输入框已空。后端按 `vt100` 单元格属性（SGR dim、中性灰前景与首字软件光标）把终端里的幽灵自动补全建议 / 占位文字视为空输入框，不误报 `PROMPT_NOT_EMPTY`，也不会在重按回车或回显确认时将其当成已输入正文；空闲时提取 CC 的幽灵补全（去掉 `↵ send` 等尾注并排除静态占位符）经 `term.live` 的 `suggestion` 同步到中栏输入框内以淡色展示，按 `Tab` 填入。
- 草稿按会话记在本机（同 `acpDrafts.ts`），不含会话内容。

### 6.5 对话框（`TV-D6`）

- MVP：适配器报 `awaitingHuman` 时，中栏末尾显示一行「需要在终端作答」（注明对话框种类，如权限确认、信任目录），按钮打开右栏远程面、切到该终端并聚焦；作答后自动消失。
- TV5：权限菜单在中栏渲染成卡片，选项从屏幕解析，点选时带适配器给的对话框稳定指纹，后端核对画面未变后再发按键，变了返回 `DIALOG_CHANGED`；信任、登录、引导类始终只去终端。

### 6.6 输入框状态条

- 显示模型、思考强度、权限模式与上下文用量（取自 §4.2 的 `meta`；权限模式另以终端页脚为准）。
- MVP 只显示，点一下聚焦终端；TV5 再做切换：权限模式发 `Shift+Tab` 并核对页脚，模型发 `/model`。
- 样式沿用 ACP 输入浮岛（模型图标、思考滑块只读态），不另做控件。
- **增补（`TV-D14`、`TV-D17`）**：输入浮岛与 `agy` 同一结构——左侧 `+` 菜单（添加图片、去终端或继续会话）与模型弹层，右侧 Coda 同款思考强度滑块（`low` / `medium` / `high` / `xhigh` / `max`，另有「默认」）、上下文用量、权限模式图标菜单，右下角发送 / 停止按钮簇；样式与展开 / 收起由 `src/rows/composerStyle.scss`、`src/rows/composerExpand.ts` 与 `agy` 共用。
- 新建与续接：模型与思考强度是启动参数（模型给别名，如选择器里的 `Opus 5.5` 传 `--model opus`，带 1M 上下文的加 `[1m]`；「默认」不传），新建按本工程上次的选择，续接按该会话上次的选择；后端校验取值后再拼进启动命令。
- 会话中：`compose` 的 `switchModel { model?, effort? }`——空闲时后端发 `/model`，等选择器出现，按名称找到目标（名称一致优先，其次按开头、再按包含，模型全名先去掉 `claude-` 前缀与日期），方向键移过去，读选择器里的强度行（`◉ xHigh effort ←/→ to adjust`）按 `←` / `→` 调到目标并逐次核对，按 `s`；返回选中的模型名、强度与选项列表（前端按主机记住，作模型弹层的列表，未见过时用别名列表）。找不到模型返回 `MODEL_NOT_FOUND`，所选模型不支持调强度返回 `EFFORT_UNAVAILABLE`，都先按 `Esc` 关掉选择器、原样保留。选择器的强度行不入对话框指纹，移动高亮、调强度不算画面变了。自己切换期间不弹模型选择卡。命令输出不进会话，新模型与强度立即显示在浮岛上（`TV-D15`）。

## 7. 终端观感（`TV-D8`）

现状：`terminalView.vue` 字号固定 13，字体取 `--uiFontMono`，没有留白与行高设置。改进项：

- **字号**：终端聚焦时 Ctrl / ⌘ + `=` / `-` / `0` 调整，「⋯」菜单里也有；全局记住（`localStorage` 的 `coda.harness.terminalFontSize`，11–24）；改字号后重新适配尺寸、同步 PTY 大小。
- **留白**：屏幕四周按 D70 排版留 12px，适配尺寸时扣掉。
- **行高与字形**：行高约 1.15，保留 `customGlyphs` 让框线连贯，开 `rescaleOverlappingGlyphs` 防止宽字形溢出（xterm 6.0.0 均已支持）。
- **中文等宽回退**：终端字体栈在拉丁等宽字体之后接中文等宽字体（如更纱黑体 Mono，未安装时用系统中文字体），保证中英 2:1 对齐。
- **底板**：评估终端底板与停靠卡同色、去掉内框，滚动条改细的悬浮样式；颜色只用设计 token，不加阴影与描边。
- 用户自己的 CC `statusLine` 等界面由 CLI 自己画，Coda 不另做。

## 8. 安全与隐私

- **只读定位到的文件**：跟读与按需读取只接受 `tracker.rs` 定位到、且在 CC 会话目录下的路径（§4.3）。
- **本机缓存**（`TV-D20`，取代原「不落本机」）：前端会话内容仍只在内存里按会话有界缓存（默认最多 2000 个条目，超出丢最旧的），关掉中栏即释放。入了索引的中栏会话另把展示级条目缓存到本机数据目录 `harness/ccCache/<主机号>/<会话号>.ndjson`：目录与文件只给本机账户读写（Unix 上 `0700` / `0600`），主机号只接受字母数字、会话号只接受十六进制与连字符，路径无法穿越；不进日志；总量上限 512 MiB，每小时清理一次（不在索引里的删除，超限按最近修改时间淘汰最旧的）；左栏删除会话、删除主机时一并删除。
- **渲染安全**：经宿主 `messageMarkdown`（`remote-images=false`），HTML 不执行；网址走现有 `openRemoteUrl` 确认；图片只在点开时经路由取并限制大小。
- **路由守卫**：新增远程会话视图与账号额度路由均与既有远程路由一样登记 `relayLocalOnly` / `pairedLocalOnly` 并过严格本机守卫，远程中继与配对设备不可用。
- **污点不变**：中栏内容不进本机模型上下文；Harness 读远端会话仍只经 `vpsAgentTranscript` 并按原规则带污点。
- **控制权**：中栏发送与真人按键同权，不能绕过 Harness 接管的收回语义，也不会替 Harness 免授权卡。

## 9. 接口与实施登记清单

- **契约**：`packages/contracts/src/harnessRemote.ts` 与 `crates/codaHarness/src/remote/api.rs` 逐字段新增条目类型、`term.transcript`、`term.live`、`compose` 请求与 CC 会话索引类型；订阅请求增加 `conversation` 选项；`packages/contracts/src/harnessAcp.ts` 的 `HarnessKernelId` 加 `tui:claudeCode`。
- **后端**：`remote/transcriptView.rs`（展示级映射）、`transcriptTail.rs`（跟读与订阅）、`liveRegion.rs`（实时区提取）、`ccSessions.rs`（会话索引与接回认领）、`hubConversation.rs`（分页、按需取、compose），`connection.rs` 新增 `Tail` 流类别；`crates/codaRuntime/src/routes/harnessRemote/` 新增路由（会话列表、分页、按需取、compose；新建复用现有开终端路由并加 CC 会话标记）并登记守卫。
- **前端**：`src/cc/`（会话存储与合成、中栏视图、草稿态位置选择、状态条）、`src/rows/`（从 `acp/` 抽出的公共行），`harnessPage.vue` 切换条图标化与 CC 段、右栏跟随，`leftRail/harnessLeftRail.vue` 列出 CC 会话，`remote/terminalView.vue` 与 `terminalTheme.ts` 观感。
- **宿主契约**：未升 `harnessHostVersion`（仍为 `6`，复用现有 `remote` 桥与可选 `modelIcon`）。
- **文档**：实施时同步 `crates/codaHarness/readme.md`、`packages/harness/readme.md`、[`harnessRemoteDesign.md`](./harnessRemoteDesign.md) §5 与 [`harnessAcpDesign.md`](./harnessAcpDesign.md)（切换条）的指引，以及 `docs/docMap.md` 状态。

## 10. 拍板记录（2026-12-08）

| 编号 | 问题 | 维护者决定 | 写入 |
| --- | --- | --- | --- |
| Q1 | 新建入口 | 用顶栏内核切换条；除 Coda 外其他内核都改为图标标志显示 | `TV-D10` |
| Q2 | 左栏怎么列 | 首期只列开着的会话；MVP 只做新创建的远程会话 | `TV-D11` |
| Q3 | 右栏 | 右栏正开着终端页面时自动切过去 | `TV-D12` |
| Q4 | 实时块是否显示屏幕上的未完成正文 | 按 TV0 实测：CC 画了就显示 | `TV-D13` |
| Q5 | Codex | MVP 只实现 CC | `TV-D13` |
| — | 原则 | 不是「只做远程终端」，而是不用 `claude -p`、只用 TUI；本机也要像 `agy` 那样支持 CC 内核并用 Coda 里的代理模型对话，但 MVP 不做，MVP 只做远程 | `TV-D1`、§12 |
| — | 模型与提示（增补） | 会话内直接切换模型、切换思考强度；新建时可选模型与思考强度发起；切换模型、tips 这类提示不出现在会话里 | `TV-D14`、`TV-D15` |
| — | 历史会话（增补） | 右栏关掉终端后左栏会话不能消失，要保留并支持之后直接呼出 | `TV-D16` |
| — | 输入框（增补） | 对话框前端设计统一对齐 Coda 内核模式的设计排版 | `TV-D17` |
| — | 空闲、打开终端与本机缓存（2026-12-10 增补） | 远程终端加长时间空闲自动结束；在历史会话里可直接呼出该会话的终端；中栏打开的远程会话对话内容缓存本地，远程结束关闭了终端也能离线查看 | `TV-D18`～`TV-D20` |

## 11. 分期与验证

**MVP = TV0–TV4**。

| 阶段 | 内容 | 完成标准 |
| --- | --- | --- |
| **TV0 实测与契约** | 在一次性 HOME 与受管 tmux 下实测 CC 2.1.339：会话记录写入时机、屏幕是否画未完成正文 / 思考、排队与清空输入框按键、`/clear` 与 `/resume` 换文件、启动对话框与权限菜单的屏幕形态；产出脱敏夹具（屏幕快照 + JSONL）与契约草案 | 夹具入库、§5.4 与 `TV-D13` 有结论；实测需要已登录的 CLI，会消耗少量用量，由维护者执行或单独授权 |
| **TV1 终端观感** | §7 全部 | 浅深两模式下字号调整、留白、中文对齐与底板实机可用；只改前端，可先于其他阶段合入 |
| **TV2 结构层** | 展示级映射、跟读通道与轮询兜底、`term.transcript`、分页与按需取 | 夹具单元测试通过；在测试 sshd 上对真实会话记录增量推送、换文件与断线重连不丢不重 |
| **TV3 中栏 CC 内核** | 切换条图标化与 CC 段、草稿态位置选择与新建、会话索引与接回认领、公共行组件、中栏视图、`compose`、排队、停止、附件、`PROMPT_NOT_EMPTY`、对话框提示、左栏、右栏跟随 | 新建的远程会话中栏与终端内容一致；中栏发送一次送达并核对；Harness 接管中从中栏发送即收回；重启 Coda 后 tmux 会话接回并认回 |
| **TV4 实时层** | `liveRegion.rs`、`term.live`、实时块与替换 | 工作中实时显示转圈、耗时、token 数与运行中命令输出（以及 TV0 确认存在时的未完成正文），会话记录到达后无残留、无重复 |
| **TV5 增强** | 权限卡片与指纹核对、状态条切换、提问菜单表单、子代理展开、接入已有终端与手动启动的 CC、远端历史与续接（`claude --resume`） | 权限菜单在中栏作答与终端作答等效且画面变化时拒绝 |
| **TV6 Codex** | Codex 的展示级映射、实时层与中栏内核段 | 达到 TV2–TV4 同等标准 |

每段合入前同步最新 `dev`，按 `CONTRIBUTING.md` 写明验证方式与边界，以 merge commit 合入。

## 12. MVP 之后：本机 CC 内核

维护者已定方向，不在本 MVP 内实施，届时另补设计：

- 像 `agy` 一样在顶栏切换 CC 内核时可选「本机」执行位置，在本机跑原版 CC TUI（仍不用 `claude -p`），需要本机 PTY（Unix 伪终端 / Windows ConPTY），实现 `remote/pty.rs` 的 `PtyIo` 接口以复用适配器、发送流水线与中栏视图。
- 用 Coda 里配置的代理模型对话，具体接法与合规边界另行设计。模型流本就经过 Coda，届时有条件做到逐字流式，不受 §5.4 的屏幕上限约束。

## 13. TV0 实测结果（2026-12-08）

在本机受管 tmux（`-L` 独立服务器）里用已登录的 CC 2.1.339 原版 TUI 实测（未用 `claude -p`）：一个会话 6 个回合（纯正文、`ls`、需要授权的 `mkdir`、工作中排队、长回复中途 `Esc`、`AskUserQuestion`），中间切 `/model`（只选「本会话」）、`Shift+Tab` 循环权限模式，最后 `/clear` 后再问一轮。每 80 ms 抓一次屏幕、追读会话记录并打时间戳。脱敏夹具在 `crates/codaHarness/src/remote/fixtures/ccTui/`：`transcriptA.jsonl`（前 6 个回合）、`transcriptB.jsonl`（`/clear` 之后的新文件）、`screens.json`（9 个典型屏幕）。夹具只保留展示需要的记录与字段，去掉了账号、组织、用量提示、请求明细与本机路径，会话 id 换成固定值。

| 观察 | 结论与用法 |
| --- | --- |
| 正文边生成边画到屏幕：首行以 `● ` 开头，续行缩进 2 格；画正文期间转圈行消失 | 实时层的主信号是这段正文（§5、TV4）；会话记录里的 `text` 块要等内容块结束才写入，屏幕早约 3–5 秒 |
| 转圈行 `<字形> <动词>… (<秒>s · ↓ <n> tokens)`，字形在 `· ✢ * ✶ ✻ ✽` 间循环；回合结束留下 `✻ <动词过去式> for 6s · done 1:22 PM` | 实时块显示动词、耗时与 token 数；回合结束行不进实时块（会话记录有 `turn_duration`） |
| 工具运行中：一行说明（缩进 2 格）加 `⎿  $ <命令>`，运行中追加 `(3s · 3 lines)` 与后台提示；结束后折叠成「Ran 1 shell command」 | 实时块的运行中工具取说明与 `⎿` 行；结果以会话记录为准 |
| 工作中回车即排队：屏幕显示 `❯ <内容>` 与 `⎿  Queued · …`，输入框占位符变成「Press up to edit queued messages」；会话记录先写 `queue-operation enqueue`，送达时写 `remove` 与 `attachment.queued_command`（不是 `user` 记录） | 适配器占位符补上这一句（否则输入框被当成非空）；映射把 `queued_command` 当作用户消息，`enqueue` 未 `remove` 的显示为排队中 |
| `Esc` 打断：`assistant` 记录带 `isAbortedMidStream` 与已生成的部分正文，随后一条 `user` 记录 `[Request interrupted by user]`；屏幕显示 `∷ Interrupted · …` | 映射成正文 + 「已中断」标记 |
| 斜杠命令记为 `user` 记录：`<command-name>/model</command-name>`、`<local-command-stdout>…`，前面一条 `isMeta` 的说明；`/clear` 另写 `system` `local_command` | 映射成命令行与命令输出，`isMeta` 跳过 |
| 权限菜单：分隔线、工具名与说明、虚线框里的命令、「Do you want to proceed?」、编号选项 `❯ 1. Yes`、页脚「Tab to amend · … · Esc to cancel」 | 现有适配器已识别为 `permission`；TV5 卡片用 `detectOptions` 的编号选项 |
| `AskUserQuestion`：标题行「Ask · Color」、问题、带说明的编号选项与「Type something else」、页脚「↑/↓ to navigate · Enter to select · Esc to cancel」；作答后 `toolUseResult` 带 `questions` 与 `answers` | TV5 表单按数字键选；工具行显示问答 |
| `Shift+Tab` 循环 auto → manual → accept edits → plan → auto，页脚分别为 `⏵⏵ auto mode on`、`⏸ manual mode on`、`⏵⏵ accept edits on`、`⏸ plan mode on`；会话记录只在下一次提交时写 `permission-mode` | 状态条的权限模式以页脚为准（§6.6） |
| `/model` 弹出选择器，回车会改全局默认，`s` 只改本会话 | TV5 切模型只按 `s`，绝不回车 |
| `/clear` 后 CLI 换新会话 id、写新文件，原 `--session-id` 文件不再增长；`~/.claude/sessions/<pid>.json` 随之更新 | 跟读要按进程重新定位（`locateClaudeByProcess`），不能只认启动时的会话 id；换文件插入分界线 |
| 新目录首次启动先出「Quick safety check … trust this folder」 | 现有 `trust` 对话框；中栏只提示去终端 |
| 每条 `assistant` 记录一个内容块，`message.usage` 与 `message.model` 每条都有；`ai-title` 在第一轮早期写入并随后重复 | 状态条取最后一条的模型与用量；标题取最新的 `ai-title` |

## 14. 实施记录

| 阶段 | 内容 | 验证 |
| --- | --- | --- |
| TV0 | 实测与夹具（§13），`TV-D13` 定为显示未完成正文 | 夹具入库，脱敏检查无账号、组织、邮箱、用量与本机路径 |
| TV1 | `remote/terminalFont.ts`（字号全局一份、11–24、Ctrl / ⌘ + `=` / `-` / `0`、「⋯」菜单三项、中文等宽回退字体栈），`terminalView.vue` 行高 1.15、`customGlyphs`、`rescaleOverlappingGlyphs`、四周 12px 留白放在挂载点外层、细滚动条去内阴影；底板颜色沿用 `--uiTerminalBg` 不改 | `vue-tsc` 通过；实机浅深双模式待验收 |
| TV2 | `convApi.rs`、`transcriptView.rs`（按 TV0 实测映射，宽容解析）、`transcriptTail.rs`（`tail -c +N -F`，轮询兜底，按进程登记跟上换文件）、`hubConversation.rs` 与两条路由，事件 `term.transcript` / `term.live`，订阅加 `conversation` | 映射与分页单元测试通过；契约 `vue-tsc` 通过 |
| TV3 后端 | `compose`（真人输入：收回 Harness 控制权、空闲直接发、工作中原生排队并按 `queue-operation enqueue` 核对、`AWAITING_HUMAN`、`PROMPT_NOT_EMPTY` 后 `Ctrl+U` 加退格清空，不用 `Esc`）；`ccSessions.rs` 本机索引与 7 条路由（新建 / 列出 / 改名 / 关闭 / 认领 / 远端历史，`--resume` 续接贯通到受管 tmux 启动脚本）；跟读在订阅后才出现、不超过 1 MiB 的记录文件从开头读（新会话首条消息才建文件） | `tests/termViewE2e.rs` 经测试 sshd 跑通：新建、发送与推送偏移首尾相接、工作中排队、半句拒绝后清空发送、`/clear` 换文件带 `reset`、索引认领与删除；模拟 TUI 见 `tests/fixtures/fakeClaude.sh`，未动用真实 CC 额度 |
| TV3 前端 | 公共行组件 `src/rows/`（`messageRows.vue` 自 `acpConversation.vue` 抽出，`toolStep.vue` / `toolMeta.ts` / `rowStyle.scss` 自 `acp/` 移入，`agy` 改用）；`src/cc/`（`ccSession.ts` 索引、末页 + 增量推送 + 缺口重拉、发送与新建；`ccMessages.ts` 条目合成消息；`ccConversation.vue` 草稿态选位置、排队、去终端作答、清空半句、附图、只读状态条）；切换条 `Coda` 文字 + `agy` / CC 标志，CC 段常驻；左栏 CC 标志与「关闭会话」（结束远端终端）；右栏跟随；`remoteSession.attachConversation` | `vue-tsc`（harness 与桌面前端）、harness 构建通过；条目合成用临时脚本核对；本机无法运行桌面壳（缺 GTK），界面待实机验收 |
| TV4 | `liveRegion.rs`（转圈行、正在生成的正文、运行中工具输出尾部、排队消息；60 ms 节流、内容变了才发 `term.live`，空闲发 `null`，序号全局递增），与结构层跟读同一任务并行；前端把运行中工具的输出填进会话记录里还没结果的那个调用、正在生成的正文接在末尾，按规范化文本与当前回合已写入的正文比对后去掉，排队优先用会话记录、没有时用屏幕；转圈行显示动词、耗时与 token 数。另：主机连上后按索引自动接回受管 tmux 会话（每会话每次运行一次，手动断开的不弹回） | 屏幕夹具单元测试 7 项；端到端（测试 sshd + 模拟 TUI）核对转圈行、正文、排队、空闲清空与序号递增，以及「重启」后按 tmux 会话名接回、认领并读到换文件后的会话记录 |
| TV5 | 后端：实时层在等待主人时带对话框（标题、选项、选中项、适配器指纹，`/model` 选择器标成 `picker: model`）并始终带终端页脚上的权限模式；`compose` 加 `mode`（按 `Shift+Tab` 循环到目标并核对页脚，转一圈没有则转回原模式并返回 `MODE_UNAVAILABLE`，有对话框时不按）与 `modelPick`（核对指纹后用方向键把高亮移到所选项再按 `s`，只改本会话，绝不回车）；中栏带指纹按数字或 `Esc` 作答时，任何种类的对话框都先核对画面未变；发消息前等认得出的状态（重画半帧）；子代理记录路由 `GET /terminals/:id/conversation/subagent?agentId=`（主会话记录旁 `<sessionId>/subagents/agent-<id>.jsonl`，只读末尾 4 MiB、至多 400 条）。前端：对话框卡片（权限确认、提问、模型选择；需要打字的选项与第 10 项之后去终端；信任、登录、引导类仍只去终端；画面变了提示重选）、状态条的权限模式菜单与模型切换、工具行展开子代理记录（`rows/subagentSlot.ts` 注入，`cc/ccSubagent.vue`）、草稿态列出可接入的 CC 终端与此目录的远端历史会话（续接即 `--resume`，已开着的直接打开） | 模型选择器夹具取自本机 CC 2.1.339 原版 TUI（只打开后 `Esc`，未选、未发消息）；单元测试 20 项；端到端补权限卡作答与拒绝、指纹不符与作答中发消息被拒、模式切换与不可用模式转回、选择器只按 `s`（模拟 TUI 记录回车，核对从未按过）与换模型后的会话元数据、子代理记录、接入已有终端、远端历史与续接，并补上 TV3 的「Harness 接管中从中栏发送即收回」；`vue-tsc` 与构建通过，界面待实机验收 |
| TV5 增补 | 后端：`OpenTerminal` / `CcCreate` 加 `model`、`effort`，校验后拼成 `--model '<名>' --effort <强度>` 进启动脚本（只对新建与续接，接回不加），索引记下；`compose` 加 `switchModel`（§6.6），`ComposeOutcome` 带回 `model`、`effort`、`models`；元数据折进 `/model`、`/effort` 输出里的新模型与强度；实时层跳过转圈行之下的附注，`informational` 系统提示不映射；选择器强度行不入对话框指纹（修掉了移到不支持调强度的模型时 `modelPick` 误报 `DIALOG_CHANGED`）；新路由 `GET /cc/sessions/:sessionId/conversation`（按索引定位、只读分页），`PATCH /cc/sessions/:id` 加 `lastSessionId` 与 `ended`，续接换掉原条目并沿用标题、创建时间与工程；受管 tmux 会话的接回加锁，同一个会话已接着就返回现有终端（修掉右栏出现两个一模一样的终端：新建后前端的自动接回监听在终端列表刷新前误把刚建的会话当成要接回）。前端：输入浮岛改为与 `agy` 同一结构（`composerStyle.scss` 以类名前缀参数化，`agy` 改用后编译出的样式逐字节不变；`composerExpand.ts` 两者共用），草稿与续接的模型、思考强度选择，会话中直接切换，左栏列出已结束的会话并可只读查看、续接，CC 的左栏菜单改为「删除」，自动接回只接未认领的会话、远端已不在时回写 `ended`；设置类命令与输出不进会话 | 单元测试 24 项（新增 4 项：切换输出折进元数据、强度行解析与指纹不变、转圈行下提示不取、模型名匹配；`informational` 不映射补进原有用例）；端到端（测试 sshd + 模拟 TUI，模拟 TUI 加了启动参数记录、选择器强度行与 `←` / `→`、转圈行下的提示）全程通过，新增：直接切换模型与强度、只调强度、找不到模型与不支持调强度时关掉选择器原样保留、非法强度 400、从未按过回车，实时层无提示行，并发接回同一 tmux 会话只开一个终端，终端结束后会话仍在索引并可按索引读记录、再续接沿用原条目，启动参数传到 CLI、非法模型名与强度被拒；`vue-tsc`（harness、contracts）与构建通过，界面待实机验收 |
| 远程 `agy` 中栏适配 | 复用中栏远程 TUI 管道（无新 HTTP 路由，全部仍过严格本机守卫），支持远端原版 Antigravity CLI（`agy`）原生 TUI 会话（不用 `agy -p`，凭据零接触，只读 `log/cli-*.log` 进程映射、非凭据 `conversation_summaries.db` 与 `brain/<uuid>/.system_generated/logs/transcript.jsonl`）。后端：`CcSession` / `CcCreate` / `CcHistoryRequest` 增加可选 `adapter`（缺省 `claudeCode` 兼容旧索引）；`ptyChannel.rs` / `hubTerminals.rs` 支持 `agy` 启动参数 `--model` / `--effort` 与续接 `--conversation <uuid>`（新建不传虚拟 UUID，首条消息生成真实 UUID 后回写 `lastSessionId`）；`transcriptView.rs` 按 `Format` 映射 `agy` 的 `USER_INPUT` / `PLANNER_RESPONSE` / `GENERIC` / `SYSTEM_MESSAGE` / `ERROR_MESSAGE`（按 `step_index` 无状态配对工具调用与结果、提取 `invoke_subagent` 与后台任务元数据、解析 `SYSTEM_MESSAGE` 子代理回复/报错/后台任务结果与服务重启通知、解包 JSON 编码入参、折入模型/强度/上下文用量与首条提问标题）；`transcript.rs` / `transcriptTail.rs` / `hubConversation.rs` / `tracker.rs` / `terminal.rs` 允许 `agy` 路径、支持按 `cli-*.log` 跟随 `/resume` 与 `/new` 换文件及已结束会话只读分页、单条全文自动补读同级 `transcript_full.jsonl`、子代理记录直读 `brain/<agentId>/.system_generated/logs/transcript.jsonl` 并汇总元数据，且并行读取 `conversation_summaries.db`（及 Claude Code 全文 `custom-title` / `ai-title`）与实时跟读刷新将远端会话标题同步到中栏顶栏、左栏与右栏终端标签；`adapter.rs` / `liveRegion.rs` / `sendPipeline.rs` 识别 `agy` 盲文转圈行、输入框下方三线子代理/后台任务状态槽（`LiveView.tasks`）、页脚模式/模型/强度/后台计数（`LiveView.model` / `effort` / `background`）、带左侧竖线与 `ctrl+k approve · alt+j manage` 快捷键条的内联权限横幅（`LiveDialog.actions` 与 `Ctrl+K` / `Alt+J` 语义按键，状态变化与首次订阅时即时推送）、`Switch Model` 无编号选择器与圆点思考强度滑块（提取当前高亮模型支持的全部档位 `effortLevels`，排除动态控件行防止导航/调强度改指纹，经 `Enter` 确认切换，`Shift+Tab` 循环模式）；`ccSessions.rs` 支持 `agy` 认领与仅列主会话的远端历史续接（`agy` 按 `conversation_summaries.db` 父会话/深度/代理名、`conversation_parents` 与 `transcript.jsonl` 首个非 `SYSTEM_MESSAGE` + 真实 `USER_INPUT` 双重排除子代理；CC 排除 `agent-*.jsonl` 与 `isSidechain` / `agentId` 子代理）。前端：`HarnessKernelId` 增 `tui:agy`；顶栏 Antigravity 标志常驻，在 `acpConversation.vue` 与 `ccConversation.vue` 草稿态提供「本机 (ACP) / 远程主机 (TUI)」切换；`ccSession.ts` / `ccMessages.ts` / `ccTaskBar.vue` / `ccSubagent.vue` / `ccConversation.vue` / `remotePanel.vue` / `harnessLeftRail.vue` 按适配器切换图标、文案、工具映射、按模型缓存与过滤思考强度档位、就地渲染运行中子代理状态槽与自动刷新的子代理详情、续接只列主会话并沿用远端标题与工作区目录 | 本机 `agy 1.5.27` 受管 tmux 实测核对 `/model` 选项与各模型思考档位、`Shift+Tab` 模式循环、`--model` + `--effort` 启动及本地 `transcript.jsonl` / `conversation_summaries.db` 实测校验（385 条记录零子代理漏出、远端标题准确读取）；Rust clippy / unit test / `coda-runtime` check、`@coda/contracts` 类型检查与接口清单校验、`@coda/harness` 类型检查与构建、`apps/desktop/web` 类型检查通过；远端 VPS 实机端到端与界面交互待验收 |
| 2026-12-10 增补（`TV-D18`～`TV-D20`） | 后端：`idleClose.rs` 空闲巡检（主机档案加 `idleCloseMinutes`，`HostView` 给生效值；屏幕内容哈希 + 终端最近一次输入 / 改尺寸 / 接回 / 控制权换手计空闲，`Terminal.lastActivity` 不再随输出刷新；CLI 按适配器状态、输入框与页脚后台任务，远端进程树按 `procTree::quietForIdleClose` 保守判断；事件 `term.idleClosed`）；`ccCreate` 续接占位（同一会话并发续接 409）；`convCache.rs` 本机缓存与 `hubConversation.rs` 的离线回退（`ConvPage.cachedAt`，`ConvEntry` / `ConvBody` / `ConvMeta` 可反序列化），删除会话与主机时清缓存、每小时清理。前端：主机设置「空闲终端自动结束」、自动结束提示、`ccSession.openInTerminal` 与左栏 / 横幅 / `+` 菜单的「打开终端」、离线横幅写明同步时间、主机未连接时有缓存的会话照常打开 | 临时端到端（测试 sshd + 模拟 TUI，空闲阈值临时改为秒级，测试文件未入库）：主机设置校验与越界拒绝；中栏会话缓存写入与 `0600` / `0700`；17 MiB 超长单行之后的记录照常追平、超长行不产出条目；断开后离线首屏与往前翻页拼起来与缓存一致、`?after=` 走缓存、未入索引会话离线报 `NOT_CONNECTED`；重连后读远端；空闲的中栏 CC 终端连同远端 tmux 会话结束、索引保留、结束后仍可读；空闲的 tmux / 普通 shell 结束，跑着 `sleep` 的两种 shell 不动、作业结束后再空闲即结束；远端文件被截短重写后缓存从头重建；删除会话删缓存、删除主机删主机缓存目录。审查修复后补测：输入框有草稿时不结束、清空后结束；有 `&` 后台作业的两种 shell、被 `exec sleep` 换掉的 shell、受管会话里另开了窗格的都不结束；缓存文件末尾人为写入半截非 UTF-8 残行后，下次追加前被截掉、文件只剩完整的行；并发两次续接同一会话恰好一次成功、另一次 409，远端只起一个 CLI；复审修复后补：`exec bash -c 'read -r x'` 换掉的 shell 不结束，其余场景全部重跑通过。另发现原有 `termViewE2e` 在未改动的 `HEAD` 上即在首条 `compose` 报 `MESSAGE_NOT_SHOWN`（模拟 TUI 收到消息但没有提交），与本增补无关，未修。`cargo clippy -p coda-harness --all-targets`、`@coda/harness` 与 `@coda/contracts` 类型检查通过；界面待实机验收 |
