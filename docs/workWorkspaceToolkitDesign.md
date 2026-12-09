# Coda for Work 协作空间工具包设计（WT0–WT4）

> 状态（2026-12-09）：**WT1–WT4 已合入 `dev` 并完成本机静态验证（§9），§11 实机验收待做**。本文是「把 Coda for Work 协作空间（Workspace）的全部协作能力做成原生 Rust 工具包，并开放给内嵌 codacli、外部 ACP 内核与对外 MCP」的唯一权威文档；协作空间本身的产品、数据模型与部署边界仍以 [`workWorkspaceDesign.md`](./workWorkspaceDesign.md) 为准，接入操作以 [`workspaceMcpGuide.md`](./workspaceMcpGuide.md) 为准，开放架构对齐 [`harnessRemoteToolkitDesign.md`](./harnessRemoteToolkitDesign.md)（`T-D2`～`T-D10`），本文只写工具包本身与对上述文档的修订。

## 1. 目标与已定决策

### 1.1 目标

- **补齐**：`crates/codaRuntime/src/routes/workspaceCollab/` 的 53 条业务路由（Work 界面 `packages/workbench/src/collab/` 能做的事）逐条归入「对应工具」或「只给真人」，不留未归类路由；工具从 12 个补齐到 35 个，覆盖空间概览与分区、在线文档全生命周期（列表 / 读 / 建 / CAS 保存 / 删除 / 软锁 / 历史版本 / 覆盖恢复 / 核验 / 公开分享）、FTS5 检索、运维知识库检索 / 待审提案 / 提交提案、TODO、调研全流程（列表 / 详情 / 9 种字段类型的建改与发布参数 / 去 IP 样本 / 有效性 / 统计 / CSV 导入与去标识导出）、附件读写与离线只读缓存，并保留本机主人的 CF 预检 / 部署与页面跳转。
- **开放**：同一份执行器（`crates/codaWork/src/tools.rs::executeWorkspaceTool`）经三个出口服务不同的 Agent：
  1. **内嵌 codacli**：Coda Bot、Work 浮窗 Agent 与 Harness 回合（折叠组 `workspace`）。
  2. **外部 ACP 内核**：agy 等 ACP 会话按需注入（`mcpServers`），随会话签发与吊销。
  3. **对外 MCP**：本机 `/mcp`（作用域授权令牌 `coda_wst_` 与 `--coda-mcp-stdio` 桥）；自建 Worker 远端 `/mcp`（Agent Token `coda_ws_agent_`）对齐同名同参的子集。
- **不降安全**：公网暴露、破坏性操作与本机文件上传一律由执行器强制弹主人授权卡；外部来源的授权卡只在 Coda 桌面弹出；安全闸本身（审稿发布、成员 / 邀请码 / Agent Token、原始 IP、CF 凭据、整空间增删）物理上不做成工具。

### 1.2 已定决策（WT0，2026-12-07）

| 编号 | 议题 | 决定 | 落实章节 |
| --- | --- | --- | --- |
| `WT-D1` | 实现语言与位置 | 100% 原生 Rust：唯一工具目录 `crates/codaWork/src/toolCatalog.rs`，唯一执行器 `crates/codaWork/src/tools.rs`，宿主接线 `crates/codaRuntime/src/builtinTools/workspace.rs` 与 `crates/codaRuntime/src/workspaceToolkit/`；**严禁**在 `packages/tools/*` 新建 TS 工具包，**严禁**在客户端代码或构建脚本新增 Bun 调用 | §2、§8 |
| `WT-D2` | 一份实现 | 执行器只认调用方抽象 `WorkspaceCallerBridge`（宿主实现 `WorkspaceCaller`，§3）；三个出口共用同一执行器与同一份 JSON Schema 校验，不另写 MCP / ACP 专用实现；远端 Worker 因运行在用户 Cloudflare 账号上，按同名同参对齐出口为 `Everywhere` 的子集 | §3、§5.3 |
| `WT-D3` | 风险分级 | 每个工具在目录里声明风险：`read`（只读）、`write`（团队内可回滚写入：CAS / 待审提案 / 软锁）、`guarded`（触及公网暴露时执行器强制弹卡）、`ownerCard`（每次强制弹卡）、`localOwner`（仅本机主人对话） | §2.1 |
| `WT-D4` | 强制主人授权卡 | 删除文档 / TODO、历史版本覆盖恢复、开启公开分享、开启调研收集或修改已开放的调研、CSV 导入、本机文件上传：**执行器**弹卡，不依赖 `reviewToolCall()` 的模式；没有主人授权通道的调用方（团队成员、后台例程、无收件箱订阅）一律拒绝（fail closed） | §2.2、§3 |
| `WT-D5` | 外部来源的授权卡 | 同 `T-D3`：外部来源（本机 MCP、`coda_wst_` 授权、ACP 注入）的授权卡进入 Coda 桌面的**协作空间外部授权收件箱**，只在桌面弹出、只由主人作答；外部客户端自己的确认（MCP elicitation、ACP 自动批准）一律不算；桌面未订阅时直接 `OWNER_UNAVAILABLE` | §4 |
| `WT-D6` | 只给真人的操作 | 运维知识库审稿发布与驳回（严守 `W-D5`）、成员角色升降与停用、邀请码签发 / 查看 / 吊销、Agent Token 签发 / 查看 / 吊销、调研原始 IP（`submitterIp`）读取与导出、删除调研（连同回复样本与附件永久删除）、CF 凭据明文入模、新建 / 打开 / 连接 / 切换地址 / 移除整个协作空间、整空间归档导入导出，以及工具包自身的收件箱与授权管理：**不做成工具**，在 `Op::binding()` 里登记为 `HumanOnly` 并写明理由 | §2.3 |
| `WT-D7` | 调研默认草稿 | 工具新建调研**默认不开放收集**（`isOpen: false`），人机校验站点密钥不经工具设置；开放收集或修改已开放调研时弹卡，纯关闭不弹卡 | §2.2 |
| `WT-D8` | 授权模型 | 同 `T-D7`：外部来源凭作用域令牌 `coda_wst_`（子集、空间范围、本机目录）；ACP 授权随会话签发、只在内存、会话结束吊销；对外授权由主人在 Work 设置签发、可吊销，只存 SHA-256 摘要；全局 MCP 令牌可见本机出口的工具但没有本机目录 | §5 |
| `WT-D9` | 不可信内容与污点 | 调研样本 / 统计 / CSV（公网受访者输入）、附件内容、待审提案（他人提交）标为不可信来源：Coda 回合记入污点，`coda_wst_` / ACP 授权会话读过后标记污点，agy 的权限卡据此去掉「总是允许」 | §7 |
| `WT-D10` | 防漂移 | 路由→工具归类在 Rust 里穷举（无通配分支，新增路由不归类即编译失败）；`packages/contracts` 的 `validate:inventory` 逐行交叉核对路由、工具目录、`frontendApi.json`、`packages/bot`、标签、保留名单、污点、团队排除、远端 Worker、Agent scope 与本文 | §8 |

### 1.3 对现行规则的修订（已随本次落到对应文档）

- [`workWorkspaceDesign.md`](./workWorkspaceDesign.md) §7.2 原「12 个工具」与「任意永久删除禁止经 MCP 暴露」修订为：35 个工具以本文 §2 为准；删除 / 恢复 / 公开分享等改为「本机出口可调用、执行器每次强制主人授权卡、远端 Worker 不提供」。
- [`harnessAcpDesign.md`](./harnessAcpDesign.md) 的 `mcpServers` 注入由「远程 VPS 工具包」扩展为按设置组合注入（`remoteToolkit` / `workspaceToolkit` 两个开关，§6）。
- 本机 MCP 授权令牌从单前缀改为按前缀分派（`coda_hrt_` → Harness 远程工具包，`coda_wst_` → 协作空间工具包），见 `crates/codaRuntime/src/mcpServer/access.rs::addGrantAuthority`。

## 2. 工具清单与路由映射

### 2.1 风险、子集与出口

| 维度 | 取值 | 含义 |
| --- | --- | --- |
| 风险 | `read` | 只读；Coda 回合自动放行 |
| | `write` | 团队内可回滚写入（CAS 乐观锁 / 待审提案 / 软锁 / 核验 / 分区 / 有效性 / 离线缓存）；严格模式询问、自动模式放行 |
| | `guarded` | 条件授权卡：触及公网暴露时执行器弹卡，其余按 `write` |
| | `ownerCard` | 每次执行器弹主人授权卡 |
| | `localOwner` | 只在本机主人的 Coda 对话里可用，任何 MCP 出口都看不到 |
| 子集（授权勾选） | `read` / `docs` / `kb` / `todo` / `survey` / `files` | 对外授权按子集勾选；`localOwner` 不可授权 |
| 出口 | `everywhere` | Coda 回合 + 本机 `/mcp` + 远端 Worker `/mcp` |
| | `local` | Coda 回合 + 本机 `/mcp`（含 ACP 注入） |
| | `botOnly` | 只在 Coda 对话 |

### 2.2 35 个工具

| 工具 | 职责 | 风险 | 子集 | 出口 | 不可信 | 对应路由 |
| --- | --- | --- | --- | --- | :---: | --- |
| `workspaceList` | 本机已登记的协作空间摘要（不含凭据） | read | read | local | | `GET` `/api/workspace/list` |
| `workspaceOverview` | 单个空间概览（模式、角色、待审数、缓存状态）与分区 | read | read | everywhere | | `/api/workspace/overview`、`/api/workspace/spaces/list` |
| `workspaceSearch` | FTS5 全文检索文档、运维词条与报告 | read | read | everywhere | | `/api/workspace/search` |
| `workspaceDocList` | 文档摘要列表（不含正文） | read | read | everywhere | | `/api/workspace/docs/list` |
| `workspaceDocRead` | 读取文档完整 Markdown、版本与元数据 | read | read | everywhere | | `/api/workspace/docs/get` |
| `workspaceDocRevisions` | 历史版本列表（可选附正文） | read | read | everywhere | | `/api/workspace/docs/revisions` |
| `workspaceKbSearch` | 检索已发布运维知识库 | read | read | everywhere | | `/api/workspace/kb/search` |
| `workspaceKbProposals` | 查看审稿箱提案与密钥扫描标记（默认 pending） | read | read | everywhere | ✓ | `/api/workspace/kb/proposals` |
| `workspaceTodoList` | 查询 TODO 便签 | read | read | everywhere | | `/api/workspace/todos/list` |
| `workspaceSurveyList` | 调研列表 | read | read | everywhere | | `/api/workspace/surveys/list` |
| `workspaceSurveyRead` | 调研完整表单配置（9 种字段类型、时间窗、每 IP 限额、隐私说明、附件策略） | read | read | everywhere | | `/api/workspace/surveys/get` |
| `workspaceSurveySummary` | 字段统计与去 IP 样本摘要 | read | read | everywhere | ✓ | `/api/workspace/surveys/summary` |
| `workspaceSurveyResponses` | 分页单条样本，物理剥离 `submitterIp` / `submitterIpHash` / `userAgent` | read | read | everywhere | ✓ | `/api/workspace/surveys/responses` |
| `workspaceSurveyExportCsv` | 去标识 CSV（`ipMode` 仅 `hash` / `none`，上限 1,000,000 字符） | read | read | local | ✓ | `/api/workspace/surveys/exportCsv` |
| `workspaceAttachmentRead` | 读附件：图片（≤4 MiB）回图、文本（≤512 KiB）回文字，其余回元数据 | read | read | local | ✓ | `GET` `/api/workspace/attachments/read` |
| `workspaceMemberList` | 成员列表（只读，供指派负责人） | read | read | local | | `/api/workspace/members/list` |
| `workspaceCacheSync` | 刷新在线空间的本机离线只读缓存 | write | read | local | | `/api/workspace/cache/sync` |
| `workspaceDocDraft` | 新建文档 / 报告草稿（不可建 runbook） | write | docs | everywhere | | `/api/workspace/docs/create` |
| `workspaceDocSave` | 按 `expectedRevision` CAS 保存；拒绝写 runbook（`W-D5`），变更说明带来源标签 | write | docs | local | | `/api/workspace/docs/save` |
| `workspaceDocLock` | 获取 / 释放编辑软锁（30–600 秒），持有人为调用方 | write | docs | local | | `/api/workspace/docs/lock`、`/api/workspace/docs/unlock` |
| `workspaceDocVerify` | 标记文档已核验 | write | docs | local | | `/api/workspace/docs/verify` |
| `workspaceSpaceUpsert` | 新建或修改分区 | write | docs | local | | `/api/workspace/spaces/upsert` |
| `workspaceKbPropose` | 提交运维提案（强制 pending + 密钥扫描；外部来源强制 `localMcp` 来源标注） | write | kb | everywhere | | `/api/workspace/kb/propose` |
| `workspaceTodoUpsert` | 新建或 CAS 更新 TODO | write | todo | everywhere | | `/api/workspace/todos/upsert` |
| `workspaceSurveyUpsert` | 建改调研（字段校验、编辑须 `expectedRevision`；新建默认不开放；开放或改已开放调研弹卡） | guarded | survey | local | | `/api/workspace/surveys/upsert` |
| `workspaceSurveyValidity` | 标记样本有效 / 无效 | write | survey | local | | `/api/workspace/surveys/validity` |
| `workspaceDocDelete` | 删除文档（卡片写明空间、标题、版本） | ownerCard | docs | local | | `/api/workspace/docs/delete` |
| `workspaceDocRestore` | 用历史版本覆盖当前版本 | ownerCard | docs | local | | `/api/workspace/docs/restore` |
| `workspaceDocShare` | 开启公开分享弹卡（slug `^[A-Za-z0-9_-]{3,64}$`、过期时间、noindex）；关闭不弹卡；本地空间不支持 | guarded | docs | local | | `/api/workspace/docs/share` |
| `workspaceTodoDelete` | 删除 TODO | ownerCard | todo | local | | `/api/workspace/todos/delete` |
| `workspaceSurveyImportCsv` | 导入 CSV 样本（文本或授权目录内本机文件） | ownerCard | survey | local | | `/api/workspace/surveys/importCsv` |
| `workspaceAttachmentUpload` | 上传授权目录内本机文件为附件 | ownerCard | files | local | | `/api/workspace/attachments/upload` |
| `workspaceCfPreflight` | 唤起 CF 安全预检卡（凭据直交 Rust 内存） | localOwner | — | botOnly | | `/api/workspace/cf/preflight` |
| `workspaceCfDeploy` | 主人确认后部署 Worker | localOwner | — | botOnly | | `/api/workspace/cf/deploy` |
| `openInWorkspace` | 跳转到 `/workspace/:id`（纯界面，无 HTTP 路由） | localOwner | — | botOnly | | — |

除标注 `GET` 外均为 `POST`。远端 Worker `/mcp` 提供上表出口为 `everywhere` 的 15 个工具（§5.3）。

### 2.3 只给真人的操作（`WT-D6`）

| 路由 / 能力 | 理由（与 `Op::binding()` 一致） |
| --- | --- |
| `/api/workspace/createLocal` | 新建本地空间会在本机目录落盘并登记，属于空间增删管理 |
| `/api/workspace/openLocal` | 打开本机目录为空间需要真人选择目录，属于空间增删管理 |
| `/api/workspace/connectOnline` | 连接在线空间要提交邀请码或成员令牌等凭据，凭据只走真人界面 |
| `/api/workspace/switchOrigin` | 切换 Worker 地址改变全部数据去向，属于高危管理操作 |
| `/api/workspace/remove` | 移除整个协作空间属于高危管理操作 |
| `/api/workspace/cf/abort` | 中止部署由安全交互卡上的真人按钮触发 |
| `/api/workspace/kb/review` | 运维知识库审稿发布与驳回必须由有权限的真人核验（`W-D5`） |
| `/api/workspace/surveys/delete` | 删除调研会连同全部回复样本（含原始 IP）与受访者附件永久删除，只给真人（在线空间另限 owner / admin） |
| `/api/workspace/members/update` | 成员角色升降与停用只给真人 |
| `/api/workspace/invites/list`、`/api/workspace/invites/create`、`/api/workspace/invites/revoke` | 邀请码属于成员准入凭据，签发、查看与吊销只给真人 |
| `/api/workspace/agentTokens/list`、`/api/workspace/agentTokens/create`、`/api/workspace/agentTokens/revoke` | Agent Token 管理只给真人 |
| `/api/workspace/archive/export`、`/api/workspace/archive/import` | 整空间归档会带出全部数据与原始 IP / 覆盖团队数据 |
| `/api/workspace/toolkit/events`、`/api/workspace/toolkit/approvals/list`、`/api/workspace/toolkit/approvals/answer` | 外部授权收件箱只在 Coda 桌面给主人看与作答，外部客户端不能自批 |
| `/api/workspace/toolkit/grants/list`、`/api/workspace/toolkit/grants/create`、`/api/workspace/toolkit/grants/revoke` | 协作空间工具包授权管理只给真人 |
| 调研原始 IP | `surveys/exportCsv` 的 `ipMode: raw` 只在 Work 界面给真人；工具执行器只接受 `hash` / `none`，`workspaceSurveyResponses` 与远端同名工具在查询层不读 IP 列 |
| CF 凭据明文 | API Token 与 `ADMIN_SECRET` 只经 `cfDeployCard.vue` 安全交互卡直交 Rust 内存，任何工具参数都不接收凭据 |

这 23 条路由不被任何工具调用，且全部 `isLocalClientOnly` 或另有主人角色校验；新增路由必须在 `Op::binding()` 中归类，否则编译失败。

## 3. 调用方抽象 `WorkspaceCaller`（`WT-D2`）

执行器只认 `coda_work::WorkspaceCallerBridge`（`label`、`actorId`、`isExternal`、`workspaceAllowed`、`confirmOwner`、`readLocalFile`、`noteUntrusted`）。宿主实现 `crates/codaRuntime/src/workspaceToolkit/caller.rs::WorkspaceCaller`：

| 构造 | 场景 | 授权卡通道 | 本机文件范围 | 来源标签 |
| --- | --- | --- | --- | --- |
| `turn(asker, toolCallId, workspace)` | 电脑本机主人的 Coda Bot / Work 浮窗 / Harness 回合（配对设备、接力、群成员与受限回合不给提问通道与本机目录，强制授权卡一律 403） | 本回合页面提问通道（`permission: true` 的单选卡） | 本回合工程目录 | `Coda Bot` |
| `globalMcp(approvals)` | 本机 `/mcp` 全局令牌会话 | 外部授权收件箱 | 无（拒绝读本机文件） | `本机 MCP · 全局令牌` |
| `granted(approvals, grant)` | `coda_wst_` 授权会话与 ACP 注入 | 外部授权收件箱，与授权吊销、调用取消竞速 | 授权的本机目录 | `外部 Agent · 名称` / `agy 会话 · 名称` |

- **fail closed**：`ownerCard` / `guarded` 工具没有调用方或没有授权通道时返回 403；主人拒绝返回 `OWNER_DENIED`（403），提示模型不要换方式重试。
- **本机文件**：路径须为绝对路径，`canonicalize` 后必须落在允许目录内、是普通文件且不超过上限（附件 64 MiB、CSV 20 MiB，与对应路由一致），读取在阻塞线程执行并响应取消。
- **挂钟**：默认 120 秒；带授权卡的工具 960 秒（含等待主人）；CF 预检 930 秒、部署 240 秒。
- **团队成员**：带授权卡的 7 个工具列入 `tools/entries.rs::excludedFromTeam`，子 Agent 与团队成员看不到。

## 4. 外部授权收件箱（`WT-D5`）

- **后端**：`crates/codaRuntime/src/workspaceToolkit/inbox.rs::WorkspaceApprovals`，挂在 `WorkspaceHub` 上；同时最多 20 张待批（`TOO_MANY_APPROVALS` / 429），参数预览截断到 16 KiB；询问方被取消或授权被吊销时撤卡并广播 `approvalResolved`。
- **主人在线**：以事件流订阅者计数判定；没有订阅时外部询问立即失败 `OWNER_UNAVAILABLE`（409），不挂起。
- **路由**：`GET /api/workspace/toolkit/events`（SSE：首帧 `snapshot`，随后 `approval` / `approvalResolved`，20 秒心跳）、`/api/workspace/toolkit/approvals/list`、`/api/workspace/toolkit/approvals/answer`（选项必须是卡片列出的），全部 `isLocalClientOnly`。
- **前端**：`apps/desktop/web/src/components/builtinTools/workspace/workspaceApprovalStack.vue` 挂在桌面 `App.vue` 根部并 `Teleport` 到 `body`，在本机桌面（`hostCapabilities.workspaceApprovals`）且已下载 Work 时订阅；无论当前在 Coda、Work、Harness 还是 Science 页面，卡片都在右下角弹出；断线按 2→30 秒退避重连，以快照为准。

## 5. 授权令牌与对外 MCP（`WT-D8`）

### 5.1 令牌与存储

- 前缀 `coda_wst_`，授权 ID `wsg_…`；对外授权存于 `<数据目录>/workspace/toolkitGrants.json`，只存 SHA-256 摘要，令牌明文只在签发响应中出现一次；最多 32 个对外授权；最近使用时间每 10 分钟落盘一次。
- ACP 授权只在内存，随会话签发（全部可授权子集、全部空间、本机目录为会话工作目录），会话关闭、Coda 停服时吊销；吊销立即中止在途调用与等待中的授权卡。
- 签发路由 `/api/workspace/toolkit/grants/create` 要求名称（≤60 字符）、至少一个子集、`acceptRisk: true`；空间范围须为已登记空间；勾选 `files` 时必须指定存在的本机绝对目录。

### 5.2 工具子集

| 子集 | 工具 |
| --- | --- |
| `read` | 出口非 `botOnly` 的全部 `read` 风险工具与 `workspaceCacheSync` |
| `docs` | `workspaceDocDraft`、`workspaceDocSave`、`workspaceDocLock`、`workspaceDocVerify`、`workspaceSpaceUpsert`、`workspaceDocDelete`、`workspaceDocRestore`、`workspaceDocShare` |
| `kb` | `workspaceKbPropose` |
| `todo` | `workspaceTodoUpsert`、`workspaceTodoDelete` |
| `survey` | `workspaceSurveyUpsert`、`workspaceSurveyValidity`、`workspaceSurveyImportCsv` |
| `files` | `workspaceAttachmentUpload` |

### 5.3 三个出口

| 出口 | 认证 | 可见工具 | 授权卡 |
| --- | --- | --- | --- |
| Coda 回合（折叠组 `workspace`） | 本机主人会话 | 全部 35 个（`localOwner` 另需本机主人与 Work 启用） | 本回合提问通道 |
| 本机 `/mcp` 全局令牌 | 设置 → MCP 的全局令牌 | 出口非 `botOnly` 的 32 个（`registry/mcpSource.rs::workspaceToolOnMcp` 以目录为准） | 外部授权收件箱 |
| 本机 `/mcp` 授权会话（`coda_wst_`） | 作用域令牌；HTTP `Authorization: Bearer`，或 `--coda-mcp-stdio --runtime <数据目录>/workspace/toolkitRuntime.json --token-env CODA_WORKSPACE_TOKEN` | 授权子集内的工具，且只在授权空间内 | 外部授权收件箱 |
| 远端 Worker `/mcp` | Agent Token `coda_ws_agent_`（scope 见下） | 出口为 `everywhere` 的 15 个 | 无（远端不提供任何需授权卡的工具） |

远端 Agent scope（`apps/workspace/src/auth.ts` 与 `@coda/contracts/workspace` 的 `workspaceAgentScopes` 一致）：`kb:read`、`kb:propose`、`doc:read`、`doc:draft`、`todo:write`、`survey:summary`、`survey:read`（新增：去 IP 单条样本）。远端工具参数名与本机一致（检索参数 `query`，兼容旧名 `q`）。

授权签发界面在 Work 协作空间设置 →「MCP、Agent 授权与 Token」：勾选子集、空间范围（默认只限当前空间）、本机目录与剩余风险确认，签发后给出 stdio / HTTP 两种 `mcpServers` 片段，并列出只给真人的接口清单（来自 `/api/workspace/toolkit/grants/list` 的 `catalog.humanOnly`）。

## 6. ACP 注入

- `crates/codaHarness/src/acp/inject.rs::McpInjector::issue(cwd, InjectOptions { remoteToolkit, workspaceToolkit })` 返回 `entries: Vec<Value>`；`crates/codaRuntime/src/workspaceToolkit/mod.rs::CombinedInjector` 分别向 Harness 远程工具包与协作空间工具包签发，组合 ID 统一吊销与查询污点。
- 设置 `AcpSettings.workspaceToolkit`（默认开启），Harness ACP 会话「+」菜单「协作空间工具包」开关；只影响之后新建或载入的会话；Work 未下载或本机 `/mcp` 端口尚未就绪时不注入。
- 注入条目名 `coda-workspace`，为 Coda 自身可执行文件的 `--coda-mcp-stdio` 桥；`mcpServers` 是 ACP 公开协议字段，不触碰合规红线 `C-1`～`C-6`。

## 7. 安全对照

| 闸门 | Coda 回合 | 本机 MCP 全局令牌 | `coda_wst_` / ACP | 远端 Worker |
| --- | --- | --- | --- | --- |
| 删除 / 覆盖恢复 / 公开分享 / 开放调研 / CSV 导入 / 文件上传 | 执行器弹卡（本回合） | 执行器弹卡（收件箱），文件上传与本机 CSV 因无目录拒绝 | 执行器弹卡（收件箱），本机路径限定授权目录 | 不提供 |
| 运维知识库发布 | 只能提交 pending 提案；`workspaceDocSave` 拒绝写 runbook | 同左 | 同左，来源强制标注 `localMcp` | 只能提交 pending 提案 |
| 调研原始 IP | 不可得（查询层剥离；CSV 只 `hash` / `none`） | 同左 | 同左 | 查询层不读 IP 列 |
| CF 凭据 | 只经安全交互卡进 Rust 内存 | 工具不可见 | 工具不可见 | 不提供 |
| 不可信内容 | `approval/guard.rs::taintSources` 记入污点；带卡工具仍由执行器弹卡 | 外部 Agent 自负（签发页写明） | 授权标记污点，agy 权限卡去掉「总是允许」 | 工具描述标注不可信 |
| 空间范围 | 主人可见全部 | 全部 | 授权空间范围 | 单个 Worker |
| 团队成员 / 子 Agent | 带卡工具不可见 | — | — | — |

剩余风险（签发时如实告知）：外部 Agent 用它自己的本机工具做的事不受 Coda 管控；令牌泄露等同于授权范围内的协作空间访问。

## 8. 全仓登记清单与防漂移（`WT-D10`）

**硬性同步规则**：今后任何协作空间功能、路由或字段变更，必须在**同一改动**内同步：

| 登记点 | 内容 |
| --- | --- |
| `crates/codaWork/src/toolCatalog.rs` / `tools.rs` | 工具规格（风险、子集、出口、不可信、Schema）与执行器 |
| `crates/codaRuntime/src/routes/workspaceCollab/mod.rs` | `routeTable` 与 `Op::binding()`（只给真人的必须写理由） |
| `packages/contracts/frontendApi.json` | 路由清单 |
| `apps/workspace/src/mcp.ts`、`auth.ts` | 远端同名工具与 scope |
| `packages/bot/src/index.ts` | `workspaceTools`、进度文案、`autoTools` / `workspaceWriteReasons` / `workspaceCardTools` 审查分级、提示词 |
| `apps/desktop/web/src/components/bot/botToolLabels.ts` | 工具行动作标签 |
| `crates/codaRuntime/src/plugins/installer.rs` | 插件保留名单 |
| `crates/codaRuntime/src/approval/guard.rs` | 不可信来源 |
| `crates/codaRuntime/src/tools/entries.rs` | 团队排除（带卡工具） |
| `packages/contracts/src/workspace.ts` | 共享类型、`workspaceAgentScopes`、`workspaceToolSubsets` |
| 文档 | 本文 §2；[`AGENTS.md`](../AGENTS.md)、[`docMap.md`](./docMap.md)、[`readme.md`](./readme.md)、[`productFamily.md`](./productFamily.md)、[`workWorkspaceDesign.md`](./workWorkspaceDesign.md)、[`workspaceMcpGuide.md`](./workspaceMcpGuide.md)、`crates/codaWork/readme.md`、`crates/codaRuntime/readme.md`、`apps/workspace/readme.md`、`packages/workbench/readme.md` |

**自动核对**：`bun run --cwd packages/contracts validate:inventory`（`packages/contracts/scripts/validateApiInventory.ts`）在校验路由清单格式后逐行解析 `toolCatalog.rs` 的 `tool(...)` 与 `mod.rs` 的 `routeTable` / `Op::binding()`，核对：路由表 ↔ 归类 ↔ `frontendApi.json` 完全一致；归类引用的工具都在目录里，目录工具都有路由（纯界面跳转 `openInWorkspace` 除外）；`packages/bot` 工具常量、进度文案与按风险的审查分级；桌面标签；保留名单；不可信工具都在污点来源；带卡工具都在团队排除；远端 Worker 工具 = 目录 `everywhere` 子集；Worker scope = contracts scope；contracts 子集 = Rust 可授权子集；本文登记了每个工具与每条路由。书写格式变化须同步脚本。

## 9. 分期与验证

| 分期 | 内容 | 状态 |
| --- | --- | --- |
| WT1 | 工具目录与执行器、`WorkspaceCallerBridge`、23 个新工具、执行器授权卡 | 已合入 `dev` |
| WT2 | 外部授权收件箱、`coda_wst_` 授权与 `/mcp` 分派、ACP 组合注入、污点与团队排除 | 已合入 `dev` |
| WT3 | 桌面授权卡、Work 设置授权签发面板、ACP 开关、`packages/bot` 登记与标签 | 已合入 `dev` |
| WT4 | 远端 Worker 补齐 7 个工具与 `survey:read`、公开调研页字段说明渲染、文档与防漂移核对 | 已合入 `dev` |

本机静态验证结果见 §11 末尾「本机验证记录」；未在真机执行的项目一律标注待实机验证。

## 10. 现行文档同步状态

已同步：[`AGENTS.md`](../AGENTS.md)、[`docMap.md`](./docMap.md)、[`readme.md`](./readme.md)、[`productFamily.md`](./productFamily.md)、[`workWorkspaceDesign.md`](./workWorkspaceDesign.md)、[`workspaceMcpGuide.md`](./workspaceMcpGuide.md)、[`developerWhitepaper.md`](./developerWhitepaper.md)、[`harnessAcpDesign.md`](./harnessAcpDesign.md)、`crates/codaWork/readme.md`、`crates/codaRuntime/readme.md`、`apps/workspace/readme.md`、`packages/workbench/readme.md`。

## 11. 实机验收清单

全部**待实机验证**（2026-12-07 未在真机执行）：

| # | 场景 | 预期 | 状态 |
| --- | --- | --- | --- |
| 1 | Coda Bot 展开 `workspace` 组，列出 / 检索 / 读文档 / 看历史版本 | 只读工具直接执行，工具行标签正确 | 待实机验证 |
| 2 | Coda Bot 删除文档、恢复历史版本、删除 TODO | 每次弹主人授权卡（写明空间、标题、版本）；拒绝后模型停止且不换方式重试 | 待实机验证 |
| 3 | Coda Bot 新建调研后要求开放收集 | 新建为未开放草稿；开放时弹卡；关闭不弹卡 | 待实机验证 |
| 4 | Coda Bot 开启 / 关闭文档公开分享（在线空间） | 开启弹卡、关闭不弹卡；本地空间直接报不支持 | 待实机验证 |
| 5 | 本机 `/mcp` 全局令牌调用 `workspaceDocDelete` | 桌面右下角弹授权卡（来源「本机 MCP · 全局令牌」）；桌面未打开时立即 `OWNER_UNAVAILABLE` | 待实机验证 |
| 6 | Work 设置签发 `coda_wst_`（只限当前空间、勾 `files` 与目录）并用 stdio 片段接入 Claude Code / Codex | 只看到授权子集工具；访问其他空间被拒；上传目录外文件被拒；目录内上传弹卡 | 待实机验证 |
| 7 | 吊销上一步授权 | 会话立即失效，等待中的授权卡撤下 | 待实机验证 |
| 8 | agy 会话（工具包开关开）读调研样本后请求本机写权限 | 协作空间工具可用；读过不可信内容后 agy 权限卡标注并去掉「总是允许」；关闭开关后新会话不再注入 | 待实机验证 |
| 9 | 远端 Worker `/mcp` 用含 `survey:read` 的 Agent Token 调用 `workspaceSurveyResponses` | 返回样本不含 IP、IP 哈希与 UA；缺 scope 时 `-32003` | 待实机验证（需重新部署 Worker） |
| 10 | 公开调研页字段说明 | 有 `description` 的字段在标签下显示说明并以 `aria-describedby` 关联；联系方式按 `contactKind` 使用 email / tel 输入 | 待实机验证（需重新部署 Worker） |
| 11 | 只给真人的接口 | 任何出口的 `tools/list` 都没有审稿、成员、邀请码、Agent Token、原始 IP、空间增删、归档相关工具 | 待实机验证 |
| 12 | 浅色 / 深色模式下授权卡与授权面板 | 无泛黄与控件阴影外的多余装饰，文字可读 | 待实机验证 |

### 本机验证记录（2026-12-07，Linux x64 开发机，只记录真实执行的结果）

| 命令 | 结果 |
| --- | --- |
| `cargo check --workspace --exclude coda-desktop --locked --all-targets` | 通过；只有既有告警（`coda-core` 4 条、`coda-runtime` `memory/archive.rs` 1 条、`coda-harness` / `coda-work` / `coda-mobile` 未用依赖），本次改动零新增 |
| `cargo clippy -p coda-work -p coda-runtime -p coda-harness --locked --all-targets` | 通过；本次改动涉及的文件零告警（其余告警均在未改动文件中） |
| `cargo check -p coda-runtime --locked --no-default-features --features bot,harness` 与 `--features bot,work` | 均通过，无新增告警（Harness / Work 独立 App 的特性组合） |
| `cargo test -p coda-work --locked` | 通过（该 crate 没有测试模块，0 项；仓库规则不新增测试模块） |
| `cargo test -p coda-runtime --locked --lib approval` | 通过（既有 2 项） |
| `bun run typecheck`：`packages/contracts`、`packages/bot`、`packages/workbench`、`packages/harness`、`apps/workspace`、`apps/desktop/web` | 全部通过 |
| `bun run --cwd packages/contracts validate:inventory` | 通过：423 条路由；协作空间工具包 35 个工具、58 条路由（22 条只给真人）一致。反向核对：临时删去一条工具行标签与一条污点来源后报出 2 处不一致并以非零退出，已恢复 |
| `wrangler dev --local`（wrangler 4.171.1，`no_bundle` 直接加载 `coda_work` 内嵌的 `coda_bundler` 产物，本地临时 D1 / R2） | 通过：`/api/bootstrap` 初始化；调研保存后 `description` / `contactKind` / `acceptedMimes` / `maxFileBytes` 留在 `schemaJson`；公开页 `/f/<slug>` 渲染 3 处 `fieldHint` 与 `aria-describedby`，联系方式为 `type="email"`，开启附件时文件输入带 `accept`；签发含 `survey:read` 的 Agent Token，全部 7 个 scope 时远端 `/mcp` `tools/list` 为 15 个；新增只读工具逐个调用成功（不存在的 `docId` 正确报错）；`workspaceSurveyRead` 不含 `introJson` / `turnstileSiteKey`；公开提交一条样本后 `workspaceSurveyResponses` 只返回 `id`、`answers`、`isInvalid`、`submitterCountry`、`submittedAt`，不含 IP、IP 哈希与 UA；成员令牌直接调 `/mcp` 返回 401 |

自建 Worker 的更新部署须沿用一键部署的产物与配置（同一 Worker 名与 D1 / R2 绑定、`compatibility_date`、可观测性、`workers.dev` 与预览地址开关，`keep_vars`，secret 不动），并且**不能**跑 `apps/workspace` 的 `deploy` / `migrate` 脚本：一键部署的 D1 由 `POST /api/bootstrap` 幂等建表，没有 `d1_migrations` 记录，`wrangler d1 migrations apply` 会把 `0001_init.sql` 当成未执行再跑一遍。

未执行：桌面 GUI 与真机全流程（§11 表中各项）、`coda-desktop` 编译（开发机缺 GTK）。编译、类型检查与本地 Worker 冒烟通过不等于真机功能验证通过。
