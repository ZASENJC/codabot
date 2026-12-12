# Coda Harness 远程工具包开放设计（T0–T4）

> 状态（2026-12-10）：T1–T4 已合入 `dev` 并默认开放；2026-12-07 macOS arm64 / Windows x64 首轮实机验收发现的 7 个缺陷已在 `dev` 修复，待实机复验（§10、§11）。本文是「把 Harness 侧边栏 VPS 远程的全部功能做成工具包，并开放给内嵌 codacli、外部 ACP 内核与对外 MCP」的唯一设计文档；远程侧边栏本身的边界仍以 [`harnessRemoteDesign.md`](./harnessRemoteDesign.md) 为准，ACP 接入以 [`harnessAcpDesign.md`](./harnessAcpDesign.md) 为准，本文只写开放所需的增量与对它们的修订。

## 1. 目标与已定决策

### 1.1 目标

- **补齐**：侧边栏能做的事（主机连接、终端、远端文件栏、端口转发、远端 Git 审阅、镜像同步的控制与冲突处理、工作树工程）都有对应的 `vps*` 工具，模型不再只能靠 `vpsExec` 拼命令。
- **开放**：同一份工具实现，经三个出口给不同的 Harness 用：
  1. **内嵌 codacli**：Coda 对话与 Harness 回合（现状，补齐后自动获得新工具）。
  2. **外部 ACP 内核**：首期 Antigravity（`agy acp`），以后接入的 ACP 内核同法。
  3. **对外 MCP 客户端**：codacli 终端形态、Claude Code、Codex 与其他支持 MCP 的 Agent。
- **不降安全**：侧边栏原有的人机同控、主人授权卡、外传闸门与信任门在三个出口上都成立；做不到的部分（外部 Agent 用它自己的本机工具做的事）在签发授权时如实告知主人。

### 1.2 已定决策（T0，2026-12-06 用户拍板）

| 编号 | 议题 | 决定 | 落实章节 |
| --- | --- | --- | --- |
| `T-D1` | 范围 | 全部都做：补齐工具，并开放到内嵌 codacli、外部 ACP 内核与对外 MCP | §2、§5、§6 |
| `T-D2` | 一份实现 | 工具仍只在 `crates/codaRuntime/src/builtinTools/harnessRemote*.rs`（插件外壳与按功能拆出的子模块，§8）实现；执行器改为接收调用方 `RemoteCaller`（§3），三个出口共用同一执行器，不另写 MCP / ACP 专用实现 | §3 |
| `T-D3` | 外部来源的主人授权 | **只在 Coda 桌面弹**：外部来源（ACP、对外 MCP）需要主人授权的调用进入「外部授权收件箱」，由 Harness 页面渲染、主人点选；外部客户端自己的确认（MCP elicitation、ACP 客户端自动批准）一律不算主人授权；没有打开中的 Harness 页面时直接拒绝 | §4 |
| `T-D4` | 外部来源的接管时长 | **跟随会话**：外部来源的接管、借用「本会话都允许」与开新会话的接管，在 MCP 会话断开、ACP 会话关闭、授权吊销或 Coda 停服时自动交还，不设固定时长 | §3.2 |
| `T-D5` | 落地方式 | 立项分支按 T1–T4 分段提交，经维护者确认后合入 `dev`（已完成，分支已删除） | §9 |
| `T-D6` | 只给真人的操作 | 下列操作是安全闸本身，**不做成工具**：新增 / 编辑主机与凭据、信任或更换主机指纹、批准信任门待审、同意 tmux 持久化配置与远端助手安装、结束（kill）远端会话、删除同步绑定、OSC 52 开关、清理远端痕迹 | §2.3 |
| `T-D7` | 授权模型 | 外部来源一律凭**作用域授权令牌**（`coda_hrt_` 前缀）访问：限定工具子集、主机范围与本机工程目录；ACP 授权随会话自动签发、会话结束吊销、只在内存；对外 MCP 授权由主人在 Harness 里按客户端签发、可吊销，令牌只存摘要。全局 MCP 令牌仍看不到 `vps*` 工具 | §5 |
| `T-D8` | 外部来源的外传闸门 | Coda 看不到外部 Agent 读过本机什么，改用两条硬规则：本机路径（上传、附加文件、下载落点）限定在授权的工程目录内；发往远端的文字做密钥特征扫描，命中即弹外传卡，接管与「本会话都允许」都不豁免 | §7 |
| `T-D9` | ACP 注入 | `AcpHub` 在 `session/new` / `session/load` 的 `mcpServers` 里注入一条 stdio 条目（Coda 自身可执行文件的 `--coda-mcp-stdio` 桥），凭会话授权令牌连回本机 `/mcp`；`mcpServers` 是 ACP 公开协议字段，不触碰合规红线 `C-1`～`C-6`；修订 `A-D9` 为 `A-D11` | §6 |
| `T-D10` | 外部来源的污点 | 外部 Agent 的本机操作不归 Coda 审查：agy 会话读过远端内容后，其 `session/request_permission` 授权卡标出「本会话读过远端不可信内容」并去掉「总是允许」；对外 MCP 授权在签发页写明该剩余风险，由主人勾选确认后才能签发 | §7 |

### 1.3 对现行规则的修订（已随 T2–T4 落到对应文档）

- `AGENTS.md`「工具化与 MCP」：`harnessRemote` 不再是「不经对外 MCP 暴露」的例外，改为「只经作用域授权令牌对外暴露，全局 MCP 令牌不可见」（T3）。
- [`harnessRemoteDesign.md`](./harnessRemoteDesign.md) `H-D12` 与 §8.1、§9 第 5 项：「不进对外 `/mcp`」改为本文 `T-D7`；工具清单改指向本文 §2（T1 起）。
- [`harnessAcpDesign.md`](./harnessAcpDesign.md) `A-D1`「不接入对外 `/mcp`」保持（`agy` 本身仍不对外暴露）；`A-D9`「首期不桥接」由 `A-D11`（经本文 `T-D9` 注入远程工具包）取代（T2）。

---

## 2. 工具清单

### 2.1 原有 11 个（不改语义）

`vpsListSessions`、`vpsTerminalOpen`、`vpsTerminalTakeover`、`vpsTerminalSnapshot`、`vpsTerminalSend`、`vpsTerminalWait`、`vpsAgentTranscript`、`vpsExec`、`vpsSyncStatus`、`vpsSyncHandoff`、`vpsWorktreeOpen`（契约见 [`harnessRemoteDesign.md`](./harnessRemoteDesign.md) §8.2；`vpsSyncHandoff` 推回时把主人确认时的完整未截断待推回指纹清单带入同步屏障核对，预览为空时传空清单防对账后偷跑外传，不符返回 `SYNC_PENDING_CHANGED` 并最多重弹一次）。

### 2.2 新增 13 个

全部经 `RemoteHub` 现有方法实现（与侧边栏同一套路由逻辑），不新增远端行为。「污点源」指结果含远端可控文字，结果带 `untrusted: true`。

| 工具 | 对应侧边栏功能 | 入参要点 | 授权 |
| --- | --- | --- | --- |
| `vpsHostConnect` | 远程面板的连接 / 断开 | `hostId`、`action: "connect" \| "disconnect"` | 连接：自动放行，但只连已保存且指纹已信任的主机；遇首次指纹、指纹变更、密码或键盘交互提问返回 `NEEDS_OWNER`，由主人在侧边栏完成。断开：**每次弹卡**（普通终端会随之结束） |
| `vpsFilesList` | 远端文件栏列目录 | `hostId`、`path?`、`showHidden?` | 只读；污点源 |
| `vpsFileRead` | 文件预览 | `hostId`、`path` | 只读；文本按预览上限截断，图片按预览上限直接作为图像返回，其余只给类型与大小；污点源 |
| `vpsFilesTransfer` | 拖进上传 / 下载到本机 | `hostId`、`direction: "upload" \| "download"`；上传 `localPaths` + `remoteDir`，下载 `remotePaths` + `localDir`；`overwrite?` | **每次弹卡**（列出文件与落点）；本机路径须在调用方的本机范围内（§3.1）；上传过外传闸门 |
| `vpsFilesMkdir` | 新建文件夹 | `hostId`、`path` | 自动放行（只在远端新建目录） |
| `vpsFilesDelete` | 删除 | `hostId`、`paths` | **每次弹卡**；沿用侧边栏的根目录与家目录保护 |
| `vpsPortsList` | 端口转发弹层：发现监听端口 | `hostId` | 只读；返回远端监听端口与本机当前转发；进程名与目录为污点源 |
| `vpsPortForward` | 端口转发：开 / 关 | `hostId`、`action: "open" \| "close"`；开 `remotePort` + `remoteHost?` + `localPort?`，关 `forwardId` | **每次弹卡**；只做本机 `127.0.0.1` 正向转发，不替主人打开浏览器（`H-D17`） |
| `vpsGitReview` | 远端 Git 审阅视图 | `hostId`、`path`；带 `file` 时取该文件差异（`origPath?`、`staged?`、`untracked?`），否则取状态 | 只读；污点源 |
| `vpsSyncDetail` | 同步面板：冲突 / 待推回 / 回收目录 / 工作树列表 / 差异 | `bindingId` 或 `directory`；`view: "conflicts" \| "pending" \| "trash" \| "worktrees" \| "diff"`；`diff` 另带 `relPath` 与 `source: "review" \| "conflict" \| "push"` | 只读；污点源 |
| `vpsSyncControl` | 同步状态条：停止 / 恢复同步检测 / 拉取并跟上 / 推送提交历史 / 切换工作树 | `bindingId` 或 `directory`；`action: "pause" \| "resume" \| "historyPull" \| "historyPush" \| "switchWorktree"`；`switchWorktree` 带 `path` | 停止与恢复自动放行；其余**每次弹卡**（会改本机仓库、把本机提交发往远端或覆盖本机文件） |
| `vpsSyncResolve` | 冲突页、熔断页、回收目录恢复 | `bindingId` 或 `directory`；`action`：`keepLocal` / `takeRemote` / `resolved`（带 `relPath`）、`restoreTrash`（带 `batchId`）、`resolvePause`（带 `pauseAction`，`exclude` 时带 `rules`） | **每次弹卡**（卡片附差异摘要） |
| `vpsWorktreeArchive` | 工作树工程归档 | `bindingId` 或 `directory`；`scope: "local" \| "both"`；`stashRemote?` | **每次弹卡**；调用方所在的工程不能归档（`ARCHIVE_SELF`）；完成后广播 `sync.worktreeArchived`（`source: "tool"`），界面据此把工程移出左侧列表 |

合计 24 个工具，仍是一个折叠组 `"harnessRemote"`；对外按 §5.2 的子集授权。

### 2.3 只给真人的操作（`T-D6`）

| 操作 | 为什么不做成工具 |
| --- | --- |
| 新增 / 编辑主机、录入或导入凭据 | 凭据只经真人输入进钥匙串，明文永不经过模型 |
| 信任首次指纹、接受指纹变更 | 防中间人的唯一人工核对点 |
| 批准信任门待审（远端改动的可执行配置与 Agent 指令文件） | 待审本身就是防模型被远端诱导执行；让模型批准等于自己批准自己 |
| 同意 tmux 持久化配置、远端助手安装 | `H-D4`、`H-D16` 要求真人确认参数与上传 |
| kill 远端会话 | `H-D18`：Harness 不能结束远端会话 |
| 删除同步绑定 | 会丢弃同步基准与待推回状态 |
| OSC 52、清理远端痕迹 | 剪贴板边界与远端清理由主人决定 |

---

## 3. 调用方抽象 `RemoteCaller`（`T-D2`）

### 3.1 字段

执行器不再直接读 `BuiltinCallContext` 的 `runId`、`runEnd`、`pages`、`turnGuard`，改为先构造 `RemoteCaller`：

| 字段 | Coda 回合（内嵌 codacli） | ACP 会话 | 对外 MCP 授权 |
| --- | --- | --- | --- |
| `kind` / 来源标签 | `turn` | `acp`：「Antigravity 会话 · <标题或目录名>」 | `client`：「外部 Agent · <授权名称>」 |
| `leaseKey`（控制权与借用许可的归属，原 `runId`） | `runId` | `acp:<grantId>` | `mcp:<grantId>:<MCP 会话 ID>` |
| `ended`（结束令牌，原 `runEnd`） | 回合结束 | ACP 会话关闭或授权吊销 | MCP 会话关闭或授权吊销 |
| 授权通道 | 本回合页面提问通道 | 外部授权收件箱（§4） | 外部授权收件箱（§4） |
| 「本轮都允许」 | 本回合 | 改称「本会话都允许」，随 `leaseKey` | 同左 |
| 外传闸门 | 回合读取账本（`turnGuard.localContentHits`） | 密钥特征扫描（§7） | 密钥特征扫描（§7） |
| 本机路径范围 | 本回合工作区 | 会话 `cwd` | 授权签发时选的工程目录 |
| 主机与工具范围 | 全部 | 授权子集（默认全部） | 授权子集与主机范围 |

`RemoteHub` 的控制权模型本来就以不透明字符串标识持有方（`takeover(terminalId, runId, goal)`、`releaseRun(runId)`），外部来源只换一种键，不改中枢。

### 3.2 生命周期（`T-D4`）

- 首次需要接管或借用许可时，为 `leaseKey` 挂一个观察者：`ended` 取消时 `releaseRun(leaseKey)`，交还全部接管与「本会话都允许」。
- `agy` 进程意外退出与主动断开同样吊销该连接下各会话注入的授权（取消在途调用、撤卡、交还接管）；只在关闭的仍是当前连接时吊销，改设置重启后旧连接迟到的关闭不误伤新会话。
- 真人按键收回（`CONTROL_RECLAIMED`）规则不变：外部来源同样不能自行恢复接管。
- 吊销授权会取消该授权下全部在途调用（沿用 MCP `Access` 的凭据代次取消机制）。

---

## 4. 外部授权收件箱（`T-D3`）

- **后端**：登记表 `ToolkitApprovals` 在 `crates/codaHarness/src/remote/toolkit.rs`（随 `RemoteHub`，与事件流同处）；外部来源的卡片由 `RemoteCaller::askOwner` 直接送进登记表，调用取消即撤卡，登记表的拒绝（`OWNER_UNAVAILABLE`、`TOO_MANY_APPROVALS`）原样带回错误码。外部来源需要主人授权时登记一条待批（来源标签、标题、问题、选项、`toolArgs`，超过 16 KiB 时只给截断文字），经 Harness 远程事件流（`GET /api/harness/remote/events`）推送 `toolkit.approval`；作答、调用方超时或取消、会话结束与授权吊销时推送 `toolkit.approvalResolved`。新开的事件流在 `hello` 后补发当前全部待批。同时待批超过 20 张时直接拒绝（`TOO_MANY_APPROVALS`），避免外部来源刷卡。
- **路由**：`GET /api/harness/remote/toolkit/approvals`、`POST /api/harness/remote/toolkit/approvals/:approvalId`（`{ choice }`），挂在 `/api/harness/remote` 下，沿用严格本机守卫。
- **前端**：Harness 页面右下角卡片栈（`packages/harness/src/remote/toolkit/approvalStack.vue`），按到达顺序显示，最多同时展开 3 张；卡片栈挂到 `body`，Harness 页面退到后台时，只要页面仍挂载（事件流仍在、后端照常交卡），卡片照样显示在窗口右下角；agy 在线且开启注入、或已有对外授权时页面常驻远程事件流；卡片写明来源（「Antigravity 会话」「外部 Agent · <名称>」）、执行域（远端主机）、问题原文与选项（允许 / 本会话都允许 / 拒绝，删除与外传类只有允许 / 拒绝）。
- **没有页面时**：登记时没有任何打开中的 Harness 事件流，直接返回 `OWNER_UNAVAILABLE`（「请在 Coda 打开 Harness 后重试」），不挂起等待；页面打开后待批随调用自身的超时与取消结束。
- **不接受外部确认**：外部来源的工具调用不读取、也不转发 MCP elicitation；ACP 客户端的自动批准设置对这些卡片无效。

---

## 5. 授权令牌与对外 MCP（`T-D7`）

### 5.1 令牌与存储

- 令牌 `coda_hrt_<32 字节随机，base64url>`，只在签发时出现一次（ACP 授权直接经子进程环境变量交给 `agy` 拉起的 stdio 桥，不展示）。
- 对外 MCP 授权存 `<data>/harness/toolkitGrants.json`（临时文件 + 改名原子写；unix `0600`，Windows 为只允许当前用户与 SYSTEM 的受保护 DACL，不继承安装目录的 `Users` 读取权限），上限 32 条：`grantId`、名称、子集、主机范围、工程目录、创建时间、最近使用时间、令牌 SHA-256 摘要；**不存令牌明文**。ACP 授权只在内存。
- 吊销即删除记录并取消该授权的在途调用与 MCP 会话。

### 5.2 工具子集

| 子集 | 工具 |
| --- | --- |
| 始终包含 | `vpsListSessions`（按主机范围过滤） |
| `terminal` | `vpsHostConnect`、`vpsTerminalOpen`、`vpsTerminalTakeover`、`vpsTerminalSnapshot`、`vpsTerminalSend`、`vpsTerminalWait`、`vpsAgentTranscript`、`vpsExec` |
| `files` | `vpsFilesList`、`vpsFileRead`、`vpsFilesTransfer`、`vpsFilesMkdir`、`vpsFilesDelete` |
| `ports` | `vpsPortsList`、`vpsPortForward` |
| `git` | `vpsGitReview` |
| `sync` | `vpsSyncStatus`、`vpsSyncDetail`、`vpsSyncHandoff`、`vpsSyncControl`、`vpsSyncResolve`、`vpsWorktreeOpen`、`vpsWorktreeArchive` |

主机范围限定时，带 `hostId` 的调用与绑定所在主机都要在范围内；`vpsListSessions` 只列范围内的主机、终端与绑定。

### 5.3 接入 `/mcp`

- 沿用现有 `/mcp`（网关公开入口与独立监听）与 `--coda-mcp-stdio` 桥，不新增协议入口。网关端口每次启动都会变，所以工具包在端口确定时写 `<data>/harness/toolkitRuntime.json`（权限同 `toolkitGrants.json`，只含进程号与当前 `/mcp` 地址、**不含令牌**，停服时删除）；对外接入片段用 `--coda-mcp-stdio --runtime <该文件> --token-env CODA_HARNESS_REMOTE_TOKEN`，桥从文件取地址、从环境变量取令牌，Coda 重启后无需改配置。ACP 注入直接用 `--url` 形式（会话内端口不变）。
- `mcpServer::access` 另认授权令牌：**不依赖全局 MCP 开关**（Harness 模块启用即可），仍要求 `Host` 为回环；`/mcp` 已在 `relayLocalOnly` 与 `pairedLocalOnly` 中，接力与配对设备不可达。
- MCP 会话与建立它的凭据身份绑定（全局令牌 / 某个授权），之后每个请求必须是同一身份，不能混用升级。
- 授权会话的 `tools/list` 只列子集内的 `vps*` 工具，`initialize` 的 `instructions` 给工具包说明（即插件提示词）；全局令牌会话的列举不变（不含 `vps*`）。
- 对外 MCP 授权的签发入口在远程面板「⋯」菜单 →「外部 Agent 授权」：填名称、选子集与主机范围、工程目录（默认当前工程），勾选剩余风险说明后签发；签发后一次性展示令牌与可复制的接入片段（codacli 终端形态、Claude Code、Codex 与通用 stdio JSON）。Claude Code 片段在可执行文件是盘符或 UNC 路径时按 PowerShell 规则转义（提示「在 PowerShell 中执行」），其他平台按 POSIX shell；codacli 终端形态的 `.mcp.json` / `.coda/mcp.json` 同样以顶层 `mcpServers` 读取 `command`、`args`、`env`，与「通用 stdio」片段一致。

---

## 6. ACP 注入（`T-D9`）

- `AcpHub` 新增注入接口（由 `crates/codaRuntime` 提供实现，`coda-harness` 不反向依赖 `coda-runtime`）：建会话或载入会话前取一条 MCP 服务器条目，会话关闭或 `agy` 断开/重启时通知吊销；**同一 `agy` 进程内已经创建或载入过的同目录会话直接复用内存态与既有注入，不再重复发带新令牌的 `session/load`**（避免 `agy` 按新 `env` 哈希追加第二份 `coda-remote_*` 并保留已吊销旧服务）。
- 条目：`{ "name": "coda-remote", "command": "<Coda 可执行文件>", "args": ["--coda-mcp-stdio", "--url", "http://127.0.0.1:<网关端口>/mcp", "--token-env", "CODA_HARNESS_REMOTE_TOKEN"], "env": [{ "name": "CODA_HARNESS_REMOTE_TOKEN", "value": "<会话令牌>" }] }`。
- **工具 Schema 体积控制**：`agy` 对注入的 Eager MCP 工具 Schema 总量有约 ~45 KiB 的预算上限，超限时按单工具体积从大到小静默裁剪（且不进 Lazy 列表）；24 个 `vps*` 工具的描述与参数说明已保持紧凑，共性规则统一放进 MCP `instructions`，为跨重启重载或后续同注其他工具包留出充足余量。
- 只在 Harness 模块启用且 ACP 设置 `remoteToolkit` 未关闭（默认开启）时注入；本机路径范围为会话 `cwd`。改这个开关不重启 `agy`、不断开已打开的会话：各会话的已载入标记清零，下次切回时按新开关重新 `session/load` 并吊销旧授权；正在运行的回合到下次打开才换注入。
- 同一会话可另注入协作空间（`coda-workspace`）与受控浏览器（`coda-browser`）工具包；`agy` 支持 `--process-per-session` 时每条会话各持一份 stdio 桥实例，见 [`harnessAcpDesign.md`](./harnessAcpDesign.md)。
- **合规**：`mcpServers` 是 ACP v1 公开字段，所有 ACP Agent 都须支持 stdio MCP；不改 `agy` 启动参数、不读其凭据、不把 `agy` 暴露给别处，`C-1`～`C-6` 不受影响。实机已确认 `agy 1.5.0` 加载注入的服务器，会话里能列出并调用全部 24 个 `vps*`（§11 第 1 项）。
- **污点联动**（`T-D10`）：ACP 会话的授权在调用污点源工具后置位 `tainted`；之后该会话的 `session/request_permission` 授权卡标出提示，并隐藏 `allow_always` 类选项。

---

## 7. 安全对照

| 机制 | Coda 回合 | ACP 会话 | 对外 MCP 授权 |
| --- | --- | --- | --- |
| 非本机来源 | 回合来源判定 | `/mcp` 在 `relayLocalOnly` / `pairedLocalOnly`，令牌只在本机进程树 | 同左；`Host` 须为回环 |
| 主人授权卡 | 页面提问通道 | 外部授权收件箱 | 外部授权收件箱 |
| 远端对话框代批（`trust` / `signIn` / `permission`） | 一律主人卡 | 一律主人卡 | 一律主人卡 |
| 接管与借用 | 随回合 | 随 ACP 会话 | 随 MCP 会话 |
| 开新终端、申请接管、远端命令（`vpsExec`） | `reviewToolCall` 审查：开新终端与申请接管每次弹卡，远端命令按权限模式 | 不经 `reviewToolCall`，执行器（`harnessRemoteTerminal.rs`，`RemoteCaller::isExternal`）补弹：开新终端与申请接管每次弹卡（只有允许 / 拒绝）；远端命令每次弹卡，可选「本会话都允许」（按主机记在 `RemoteHub`，随会话交还）；命中密钥特征时只弹不可豁免的外传卡 | 同左 |
| 外传闸门 | 回合读取账本 | 本机路径限 `cwd` + 密钥特征扫描 | 本机路径限工程目录 + 密钥特征扫描 |
| 推回、上传、删除、归档、冲突处理 | 每次主人卡 | 每次主人卡 | 每次主人卡 |
| 回合污点护栏（读远端后本机高危操作） | Coda 审查 | `agy` 授权卡标注并去掉「总是允许」 | **剩余风险**：外部 Agent 自己的本机工具不归 Coda 管，签发时告知并须主人确认 |
| 信任门（同步来的可执行配置与指令文件） | Coda 审查拦截 | 横幅提醒（`A-D9` 原有） | 不覆盖：外部 Agent 自行读写本机文件；签发说明里写明 |
| 凭据 | 不出 Rust | 同左 | 同左 |

**密钥特征扫描**（`crates/codaRuntime/src/harnessAccess/secrets.rs`）：私钥块、AWS / GitHub / GitLab / Slack / Google / Stripe / Hugging Face / npm 令牌、模型服务 API 密钥、JWT、`coda_hrt_` 令牌、带凭据的连接串与「password / secret / token = …」赋值；命中即弹外传卡并只标出命中的特征类别（不回显原文），接管与「本会话都允许」不豁免。

---

## 8. 路由、契约与登记清单

| 位置 | 改动 | 阶段 |
| --- | --- | --- |
| `crates/codaRuntime/src/builtinTools/harnessRemote.rs`（拆出子模块） | 插件外壳；`harnessRemoteCaller.rs`（`RemoteCaller`）、`harnessRemoteTerminal.rs`、`harnessRemoteFiles.rs`、`harnessRemoteSync.rs`；外部来源构造入口 | T1 / T2 |
| `crates/codaRuntime/src/builtinTools/harnessRemoteCards.rs` | 卡片经 `RemoteCaller` 的授权通道；「本会话都允许」文案 | T1 / T2 |
| `crates/codaRuntime/src/tools.rs`（`harnessRemote` 可见性） | 不变：Coda 回合规则照旧；外部来源不经此处 | — |
| `packages/bot/src/index.ts` | `vpsTools`、`builtinToolPlugins.harnessRemote`、`reviewVpsTool`、`taintSafeVpsTools`、`autoTools`、进度文案 | T1 |
| `apps/desktop/web/src/components/bot/botToolLabels.ts` | 13 个新工具的 `[动词, 宾语]` | T1 |
| `crates/codaRuntime/src/approval/guard.rs` | 只读新工具登记为污点源，传输、同步控制与处理登记为条件污点源 | T1 |
| `crates/codaRuntime/src/plugins/installer.rs`、`src/tools/entries.rs` | 新工具名进保留名单（插件与 MCP 来源不得占用）与团队成员排除名单 | T1 |
| `crates/codaHarness/src/remote/{api,hubSync}.rs`、`sync/worktreeProject.rs` | `sync.worktreeArchived` 事件，归档注明来源 | T1 |
| `crates/codaRuntime/src/harnessAccess/` | 授权登记、令牌校验与密钥特征扫描，供工具包、联调和原生调用共同使用 |
| `crates/codaRuntime/src/harnessToolkit/` | `Toolkit`（`GrantAuthority`、`McpInjector` 实现）、授权会话专用 `ToolkitMcpSource`、运行信息文件（外部来源的卡片经 `RemoteCaller::askOwner` 直达收件箱） | T2 / T3 |
| `crates/codaRuntime/src/mcpServer/{access,http,handler,session,source,stdio}.rs` | 授权令牌鉴权（`authorizeMcp`）、会话身份绑定与吊销即关会话、`CallContext.ended`、来源自带 `instructions`；stdio 桥 `--runtime` 可配 `--token-env` | T2 |
| `crates/codaRuntime/src/registry/discovery.rs`、`desktop/mcpSource/workspace.rs`、`mcpServer/source.rs` | 全局令牌会话的列举和执行都拒绝 `harnessRemote`，`toMcpCallToolResult` 供授权会话复用 | T2 |
| `crates/codaRuntime/src/routes/connection/runtime.rs`、[routes/toolkits.rs](../crates/codaRuntime/src/routes/toolkits.rs) | 网关端口确定后通知工具包写入运行信息，停服时先解除端口监听，再关闭已启动的内核和工具包 | T2 |
| `crates/codaHarness/src/acp/hub.rs` | `mcpServers` 注入接口、会话关闭回调、`tainted` 标注授权卡 | T2 |
| `crates/codaHarness/src/remote/api.rs`（`Event`） | `toolkit.approval`、`toolkit.approvalResolved` | T2 |
| `crates/codaRuntime/src/routes/harnessRemote/` 与 `packages/contracts/frontendApi.json` | 收件箱 2 条路由（T2）；授权管理 `GET/POST /toolkit/grants`、`DELETE /toolkit/grants/:grantId`（T3） | T2 / T3 |
| `packages/contracts/src/harnessRemote.ts`、`packages/harness/src/remote/` | 事件与类型；收件箱卡片栈（T2）；「外部 Agent 授权」弹窗（T3） | T2 / T3 |
| `apps/desktop/shell/src/native.rs` | 不改：网关端口经 `RemoteClient` 回调取得，stdio 入口取当前可执行文件 | — |

不新增测试文件。

---

## 9. 分期（T0–T4 均已完成）

| 阶段 | 交付 |
| --- | --- |
| **T0** | 本文与文档索引 |
| **T1** | `RemoteCaller` 重构 + 13 个新工具，只对 Coda 回合开放（安全边界不变） |
| **T2** | 外部授权收件箱、授权令牌鉴权（ACP 会话授权）、`/mcp` 授权会话、ACP 注入与污点标注 |
| **T3** | 对外 MCP 授权的签发、存储、吊销与界面，接入片段 |
| **T4** | 文档定稿与实机验收清单（§11） |

---

## 10. 待实机复验

首轮验收的 7 个缺陷均已修复，修复只经 Linux 编译与静态检查（缺陷 #5 的 Windows 代码另做了 `x86_64-pc-windows-msvc` 交叉 `cargo check` / `clippy`），复验通过后把 §11 对应项改为复验结论：

- **#4（高危，项 3）**：外部来源调用 `vpsTerminalOpen`、`vpsTerminalTakeover`、`vpsExec` 曾绕过主人卡；现由执行器补弹（§7）。
- **#5（中高，项 12）**：Windows 非用户目录安装下授权文件与运行信息文件曾被其他本机用户可读；现由 [私有文件写入模块](../crates/codaRuntime/src/privateFile.rs) 的 `writeAtomicFile` 设受保护 DACL（§5.1，卷不支持 ACL 时照常写入）。
- **#1（中，项 1）**：关闭 `remoteToolkit` 曾断开已打开的 `agy` 会话；现只在 `agyPath` / `sandbox` / `fullAccess` 变化时重启进程（§6）。
- **#2（中，项 2）**：`agy` 意外退出曾不吊销授权、不交还接管（§3.2）。
- **#3（低中，项 3）**：待批超过 20 张时错误码曾丢失；现由 `RemoteCaller::askOwner` 直达收件箱，`TOO_MANY_APPROVALS`（429）与 `OWNER_UNAVAILABLE`（503）原样返回（§4）。
- **#7（低，项 12）**：Windows 路径含单引号时 Claude Code 片段曾在 PowerShell 报错（§5.3）。
- **#6（项 4）**：已不适用，Work 内嵌 Harness 覆盖层已移除。

---

## 11. 实机验收清单（T4）

2026-12-07 首轮在 macOS arm64（隔离桌面实例、测试 `sshd`、真实 `agy 1.5.0`、Claude Code、Codex）与 Windows x64 上逐项实测：

| # | 场景 | 预期 | 首轮结论 |
| --- | --- | --- | --- |
| 1 | `agy` 会话（`remoteToolkit` 开） | 加载注入的 `coda-remote`，能列出并调用 `vps*`；关掉开关后新建或载入的会话不再注入，已打开的会话不断开、进行中的回合不中断，重新打开时按新开关重新载入并吊销旧授权 | 缺陷 #1，已修复待复验 |
| 2 | 会话结束 | `session/close`、重新载入、断开 `agy`、`agy` 意外退出与退出 Coda 后，旧令牌的 `/mcp` 会话立即关闭并返回 401，接管与借用交还给真人 | 缺陷 #2，已修复待复验 |
| 3 | 外部授权收件箱 | 需授权的调用在 Harness 页面右下角弹卡并标明来源；拒绝返回 `OWNER_DENIED`；「本会话都允许」只对该外部会话生效；没有 Harness 页面返回 `OWNER_UNAVAILABLE`；超过 20 张返回 `TOO_MANY_APPROVALS`；调用方取消后撤卡；开新终端、申请接管与 `vpsExec` 都弹卡 | 缺陷 #3、#4，已修复待复验 |
| 4 | Work 覆盖层 | — | 已不适用（覆盖层已移除） |
| 5 | 污点联动 | `agy` 调用污点源后，权限卡出现「读过远端内容」提示且没有「总是允许」 | 通过 |
| 6 | 签发对外授权 | 令牌只显示一次；Claude Code 与 Codex 片段原样粘贴即可连上；重启 Coda 后 stdio 片段无需修改，HTTP 片段需更新端口 | 通过（Windows 引号边界见 #7） |
| 7 | 吊销 | 在途调用中止、MCP 会话关闭、令牌返回 401；对外授权跨重启保留，ACP 授权重启后失效 | 通过 |
| 8 | 作用域 | `tools/list` 只含所选子集与 `vpsListSessions`；范围外主机、终端、绑定与工程目录外路径被拒 | 通过 |
| 9 | 密钥特征扫描 | 含私钥块或云凭据的文字弹不可豁免的外传卡，只写命中类别 | 通过 |
| 10 | 全局令牌 | 全局令牌会话看不到也调不了 `vps*`；授权令牌与全局令牌不能混用同一 MCP 会话 | 通过 |
| 11 | 来源限制 | 非回环 `Host`、跨源 `Origin`、接力与配对设备访问不到授权会话 | 通过（局域网配对实连未测，已核对路由清单） |
| 12 | Windows | stdio 桥读运行信息文件、`claude mcp add` 片段在 PowerShell 可执行；授权与运行信息文件只有当前用户可读 | 缺陷 #5、#7，已修复待复验 |
| 13 | T1 工具 | 文件、端口、Git 审阅、同步控制与冲突处理、工作树归档按预期工作，需主人卡的操作都弹卡 | 通过 |
