# Coda Harness 远程终端会话视图立项设计（TV0–TV6）

> 本文所述本机守卫约束原始内核、终端与配置路由。经电脑逐台批准的交互会话使用[可信接力专用接口](./iosNativeDesign.md)，不直接访问上述路由。

> 状态（2026-12-10）：TV0–TV5、远程 `agy` 中栏适配与增补 `TV-D14`～`TV-D20`（`TV-D20` 取代 `TV-D7` 的「内容不落本机」）均已合入 `dev`，界面与端到端行为待 Mac / Windows 实机验收；2026-12-11 增补 CLI 内 `/clear`、`/new`、`/resume` 换会话时左栏新起一条（`TV-D21`），待实机验收；TV6（Codex）已接线，真实 VPS 验收待做；落点见 §14。本文只写「在中栏以对话形式查看并操作远程终端里的 Claude Code、Codex 和 `agy`」这一项增量：远程侧边栏、原生 TUI 操控与人机同控以 [`harnessRemoteDesign.md`](./harnessRemoteDesign.md) 为准；中栏内核切换与行样式以 [`harnessAcpDesign.md`](./harnessAcpDesign.md) 为准；视觉以 [`designSystem.md`](./designSystem.md) §11.11 为准。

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
| `TV-D10` | 顶栏内核切换条（Q1） | 所有内核只显示图标（悬停与读屏给全名）；CC 是独立内核 `tui:claudeCode`，MVP 中新建的就是远程会话（现行各段见 §6.1） | §6.1 |
| `TV-D11` | MVP 会话范围（Q2） | MVP 只做由中栏 CC 内核新建的远程会话；左栏只列本工程里这样新建、终端仍开着的会话；接入已有终端与远端历史放 TV5（「只列开着的」已由 `TV-D16` 改为终端结束后保留） | §6.2 |
| `TV-D12` | 右栏跟随（Q3） | 中栏切到某个 CC 会话时，右栏远程面正开着终端视图就自动切到该会话的终端；右栏收起或在看文件 / 检视时不动它 | §6.3 |
| `TV-D13` | 实时块正文（Q4）与范围（Q5） | TV0 实测 CC 会画未完成正文，实时块显示它，会话记录到达后替换；MVP 只实现 CC，Codex 在 TV6 | §5.4、§11、§13 |
| `TV-D14` | 模型与思考强度 | 会话中从输入浮岛直接切换：后端自己发 `/model`、按名称把高亮移到目标、用 `←` / `→` 把思考强度调到目标、核对后按 `s`（只改本会话），出错按 `Esc` 关掉；绝不回车（会存成新会话的默认值），也不用 `/effort`（同样会存成默认值）。新建与续接时可选模型与思考强度，作启动参数 `--model` / `--effort` | §6.6 |
| `TV-D15` | 提示不进会话 | 切换模型、思考强度等只改设置的命令与它们的输出、转圈行下的 `Tip:` 提示、会话记录里的 `informational` 系统提示（用法提示、插件公告等），都不进中栏会话；模型与强度的变化折进状态，立即显示在输入浮岛上 | §4.2、§5.2、§6.6 |
| `TV-D16` | 会话历史保留与续接 | 终端结束（右栏关掉、CC 退出、远端 tmux 会话已不在）不从左栏移除：会话记录按索引只读，发消息或「继续会话」即在原主机与目录 `--resume` 续接，左栏仍是同一个会话；只有左栏菜单「删除」才移出索引（终端开着时一并结束），远端会话记录文件始终保留 | §6.2 |
| `TV-D17` | 输入浮岛统一 | CC 的输入浮岛与 `agy` 同一结构、同一套样式与展开 / 收起（与 Coda Harness `messageInput.harnessSurface` 一致）：`+` 菜单、模型弹层、思考强度滑块、上下文用量、权限模式图标菜单、发送 / 停止按钮簇；样式与展开逻辑抽成两个内核共用的一份 | §6.4、§6.6 |
| `TV-D18` | 空闲终端自动结束 | 按主机设置（缺省 2 小时，可关）：本机接着的远程终端屏幕内容不变、也没有输入、改尺寸与接回超过时长，且确认没在干活才结束——Harness 没在接管；CLI 空闲、输入框里没有没发出的草稿、页脚没有后台任务；远端进程树确认没有别的作业（普通 shell 停在提示符），取不到或看不懂按忙；等人作答的对话框不结束。受管 tmux 终端连同远端会话一起结束，普通终端关闭；中栏会话结束前先同步本机缓存，左栏照常保留、可续接 | §6.2 |
| `TV-D19` | 从历史会话打开终端 | 左栏远程 TUI 会话的菜单与已结束会话的横幅、`+` 菜单都有「打开终端」：终端还开着就在右栏切到它；已结束就在原主机与目录续接（CC `--resume`、`agy --conversation`）后在右栏打开新终端，中栏仍是同一个会话；终端开着且主机在线时菜单另有「仅结束终端」，只结束终端、保留会话（见 §6.2） | §6.2 |
| `TV-D20` | 中栏会话缓存到本机 | 由中栏打开、入了本机索引的远程会话，会话记录增量缓存到本机（展示级条目，与远端分页同形）；主机没连上或远端读不到时按缓存只读分页，中栏标明在看本机缓存与同步时间。远端终端结束、tmux 会话没了、主机离线都还能看；左栏删除会话、删除主机时一并删；未入索引的远端历史不缓存 | §6.2、§8 |
| `TV-D21` | CLI 内换会话 | 终端里的 CLI 换了会话（`/clear`、`/new`、`/resume`）就是另一个会话：后端定位到新会话记录时把索引拆开，终端与受管 tmux 会话交给新会话的条目（索引里已有就沿用），原会话留作已结束的历史，可只读查看与续接；左栏新起一条，中栏开着原会话时跟到新会话，只显示新会话的内容（不再插分界线并把两段拼在同一条里）。定位会话记录时进程登记的当前会话优先于启动或接回时已知的会话 id，老会话文件还在也不会串回 | §4.3、§6.2 |

## 2. 复用的现有件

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
| 中栏内核切换与行样式 | `harnessPage.vue` 的 `kernelSwitcher`；`acp/acpConversation.vue` 原有的行（思考、工具、时间线同一种行，`live` 块带流式 Markdown） | 切换条图标化并加 CC 段；行已抽到公共目录 `src/rows/`，`agy` 与 CC 共用（§6.4） |
| 标志 | `acp/antigravityLogo.svg`、随包的 `cc/claudeCodeLogo.svg` | 切换条与左栏标记 |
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
| `subagent` / `taskNotification` | CC 的 `Task` / `Agent` 工具、后台 `Bash` 与 `<task-notification>`；`agy` 的 `invoke_subagent`、后台 `run_command` / `schedule`、`manage_subagents` / `manage_task` 与 `SYSTEM_MESSAGE` | 不直接把通知正文塞进消息流或排队列表；子代理在消息流原位显示成小块（当前动作或结果首行、用时，点开看结果 / 过程 / 指令）；输入框上方另有一行胶囊，进行中的至多露出 2 个，其余收成带数量的一枚，点开看列表或详情弹窗（含返回结果、按偏移补取全文与实时同步的子代理会话记录） |
| `divider` | `compact_boundary` | 分界线（`/clear`、`/new`、`/resume` 换会话不插分界线，见 `TV-D21`） |
| `turnEnd` | `turn_duration` | 回合耗时 |
| `meta` | `permission-mode`、`effort`、`message.model`、最后一条 `usage`、`custom-title` / `ai-title`（`custom-title` 优先于 `ai-title`），以及 `/model`、`/effort` 输出里的新模型与强度 | 不入列表，汇总成输入框状态条与会话标题（§6.6） |
| `queued` | `queue-operation` | 排队中的消息，正式进会话后消失 |

`/model`、`/effort`、`/fast` 等只改设置的命令与紧跟的输出不显示（`TV-D15`，前端合成消息时去掉，输出本身也认得出）；`system` 记录里 `informational` 一类（用法提示、插件已装好、空闲时已压缩等）不映射，`warning` 与 `api_error` 照常作提示条。

映射接口按 CLI 格式分开实现，Codex 会话的定位与映射见 §6.7。

### 4.3 增量推送

- **跟读通道与内存热缓存**：每个被订阅的会话记录开一条长时 `exec` 流 `tail -c +<偏移> -F <路径>`（GNU、BusyBox 与 BSD `tail` 均支持；GNU 用 inotify，延迟在毫秒级），无人订阅后保留 20 秒宽限期（与实时层共用，宽限期内切回立即复用不重建通道）。`connection.rs` 新增流类别 `Tail`，每主机最多 4 条，不挤占终端、同步与短命令。超出配额或远端 `tail` 不可用时，退回经现有 `exec` 按偏移轮询：工作中 500 ms、空闲 2 s。后端同时为活跃跟读终端维护有界纯内存热缓存（至多 16 个终端、每终端最近 300 条，热缓存本身只在内存；中栏会话的本机磁盘缓存是另一层，见 `TV-D20`），仅当活跃 `tail -F` 无缺口紧跟时允许首屏或 `?after=` 零 SSH 命中。末页先对齐到 JSONL 行首再复制，同一行映射出的条目整体保留。增量按有序字节偏移二分定位，追加时先淘汰超出范围的完整旧行。
- **路径只认定位结果**：只跟读 `tracker.rs` 定位到的会话记录，且路径必须落在 `~/.claude/projects/` 下，不能借此读远端任意文件。
- **换文件**：`/clear`、`/new`、`/resume` 或重启 CLI 后定位到新文件时，停旧流开新流，事件带 `reset` 与新路径。进程已登记当前会话（`sessions/<pid>.json`、`agy` 的 `log/cli-*.log`）就只认登记的，新文件尚未落盘就先不定位，绝不退回老会话文件；读不到登记（旧版 CLI、一时读失败）才按终端最近采纳的会话找，没有再用启动或接回时的会话 id。会话换了时后端先拆分索引（`TV-D21`、§6.2）、终端状态带上 `agentSessionId`，前端收到 `reset` 或 `agentSessionId` 变化即重读索引并跟到新会话。何时复核登记：跟读读到换会话命令、真人在终端里输入后约 1.5 秒与 4 秒各一次，以及空闲 20 秒 / 工作中 10 秒的定时复核；经中栏或工具发出的 `/clear`、`/new`、`/resume` 同样按真人输入计时。发消息后核对会话记录时，首个 3 秒窗口里没等到消息时按进程登记复核一次；换了会话就只认新文件里最后一条用户消息（须已离开输入框且与所发相符），不往前翻——CC 2.1.341 的 `/resume` 续写原会话文件，历史里同文的旧消息不能当成这一条；没认到就从新文件末尾接着核对，此后只会超时报 `MESSAGE_NOT_SHOWN`、不报 `MESSAGE_MANGLED`。这样不会因基线仍是旧文件误报，也不会把回复的起读位置落在历史里。CC 2.1.341 实测把 `/clear` 记在新文件里，旧文件里看不到这条命令，因此不能只靠跟读读到命令来发现换文件。
- **事件**：`term.transcript { terminalId, path, entries, fromOffset, nextOffset, reset? }`，只发给订阅了该终端会话的流；与现有 `term.snapshot` 一样带序号，缺口时重新拉取当前页。

### 4.4 分页与按需展开

- 打开时只读末尾一页（首屏默认最近 60 个条目，向上翻页按 150 条，`GET /terminals/:terminalId/conversation`；首次拉末页一次往返合并 `wc -c` + 末尾 512 KiB 读取 + `gzip -1` 压缩传输，续读按块长加倍倒扫）；向上滚动加载更早的（`?before=<offset>`），插入前后阅读位置不动，失败时按钮显示「载入失败，重试」、不随滚动自动重试；切回已载入会话、事件流重连或推送出现偏移缺口时，前端保留现有列表不闪加载态，改为通过 `?after=<offset>` 增量追平（后端命中内存热缓存时零 SSH 直接返回，未命中时单次压缩正向读取增量，文件变短或增量超过 2 MiB 时自动回退返回最新末页）。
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
- 实现（TV4）：不依赖变化行跟踪，按屏幕结构取——输入框上分隔线以上，自下而上先收排队块（`❯ 文字` + `⎿  Queued`），第一条非排队的 `❯` 用户行之后为当前回合；回合里只取最后一个进行中的块（`●` 起头的正文，或 `⎿` 行及其上一行说明构成的工具；`● Background command …`、`● Agent "…" completed`、`● … · summary` 思考摘要、独立折叠工具活动段落如 `Running 1 shell command…` / `Ran 3 shell commands` / `Read 1 file, listed 1 directory` 及 `agy` 的 `● Explored …` / `● Spawned …` 都不作为正文，树形目录 `└─` 不误判为工具挂钩），遇到折叠工具活动行或回合结束行（`✻ … done`）即无进行中正文；回合开头已滚出屏幕时整屏续行按正文并跨帧按重叠行拼接滚出前文。正文按「上一行写满或长词溢出即软折行」接回（CJK 不加空格，剥离续行悬挂缩进，保护列表项、标题、引用、表格、分隔线与代码块围栏不被误合并，并将终端 Unicode 项目符号 `•` / `◦` / `▪` 归一为 Markdown `- `）。受管 tmux 客户端本身画在备用屏上，所以不以 `alternateScreen` 排除；tmux 回滚模式中保持上一次结果；`screen.rs` 跟踪 DEC 同步输出帧（`CSI ? 2026 h` … `l`），`liveRegion.rs` 对多包重绘短暂合帧并经跨帧抗闪稳定器保护半帧未识别、正文骤然截短/消失与同回合旧 `●` 段落闪回。转圈行之下到输入框之间是转圈行自己的附注（`⎿  Tip: …` / `└ Tip: …` 提示等，含折行续行），一概不取（`TV-D15`）。终端页脚上的运行中后台任务 / 子代理计数片段（如 `1 shell`、`2 local agents`、`2 subagent(s)`）随实时层带到 `live.background`，`agy` 输入框下方状态槽里的实时子代理 / 后台任务行（类型、角色、当前动作与耗时）随实时层带到 `live.tasks`，输入框定位同时跳过该状态槽以保持空闲 / 工作中判定准确。

### 5.3 推送与合成

- 事件 `term.live { terminalId, seq, live }`，`live` 为 `{ spinner?, tool?, text?, todo? }` 或 `null`（空闲）。按约 60 ms 节流、只在内容变化时发，走现有事件流的合批。
- 中栏把实时块固定在列表末尾，用现有 `live` 行样式（`rowPulse`、`shimmer`、流式 Markdown）。会话记录到达时，按规范化文本（剥离 Markdown 链接目标、列表/表格装饰符与空白，支持短文精确、头部前缀与长文尾部比对）去重，被覆盖的实时内容立即移除；当前回合会话记录里已完成的同源工具不再因终端残留 `⎿` 伪造运行中 `live:tool`。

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

- 切换条图标顺序与尺寸见 [设计规范](./designSystem.md)。`agy` 用 `acp/antigravityLogo.svg`；CC 用随包的 `cc/claudeCodeLogo.svg`。`title` 与 `aria-label` 给全名；`agy` 未登录的提示点保留在标志角上。
- 顶栏不足 480px 时整条换成一格：只留当前内核的标志与箭头，点开菜单按名称选择，当前项打勾，末行是「管理本机内核」；顶栏变宽后菜单自动收起。两种形态共用 `harnessPage.vue` 的 `kernelChoices`，加内核或改显示条件只改这一处。
- 显示规则：Antigravity 段常驻，草稿态在「本机（ACP，`acp:agy`）/ 远程主机（TUI，`tui:agy`）」之间切换；CC 段常驻（即远程，没有主机时草稿态引导添加主机）；Codex 段在当前使用 Codex、本机探测到 Codex 或已配置远程主机时出现；DeepSeek 段（`acp:dsh`）只在本机探测到 `dsh` 时出现（见 [`harnessAcpDesign.md`](./harnessAcpDesign.md)）。未打开工程、子会话与引导预览下整条隐藏。主人可在设置的「本机内核」里隐藏任一段并指定默认内核，见[本机内核管理](./harnessKernelManagerDesign.md#3-界面)。
- 内核标识新增 `tui:claudeCode`（`HarnessKernelId` 与 `HarnessAgentHistory.kernel`）；与 `agy` 一样单会话固定单内核，草稿态可切，已有会话不可切。
- 顶栏账号额度胶囊：处于 `acp:agy`、`acp:codex`、`tui:agy` 或 `tui:claudeCode` 时，内核切换条旁展示同高 `26px` 紧凑额度胶囊，点击弹层按需查询账号剩余额度（不后台轮询、不落盘，严格零凭据读取）：`tui:agy` 经 `GET /api/harness/remote/hosts/:hostId/usage?adapter=agy` 通过 SSH `exec` 通道运行 `agy usage --json`（不干扰终端）；`tui:claudeCode` 经 `GET /api/harness/remote/hosts/:hostId/usage?adapter=claudeCode` 先以 `claude auth status --json` 读取非隐私订阅档位，再在空闲且输入框为空、由我控制的远端 CC 终端里按需执行 `/usage` 读屏解析并按 `Esc` 关闭（期间抑制中栏瞬时对话框提示；忙碌、未开终端或遇限流时回退该主机内存缓存并给出提示）。

账号额度弹层共用内核、位置、套餐与刷新入口。本机 Codex 使用原生登录账号的限额，模型桥不提供该账号的额度。当前模型分组优先显示，顶栏取适用常规窗口中的最低剩余百分比，排除额外用量和其他模型的专属周限额。未知和停用窗口不绘制进度条。弹层打开期间仅在本地更新倒计时；重置时间已过时提示刷新。断开连接或退出登录后清除当前目标的前端快照，刷新失败保留上次数据时注明缓存。

Claude Code 的 `/usage` 就绪判定与额度解析只读取当前面板正文，排除底部的单会话费用汇总。窄终端滚出标题时，从底栏向上跳过空行与底框，在当前区段内确认额度标记，避免把上方历史输出中的百分比或告警当作额度。周限额名称允许在括号前或括号内折行，剩余部分可与百分比同行。重置说明可跟在百分比后或单独显示。

### 6.2 新建与左栏（`TV-D11`）

- **草稿态**：中栏新会话视图分两行选择远程主机（已连接标识或连接按钮）与远端目录。目录默认取当前工程在该主机上的同步绑定远端路径，没有就用主机的默认远端目录；可「浏览」（复用 `dirTreePicker.vue`）。
- **发出第一条**：主机未连接时走现有连接流程（含指纹确认）；在所选目录开新终端（`launch: claudeCode`，持久化按主机偏好，以新的 `--session-id` 启动）；等适配器空闲后经 compose 发出第一条消息并绑定。启动时遇到信任目录、登录、引导等对话框按 §6.5 提示去终端完成，完成后自动发出。
- **会话索引**：本机 `<data>/harness/ccSessions.json` 只记元数据：会话号、适配器（`claudeCode` / `agy`）、主机、受管 tmux 会话名、远端目录（会话的启动目录，续接要用；接入已有终端时还读不到就先留空，读到后补上）、所属工程目录、创建时间、最近活动时间（新建、接回、改名，以及终端里的 CLI 开始或结束一轮时更新（空闲时自己压缩上下文不算），左栏与手机列表按它排序；左栏还与远端扫描到的时间比较，取较晚的，在别处接着聊过的会话也会排上来；Claude Code 扫描的是最后一条对话的时间，因为关掉、重开会话或空闲压缩时它也会改写记录文件，其余内核用记录文件的修改时间）、最近一次启动选的模型与思考强度、实际会话号与索引会话号不同时的实际会话号（`lastSessionId`：`agy` 新建后首条消息生成的真实 UUID，或旧版本 `/clear` 后记下的会话号）及是否确认存在可读历史（`hasHistory`），不记任何会话内容。终端号只在本次运行内有效。列表查询按主机复用受管终端映射，单项查询只认领匹配的条目，查询本身不写盘。索引修改落盘成功后再替换内存版本。终端里的 CLI 换会话时由后端拆分索引（`RemoteHub::ccFollowTranscript`，`TV-D21`）：终端号与受管 tmux 会话名移到新会话的条目，原条目留作已结束的历史；`agy` 首条消息补上真实 UUID 只写 `lastSessionId`，不算换会话。重启 Coda 后受管 tmux 终端接回时，凭索引认回会话；只接回索引里没认领到终端的会话，后端对同一个 tmux 会话的并发接回只开一个终端，远端会话已不在时记为已结束（清掉 tmux 会话名，不再尝试）。后端确认远端受管会话已不在（CLI 退出）或把它结束后，同样清掉条目的 tmux 会话名；没有终端却仍留着会话名，表示连接断开（手动断开、需交互认证的主机掉线、重连放弃）而远端可能还在运行。
- **左栏**：列本工程下含可读历史的远程 TUI 主会话（`tui:claudeCode` 与 `tui:agy`），带内核标志与运行状态标记（沿用左栏现有的进行中转圈与等人标记），自动过滤无可读历史信息的空对话与远端主会话拉起的子会话。连上远程主机后，前端经 `remoteHistoryScheduler.ts` 按主机与已绑定工作区归组，调用 `POST /hosts/:hostId/cc/history/batch`（缺省 `limit: 10`，返回 `groups`、`hasMore` 与 `durationMs`）默认只读取各已绑定工作区的前 10 条主会话；后端在单次 SSH 内合并扫描一批工作区与多内核（字节预过滤减少 JSON 解析、一次打开只读 `conversation_summaries.db` 按时间倒序流式早停，Claude Code 跳过 `agent-*.jsonl` 与 `isSidechain` / `agentId` 子代理文件并筛掉空文件与仅含元数据/隐藏设置命令的记录，`agy` 按 `parent_conversation_id` / `nesting_depth` / `agent_name` / `conversation_parents` 排除子代理并在 `transcript.jsonl` 与无 Python 回退层双重拦截 `SYSTEM_MESSAGE` 起步且要求存在真实 `USER_INPUT`），并与前端一起根据实时 RTT、SSH 通道余量与请求耗时 EWMA 自适应调节单机/跨主机并发度与分批大小（当前激活工程与用户点击展开优先调度）。左栏每个项目默认仅展示最近 10 条会话，其余折叠，用户点击「展开更多」后再按需读取该工程的其余本机 ACP 与远端主会话。标题优先取远端权威会话标题（Claude Code 严格按 `custom-title` > `ai-title` 并辅以输入框顶分隔线会话名即时同步，`agy` 只读 `conversation_summaries.db` 的 `title`，首屏、终端跟踪与跟读流异步生成时均实时同步至中栏顶栏、左栏与右栏终端标签，不落盘对话正文），缺省回退 `preview` 或首条可读用户消息，还没有时用远端目录名与时间；右栏远端后台受管 tmux 会话亦优先展示索引标题或 CLI 窗格标题。
- **终端结束与未入索引远端历史**（`TV-D16`）：已结束的索引会话与左栏自动发现的远端历史会话均可直接点击只读查看。主机连着时经 `GET /cc/sessions/:sessionId/conversation[?before=&limit=&hostId=&adapter=&cwd=]` 在远端定位会话记录（索引会话用 `lastSessionId`，未入索引的远端历史按查询参数里的 `hostId` / `adapter` / `cwd` 定位）只读分页，不推送也不先开终端；没连上时，入了索引且有本机缓存的会话按缓存离线只读（`TV-D20`），否则提示连接。发消息或「继续会话」即在原主机与目录以 `--resume` / `--conversation` 新开受管 tmux 终端（可带新选的模型与思考强度），后端换掉原条目或新登记索引并沿用标题、创建时间与所属工程；有消息就等就绪后发出。原会话其实还在跑（终端还开着，或 Coda 重启后尚未接回而远端受管 tmux 会话仍在）时不另开，返回 `409`（`CC_SESSION_OPEN` / `CC_SESSION_ALIVE`），免得两个 CLI 写同一份会话记录。前端收到 `CC_SESSION_ALIVE` 时改用 `attachSession` 接回那个受管会话，就绪后把这条消息发出一次（空闲直接发，工作中按原生排队；正等人作答、超时、接回或发送失败都退回草稿）。横幅区分「连接已断开，远端会话可能仍在运行」与「终端已结束」；手动断开的会话重连后仍不自动接回，发消息、「继续会话」或「打开终端」时才接回。左栏菜单「删除」移出索引并在本机记下隐藏名单（`coda.harness.cc.hiddenHistory`），终端开着时一并结束（远端结束失败时条目保留并报错，主机已删除时照常移出），远端会话记录文件保留，仍可在草稿态「历史会话」里续接并自动取消隐藏。
- **空闲自动结束**（`TV-D18`）：主机设置里的「空闲终端自动结束」（`idleCloseMinutes`：缺省 120 分钟，`0` 为不自动结束，接口接受 10 分钟～7 天；界面给 30 分钟、1、2、4、8 小时与 1 天）。后端每分钟巡检本机接着的远程终端，空闲时长取屏幕内容（巡检时比对内容哈希，TUI 原样重画不算变化）与最近一次输入、改尺寸、接回、控制权换手里较近的那个；到点后只在确认安全时结束：终端在运行且没在关闭、Harness 没在接管；CLI 终端还须适配器为空闲、输入框为空（幽灵补全不算）、页脚没有后台任务（等人作答、工作中都不结束）；再经远端进程树核对（`procTree::quietForIdleClose`，只用 POSIX `ps -o pid=,ppid=,args=`，命令失败、输出被截断或缺结束标记、找不到根进程、看不到 PID 1（`hidepid` 之类看不全）一律按忙）：受管 tmux 会话只能有一个窗格；普通 shell（tmux 为窗格进程，普通终端为包装 `sh` 唯一的子进程）须是交互 shell（程序名认得、后面只有选项且没有 `-c`），除 powerlevel10k 的 `gitstatusd` 外没有子进程（前台作业、`&` 后台作业、被 `exec` 换成别的程序或脚本都不算空闲）；CLI 终端里除了通往 CLI 的祖先链与 CLI 自己的后代，不能有别的进程，Claude Code 的后代里还有 Bash 工具命令（`shell-snapshots/snapshot-`）也按忙。Codex 仍不能稳定识别后台终端，暂不自动结束。普通 shell 敲了没回车的命令行看不出来，会随终端结束；zsh 的 pure 等主题常驻异步子进程时 shell 永远不算空闲（安全方向，不会误杀）。还在干活的过 15 分钟再核对，期间有新动静则重新计时。中栏会话结束前先把记录同步进本机缓存（最多等 60 秒），同步期间屏幕变了或有了输入就不结束。受管 tmux 终端连同远端会话一起结束，普通终端关闭通道；随后广播 `term.idleClosed`（终端、主机、标题、时长，中栏会话带会话号），前端提示「空闲超过 N，已自动结束」。只在 Coda 运行且主机连着时生效；没在本机接着的远端后台受管会话不处理；Coda 重启或接回后重新计时。
- **打开终端**（`TV-D19`）：左栏远程 TUI 会话（CC 与 `agy`）菜单「打开终端」，已结束会话横幅与 `+` 菜单里的「打开终端」，前端 `ccSession.openInTerminal`：终端开着直接用；主机没连上时提示先连接；否则按「继续会话」同一路径续接（遵守 `CC_SESSION_OPEN`，`CC_SESSION_ALIVE` 时接回原终端），拿到新终端后在右栏远程面切到它（展开右栏、选中主机与终端）。同一会话同时只续接一次：前端按会话合并正在进行的打开，后端 `ccCreate` 对正在续接的同一会话返回 `409 CC_SESSION_OPEN`。
- **仅结束终端**（`TV-D19` 增补）：左栏远程 TUI 会话终端开着且主机在线时，菜单有「仅结束终端」，确认后（CLI 正在工作时提示会中断当前回合）对该会话的终端调 `DELETE /terminals/:terminalId?mode=kill`：受管 tmux 连同远端会话一起结束，普通终端关闭，CLI 随之退出。与「删除」不同，会话索引与左栏条目保留，后端在终端结束后照常补同步本机缓存（`TV-D20`），效果与空闲自动结束（`TV-D18`）相同，之后可再「打开终端」在原目录续接。
- **本机缓存**（`TV-D20`）：只缓存入了索引的会话，按远端会话记录文件分开存（每条会话取 `lastSessionId ?? sessionId` 对应的文件；`/clear`、`/new` 换会话后新旧会话是两条，各存各的，`TV-D21`）。同步时机：中栏读末页成功后、终端开着且有动静时至多每 2 分钟一次、终端结束后补一次、空闲自动结束前一次；每次从上次缓存到的偏移起经现有 `readRaw` 与展示级映射追平（一次至多读 64 MiB，余下下一轮接着），远端文件变短或换了文件就从头重建，超过 16 MiB 的单行与远端分页一样跳过。读取：主机没连上、或远端定位 / 读取失败时，`GET /cc/sessions/:sessionId/conversation` 与 `?after=` 增量改按缓存切页，响应带 `cachedAt`（上次同步时间，毫秒）；往前翻到缓存还没同步到的位置（末页是从远端读的、缓存还差一段）时报 `409 CACHE_BEHIND`，不跳过中间那段。中栏横幅写明「正在离线查看本机缓存的记录（同步于 …）」，连上后照常读远端并恢复推送（读缓存途中连上的，读完自动向远端追平）。缓存文件只追加完整的行：追加接在记下的有效长度之后，先截掉上次写到一半的残行，写失败也截回；文件被删后不另建缺头的文件，下次从头重建。同一文件同时只有一个同步在写，同步期间又有人要同步时跑完再跑一遍（终端结束后的补同步不会被正在跑的那次吞掉）；同步期间会话或主机被删，写入与删除互斥，删后不会再写回。跳过超长行读的字节不计入单次预算。离线时不能发消息、续接或打开终端。只缓存展示级条目与元数据（单条全文、子代理记录、图片不缓存，离线时点开会报未连接）。

### 6.3 右栏跟随（`TV-D12`）

- 中栏切到某个 CC 会话（或新建完成）时，右栏远程面正开着终端视图，就把它切到该会话的主机与终端；右栏收起、在看文件或在检视面时不动它。
- 从右栏点终端标签时中栏是否跳转，沿用现有规则（默认不跳）。

### 6.4 行渲染与输入框（`TV-D5`）

- 行（用户气泡、正文、思考、工具、工具组、时间线）在公共目录 `src/rows/`（`messageRows.vue`、每条消息一个的 `messageRow.vue`、`toolStep.vue`、`toolMeta.ts`、`rowStyle.scss`），`agy`、`dsh` 与远程 TUI 共用，保证几种内核长相一致：连续的思考与工具步骤排成单列，运行中只露最近 3 行，结束后收成一行图标计数（设计规范 §11.13）；各内核的消息时间与气泡操作栏统一（时间在操作按钮之前），远程 TUI 与子代理的操作栏只有复制。
- 正文里的路径都在远端主机上，不当成本机文件打开、不解析成本机图片。中栏的链接由 `rows/conversationLinks.vue` 统一识别，各内核共用，消息组件不各自处理：
  - **认哪些**：正文与工具输出里的文字按终端同一套规则识别（[`harnessRemoteDesign.md`](./harnessRemoteDesign.md) §4.5 的网址与文件路径），相对路径依次接到终端用过的目录与会话目录，经 `files/stat` 核实存在才算；涉及文件、改动标题、附件与资源链接用 `data-link-path` / `data-link-href` 标明，Markdown 里的文件链接由宿主写 `data-link-href`，读写文件的步骤写 `data-step-path`。本机会话按工程文件索引核实。
  - **怎么开**：单击打开，拖动选中文字不算；落在步骤行等点击另有用途的控件里时，按住 Ctrl（macOS 为 ⌘）点击。远程文件用终端那个只读查看框并定位到行，目录在右栏「远端文件」进入，指向远端本机的网址先转发端口；本机文件在右栏「文件」打开并标出行号。
  - **右键菜单**：远程文件与目录可下载到本机、在远端文件中显示、复制路径；本机文件可打开、在文件管理器中定位、复制路径；工程以外的右栏打不开，没有「打开」，单击就是在文件管理器中定位（只选中，不打开）。
  - **任务详情弹窗**里同样识别；要在右栏看的内容（本机文件、远端目录、「在远端文件中显示」）先收起弹窗再打开。
  - **看得出能点**：屏幕上核实过的行内代码与文件链接常驻下划线，其余文字悬停时才显示，悬停片刻说明点开会怎样；用 CSS 自定义高亮绘制，不改动消息内容，也不影响选中与引用。
- 新路由 `POST /terminals/:terminalId/compose`（严格本机），动作与 `vpsTerminalSend` 相同（`message`、`files`、`command`、`key`、`queue`），走 `sendPipeline.rs`，以真人身份写入；Harness 接管中则先收回再发送，Harness 当前工具调用收到 `CONTROL_RECLAIMED`。发给 Claude Code 的常规多行消息（不超过 80 行且不超过 8000 UTF-16 单元）按行拆成不超 600 单元的短 bracketed paste 并以 `Ctrl+J`（`0x0a`）换行，避免触发 CC 折叠粘贴与 `<pasted_content>` 外部粘贴包裹；同时适配器识别滚动输入框（`─── ↑ N more ───`）与输入框内的多行编号清单，防止回显确认误判。
- 工作中发送按 CC 的排队行为（回车即排队并写 `queue-operation`）显示「排队中」，进会话后消失；停止按钮发 `Escape`；斜杠命令原样作为 `command` 发送；附件走现有上传，类型不限，单条至多 20 个、合计 1 GiB：从 `+` 菜单选择或粘贴的单个文件至多 25 MiB，拖入的按本机路径流式上传、单个至多 200 MiB，不支持文件夹。发送时先传到远端上传目录，图片粘贴路径由 CLI 识别，其他文件以「附件：路径」逐行写在正文最前，随上传目录清理，不进项目目录。
- **拖入文件**：整个会话区接收，拖动时盖上两处落点：上方「放进会话目录」作为正式文件传到终端当前目录（可以是文件夹，同名时先问，会话已结束而主机在线时也能用），传完把远端路径填进输入框；下方「附到消息」即上一条的附件。新会话还没有目录、主机未连接或浏览器里没有本机路径时只有「附到消息」。上传与下载的进度排在输入框上方，可取消，失败的可重试；取消附件上传时不发送，内容放回输入框。`+` 菜单的「远端文件」在右栏打开会话目录。
- 终端输入框里已有半句时返回 `PROMPT_NOT_EMPTY`：中栏提示并提供「清空终端输入框后发送」或「去终端」，清空用 `Ctrl+U` 加退格循环（工作中也安全；不用 `Esc`，工作中会打断、空输入框连按两次会打开回退菜单），每轮核对输入框已空。后端按 `vt100` 单元格属性（SGR dim、中性灰前景与首字软件光标）把终端里的幽灵自动补全建议 / 占位文字视为空输入框，不误报 `PROMPT_NOT_EMPTY`，也不会在重按回车或回显确认时将其当成已输入正文；空闲时提取 CC 的幽灵补全（去掉 `↵ send` 等尾注并排除静态占位符）经 `term.live` 的 `suggestion` 同步到中栏输入框内以淡色展示，按 `Tab` 填入。
- 中栏草稿与待取回队列按会话分别保存在当前窗口内存中。退出、卸载 Harness 或主动删除会话后不保留，附件不落盘。发送失败时，若还停在原会话且输入框为空，直接恢复原文、按序排列的附件、每条引用及其回复。已有新稿、切走或中栏组件已卸载时，整条消息单独排队。每次「取回草稿」先把当前内容放到队尾，再取出最早一条供查看、复制或编辑，不合并、去重、截断或自动重发。
- 启动、上传失败或远端明确拒绝时可以手动再发。提交后断线、回执不明时保留「可能已收到」提示，先核对记录再决定是否发送。冲突卡未处理前禁止普通发送。上传结束及清空终端输入框前重新核对会话与终端；续接换号、切换终端或离开时只保存可编辑内容与送达状态，丢弃冲突卡的终端目标和已上传路径。

### 6.5 对话框（`TV-D6`）

- MVP：适配器报 `awaitingHuman` 时，中栏末尾显示一行「需要在终端作答」（注明对话框种类，如权限确认、信任目录），按钮打开右栏远程面、切到该终端并聚焦；作答后自动消失。
- TV5：权限菜单在中栏渲染成卡片，选项从屏幕解析，点选时带适配器给的对话框稳定指纹，后端核对画面未变后再发按键，变了返回 `DIALOG_CHANGED`；信任、登录、引导类始终只去终端。
- 终端面板（2026-12-26，桌面与手机相同）：`/config`、`/mcp`、`/usage`、`/resume` 等没有编号的面板，以及多选、多题提问，按上边线识别后把整块画面（`live.dialog.screen`）与按键区（`keypad`、`hints`）带到会话里，方向键、Tab、空格、回车、Esc 与打字经 `compose` 的 `key` / `input` 写回终端。方向键与 Esc 不要求画面完全一致，选项编号与文字仍核对指纹。
- 运行中：`compose.recall` 撤回排队消息并放回输入框，`key: "Ctrl+B"` 把前台命令转到后台（`live.canBackground` 时提供）；Claude Code 的消息以半角 `!` 开头且为单行时直接执行命令，全角 `！` 按普通消息发送。
- `/rewind` 后的新消息与被回退的那条同一上级（条目的 `parent`），两端据此隐藏被回退的一段。
- 索引里的模型跟随会话记录的实际回复更新（`ccLearnModel`），续接与 `/clear` 后的新会话不退回启动时的模型；同一模型的别名（含 `[1m]`）保持原样。

### 6.6 输入框状态条

- 显示模型、思考强度、权限模式与上下文用量（取自 §4.2 的 `meta`；权限模式另以终端页脚为准）。
- MVP 只显示，点一下聚焦终端；TV5 再做切换：权限模式发 `Shift+Tab` 并核对页脚，模型发 `/model`。
- 样式沿用 ACP 输入浮岛（模型图标、思考滑块只读态），不另做控件。
- **增补（`TV-D14`、`TV-D17`）**：输入浮岛与 `agy` 同一结构——左侧 `+` 菜单（添加文件、去终端或继续会话）与模型弹层，右侧 Coda 同款思考强度滑块（`low` / `medium` / `high` / `xhigh` / `max`，另有「默认」）、上下文用量、权限模式图标菜单，右下角发送 / 停止按钮簇；样式与展开 / 收起由 `src/rows/composerStyle.scss`、`src/rows/composerExpand.ts` 与 `agy` 共用。
- 新建与续接：模型与思考强度是启动参数（模型给别名，如选择器里的 `Opus 5.5` 传 `--model opus`，带 1M 上下文的加 `[1m]`；「默认」不传），新建按本工程上次的选择，续接按该会话上次的选择；后端校验取值后再拼进启动命令。
- 会话中：`compose` 的 `switchModel { model?, effort? }`——空闲时后端发 `/model`，等选择器出现，按名称找到目标（名称一致优先，其次按开头、再按包含，模型全名先去掉 `claude-` 前缀与日期），方向键移过去，读选择器里的强度行（`◉ xHigh effort ←/→ to adjust`）按 `←` / `→` 调到目标并逐次核对，按 `s`；返回选中的模型名、强度与选项列表（前端按主机记住，作模型弹层的列表，未见过时用别名列表）。找不到模型返回 `MODEL_NOT_FOUND`，所选模型不支持调强度返回 `EFFORT_UNAVAILABLE`，都先按 `Esc` 关掉选择器、原样保留。选择器的强度行不入对话框指纹，移动高亮、调强度不算画面变了。自己切换期间不弹模型选择卡。命令输出不进会话，新模型与强度立即显示在浮岛上（`TV-D15`）。

### 6.7 远程 Codex

- **入口**。本机 `acp:codex` 和远程 `tui:codex` 共用顶栏图标。远程草稿可选择主机与目录，首条消息在受管 tmux 里启动 `codex`。也可以在侧边栏选中已运行的 CLI 终端，点击会话横条的「在中栏打开」按钮。已绑定的直接选中，未绑定的使用同一终端，不启动第二个进程。中栏与右栏共用原生输入及中断，模型和权限由远端 CLI 管理，登录和需要原生菜单操作的步骤可切回终端。远程 Codex 不展示本机账号额度。
- **身份与历史**。延迟生成的线程用本地索引号占位，首次定位后用 `lastSessionId` 指向真实 UUID。首发前或附件上传期间若终端先报出真实线程号，中栏先重读索引，确认原会话与终端仍匹配后才发送。从侧边栏或中栏启动时，仅本次命令通过 `-c` 让 Codex 状态栏显示线程号、模型与目录，不改用户配置文件。跟踪器只采用真实输入框下方的完整线程 UUID、交互进程持有的 rollout 或已知续接标识。npm 启动器会进一步核对原生子进程。不会按同目录的文件时间猜测。接入已有终端时若无法确认线程，则提示在远端执行 `/statusline` 将 Session ID 设为首项或拉宽终端；仍无法确认时继续在右栏操作。中栏发送携带发起时的 `expectedSessionId`，每段输入和提交回车都在输入闸门内核对绑定，发现终端换线程或已退回 Shell 时拒绝过期输入。历史只从远端 Codex 会话目录下的日期子目录读取 `rollout-*.jsonl`，按目录筛选并排除子代理。已有索引支持离线缓存。批量发现依赖远端 Python 3，对近期文件和每个文件的首段有扫描上限，缺失的扫描结果不删除或隐藏已索引的历史。续接按原目录校验线程后运行 `codex resume <UUID>`。
- **显示**。从 `response_item` 取可见消息、公开推理摘要和工具调用与结果，过滤环境注入，不重复显示 `event_msg` 里的消息副本。屏幕实时层识别工作提示、文本与工具区域，最终以记录为准。子代理独立记录、远程额度解析和自动代选模型不在此适配内。
- **验证边界**。本机用隔离的 tmux、Codex CLI 0.177.3 和模拟模型端点核对过会话记录、目录过滤、启动与工作状态、`/new` 前后状态栏 UUID 和 `codex resume` 续写同一记录。用模拟宿主在浏览器检查了远程草稿、已有终端接入与中栏消息显示。把实际屏幕样本送入隔离的终端注册表，验证无标识时拒绝接入、切换时保留历史、阻止旧输入的回车与过期请求。真实远程 SSH、不同 CLI 版本及跨机重连待实测。

## 7. 终端观感（`TV-D8`）

- **字号**：终端聚焦时 Ctrl / ⌘ + `=` / `-` / `0` 调整，「⋯」菜单里也有；全局记住（`localStorage` 的 `coda.harness.terminalFontSize`，11–24）；改字号后重新适配尺寸、同步 PTY 大小。
- **留白**：屏幕四周按 D70 排版留 12px，适配尺寸时扣掉。
- **手机操作期间**：按手机的行列显示，放不下时整体缩小；手机离开后恢复本窗口的行列（[接力直达](./harnessRelayDirectDesign.md) HD-D14）。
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

- **契约**：`packages/contracts/src/harnessRemote.ts` 与 `crates/codaHarness/src/remote/api.rs` 逐字段新增条目类型、`term.transcript`、`term.live`、`compose` 请求与 CC 会话索引类型；订阅请求增加 `conversation`、`resync` 与 `seq` 选项；`packages/contracts/src/harnessAcp.ts` 的 `HarnessKernelId` 加 `tui:claudeCode`。
- **后端**：`remote/transcriptView.rs`（展示级映射）、`transcriptTail.rs`（跟读与订阅）、`liveRegion.rs`（实时区提取）、`ccSessions.rs`（会话索引与接回认领）、`hubConversation.rs`（分页、按需取、compose），`connection.rs` 新增 `Tail` 流类别；`crates/codaRuntime/src/routes/harnessRemote/` 新增路由（会话列表、分页、按需取、compose；新建复用现有开终端路由并加 CC 会话标记）并登记守卫。
- **前端**：`src/cc/`（会话存储与合成、中栏视图、草稿态位置选择、状态条）、`src/rows/`（从 `acp/` 抽出的公共行），`harnessPage.vue` 切换条图标化与 CC 段、右栏跟随，`leftRail/harnessLeftRail.vue` 列出 CC 会话，`remote/terminalView.vue` 与 `terminalTheme.ts` 观感。
- **宿主契约**：未升 `harnessHostVersion`（仍为 `6`，复用现有 `remote` 桥与可选 `modelIcon`）。

## 10. 拍板记录

Q1–Q5（入口、左栏、右栏跟随、实时正文、Codex）与各次增补（模型与提示、历史会话、输入框统一、空闲 / 打开终端 / 本机缓存）由维护者于 2026-12-08～10 拍板，结论已写入 §1.4（`TV-D10`～`TV-D20`）；2026-12-10 维护者另定远程 Claude Code 里 `/new` 后左栏要新起一条对话、不能把老对话再调出来（`TV-D21`）。总原则：不是「只做远程终端」，而是不用 `claude -p`、只用 TUI；本机 CC 内核是 MVP 之后的方向（`TV-D1`、§12）。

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
| `/clear` 后 CLI 换新会话 id、写新文件，原 `--session-id` 文件不再增长；`~/.claude/sessions/<pid>.json` 随之更新 | 跟读要按进程重新定位（`locateClaudeByProcess`），不能只认启动时的会话 id；换会话后左栏新起一条（`TV-D21`） |
| 新目录首次启动先出「Quick safety check … trust this folder」 | 现有 `trust` 对话框；中栏只提示去终端 |
| 每条 `assistant` 记录一个内容块，`message.usage` 与 `message.model` 每条都有；`ai-title` 在第一轮早期写入并随后重复 | 状态条取最后一条的模型与用量；标题取最新的 `ai-title` |

## 14. 实施落点

各阶段均已合入 `dev`；端到端用例在 `crates/codaHarness/tests/termViewE2e.rs`（测试 sshd + 模拟 TUI `tests/fixtures/fakeClaude.sh`，不动用真实 CC 额度）。界面全部待 Mac / Windows 实机验收。

| 阶段 | 落点与要点 |
| --- | --- |
| TV0 | 实测与脱敏夹具（§13），`TV-D13` 定为显示未完成正文 |
| TV1 | `remote/terminalFont.ts`（字号全局一份、11–24、快捷键与「⋯」菜单三项、中文等宽回退字体栈）；`terminalView.vue` 行高 1.15、`customGlyphs`、`rescaleOverlappingGlyphs`、四周 12px 留白、细滚动条；底板沿用 `--uiTerminalBg` |
| TV2 | `convApi.rs`、`transcriptView.rs`（按 TV0 实测宽容映射）、`transcriptTail.rs`（`tail -c +N -F`，轮询兜底，按进程登记跟上换文件）、`hubConversation.rs` 与路由，事件 `term.transcript` / `term.live`，订阅加 `conversation` |
| TV3 | 后端 `compose`（真人输入：收回 Harness 控制权、空闲直接发、工作中原生排队并按 `queue-operation enqueue` 核对、`AWAITING_HUMAN`、`PROMPT_NOT_EMPTY`）；`ccSessions.rs` 本机索引与新建 / 列出 / 改名 / 关闭 / 认领 / 远端历史路由，`--resume` 续接贯通受管 tmux 启动脚本；跟读在订阅后才开始，不超过 1 MiB 的记录文件从开头读（新会话首条消息才建文件）。前端 `src/rows/` 公共行、`src/cc/`（`ccSession.ts`、`ccMessages.ts`、`ccConversation.vue`）、切换条 CC 段、左栏 CC 会话、右栏跟随 |
| TV4 | `liveRegion.rs`（§5.2，60 ms 节流、内容变了才发、空闲发 `null`、序号全局递增），与结构层跟读同一任务并行；前端把运行中工具输出填进还没结果的调用、正在生成的正文接在末尾，按规范化文本去重。主机连上后按索引自动接回受管 tmux 会话（成功或远端会话已不在时记为已处理，其余失败有限次退避重试并在最终失败后提示一次，手动断开的不弹回） |
| TV5 | 实时层在等待主人时带对话框（标题、选项、选中项、指纹，`/model` 选择器标为 `picker: model`）与页脚权限模式；`compose` 加 `mode`（`Shift+Tab` 循环到目标并核对页脚，没有则转回原模式并返回 `MODE_UNAVAILABLE`）与 `modelPick`（核对指纹后方向键移到所选项再按 `s`，绝不回车）；中栏作答前一律核对画面未变（`DIALOG_CHANGED`）；子代理记录路由 `GET /terminals/:id/conversation/subagent?agentId=`（主会话记录旁 `<sessionId>/subagents/agent-<id>.jsonl`，只读末尾 4 MiB、至多 400 条）；前端对话框卡片（需要打字的选项与第 10 项之后去终端）、权限模式菜单、子代理展开（`rows/subagentSlot.ts`、`cc/ccSubagent.vue`）、草稿态接入已有 CC 终端与远端历史续接 |
| TV5 增补（`TV-D14`～`TV-D17`） | `OpenTerminal` / `CcCreate` 加 `model`、`effort`（校验后拼进启动脚本，只对新建与续接，接回不加）；`compose` 的 `switchModel`（§6.6）；元数据折进 `/model`、`/effort` 输出；实时层跳过转圈行下附注、`informational` 不映射；`GET /cc/sessions/:sessionId/conversation` 与 `PATCH` 的 `lastSessionId` / `ended`；受管 tmux 会话接回加锁，同一会话只开一个终端；输入浮岛与 `agy` 共用 `composerStyle.scss` / `composerExpand.ts` |
| 远程 `agy` 中栏适配 | 复用中栏远程 TUI 管道（无新路由），只读 `log/cli-*.log` 进程映射、`conversation_summaries.db` 与 `brain/<uuid>/.system_generated/logs/transcript.jsonl`，不碰凭据、不用 `agy -p`。`CcSession` / `CcCreate` / `CcHistoryRequest` 加可选 `adapter`（缺省 `claudeCode`）；启动参数 `--model` / `--effort`，续接 `--conversation <uuid>`（新建首条消息生成真实 UUID 后回写 `lastSessionId`）；`transcriptView.rs` 按 `Format` 映射 `USER_INPUT` / `PLANNER_RESPONSE` / `GENERIC` / `SYSTEM_MESSAGE` / `ERROR_MESSAGE`（按 `step_index` 配对工具调用与结果）；跟随 `/resume` 与 `/new` 换文件，单条全文补读 `transcript_full.jsonl`，子代理记录直读 `brain/<agentId>/…`；适配器识别盲文转圈行、输入框下方子代理 / 后台任务状态槽（`LiveView.tasks`）、页脚模式 / 模型 / 强度 / 后台计数、内联权限横幅（`Ctrl+K` / `Alt+J`）、`Switch Model` 选择器与思考强度滑块（`effortLevels`，`Enter` 确认）；左栏与续接只列主会话（按父会话 / 深度 / 代理名与首条真实 `USER_INPUT` 排除子代理）。前端 `HarnessKernelId` 加 `tui:agy`，草稿态「本机 / 远程主机」切换 |
| 增补（`TV-D18`～`TV-D20`） | `idleClose.rs` 空闲巡检（主机档案 `idleCloseMinutes`；`Terminal.lastActivity` 不再随输出刷新；`procTree::quietForIdleClose`；事件 `term.idleClosed`）；`ccCreate` 续接占位（同一会话并发续接 `409 CC_SESSION_OPEN`）；`convCache.rs` 本机缓存与 `hubConversation.rs` 离线回退（`ConvPage.cachedAt`、`CACHE_BEHIND`），删除会话与主机时清缓存、每小时清理。前端主机设置「空闲终端自动结束」、自动结束提示、`ccSession.openInTerminal` 与左栏 / 横幅 / `+` 菜单「打开终端」、离线横幅 |
| 增补（`TV-D21`） | 修复 `/new`（`/clear` 的别名）后串回老对话：`tracker.rs` 的 `locate()` 改为进程登记的当前会话优先（CC 经 `transcript::claudeCurrentOfPid` 一次往返读登记并查文件；读不到登记才按终端最近采纳的会话、再按启动 id），定位结果统一经 `adoptTranscript` 落下；`ccSessions.rs` 的 `ccFollowTranscript` 拆分索引（换回已有会话沿用那一条，那条还接着别的终端时不抢；`agy` 只有新建且终端从未采纳过会话时才把首个真实 UUID 记成 `lastSessionId`），拆分后终端标题复位为默认名，换适配器时清掉终端采纳的会话；`TerminalView.agentSessionId`。前端 `ccSession.ts` 去掉按路径回写 `lastSessionId`，收到 `reset` 或 `agentSessionId` 变化时重读索引并跟到新会话（仅在续接替换原条目时迁移草稿，原条目仍在或主机暂时断线时保留原草稿和失败回执），同一终端换到别的会话时重新订阅，终端标题回写跳过已换到别的会话的条目。`termViewE2e` 按拆分改写断言（2026-12-12 在 Linux 测试 sshd 上运行通过；模拟 CLI 夹具 `fakeClaude.sh` 改为逐字节读取，修正 tty 把回车转成换行导致首条消息不提交） |

