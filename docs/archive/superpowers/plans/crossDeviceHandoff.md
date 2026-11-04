# 跨端工程接力与旧模型路径清理实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 实现“线上创建 → 桌面完整工作区继续、桌面创建 → 线上只读”，并让网页、桌面和 Agent 只经工具 SaaS 使用当前站点模型，同时彻底移除旧 TF-Router、用户手工 Key 和供应商配置路径。

**Architecture:** 采用单向工程接手，不做通用双向同步。云端工程保存 `origin` 与素材 `kind/clientRef`，桌面以 `.coda.json` 保存 `projectId/origin/siteId/userId/canvas/assets`，通过本机受限代理使用设备 Bearer 访问 SaaS；下载和上传都由用户明确触发，完整画布不离开桌面。模型鉴权采用服务端按任务签发、限模型、限时的内部 `sk-`，不复用旧凭据表、不暴露给用户，媒体通用协议与结果处理继续复用。

**Tech Stack:** Bun 1.3.14、TypeScript、Express 5、Zod、Vue 3、Pinia、bun:sqlite、原生 Web Fetch/Web Streams、NewAPI 官方 API、S3 兼容对象存储、Electrobun。

**Spec:** `docs/videoSaasArchitecture.md`（第 3、6、7、9、10、11、12 节）、`docs/siteApiWhitepaper.md`、`docs/newApiIntegration.md`、根 `AGENTS.md`。

## Global Constraints

- 只做 `cloud → desktop` 完整工程接手；`desktop` 来源工程线上只读，不做桌面工程反向完整接手、双向画布同步、实时文件监听或跨桌面续画。
- `origin` 在创建时确定且不可提升。`desktop` 来源工程的网页写操作全部拒绝；桌面设备仅可执行受支持的生产和显式导出，不能删除或改名云端工程。
- 所有工程、素材和任务继续由服务端按已认证 `userId + projectId` 授权，清单里的 `siteId/userId` 只做提示和错站检测，不是授权依据。
- 画布不上传云端；下载是不透明 `assetId` 命名的副本，本地修改不隐式覆盖云端对象；导出和参考素材只在用户明确动作时上传。
- 使用 `@coda/file` 进行磁盘读写；大文件传输使用 `createReadStream`/Web Streams，不直接调用原生 `fs` 或另造文件封装。
- 删除的是用户手工 Key、TF-Router、第三方模型供应商、旧供应商设置与回退路径。保留画布、文件、FFmpeg、Agent 编排、节点/工具/技能扩展、通用媒体协议和 S3 素材能力，不保留新旧模型链路开关。
- 允许服务端为当前用户创建短期内部 NewAPI `sk-`，因为官方媒体 relay 只接受 `sk-`。内部令牌必须限模型、限时、可撤销、仅服务端使用；绝不进入页面、localStorage、普通设置、日志或旧 `credentials` 表。
- `crossGroupRetry` 必须为 `false`，`model_limits_enabled=true`，`model_limits` 只能是当前模型 ID；禁止按名称猜测媒体能力、回退其他站点、共享管理 Key 或设置无限额度。
- 每个上游请求前刷新工具身份会话；内部令牌过期只在查询路径重新签发，已提交的付费 POST 不自动重试。退出登录、任务终态和令牌到期均处理撤销。
- 新项目清单只分配 `origin: "desktop"` 的 UUID；已有无清单目录不得自动变为 cloud 工程。目录移动必须保持相同 `projectId`，不覆盖不同工程的清单。
- 不新增依赖、测试模块、mock、fixture、临时自检脚本、通用供应商市场、支付、OAuth、本地账号系统或发布功能。验证使用现有 typecheck、标准构建、隔离真实 NewAPI、真实 HTTP 和真实浏览器/客户端。
- 新文件、目录、变量、组件与样式沿用 lowerCamelCase；Vue 保持 `template → script → style`；路由一接口一文件，路径变化后先运行 `bun run routes`，不手改生成的 `router.ts`/`cloudRouter.ts`。
- 删除旧凭据和设置属于不可逆迁移，只清理键和明确文件，不打印其值；历史 `requestId/requestHash/providerId/upstreamTaskId/sealed` 仅作审计保留，不恢复成可选供应商。
- 未获明确付费授权时不执行真实生成。未验证的模型类型、真实 R2、生产 HTTPS、Windows/Intel、正式安装包和真实 Turnstile 不得写成通过。

## Review Focus

- **越权与串站：** 伪造 `origin/siteId/userId/projectId` 不得提升能力；A 站身份不能读取或写入 B 站工程，桌面来源工程网页写操作必须 403。Task 2、4 验证。
- **重复付费与令牌泄漏：** 重试、刷新、重启和 15 分钟登录 JWT 到期不得重复提交付费 POST；内部 `sk-` 不出现在响应、页面、存储明文和日志。Task 1、3、4 验证。
- **重复素材与数据覆盖：** 上传重试、连点、素材重名、目录非空和目录移动不得重复占配额或覆盖其他工程。Task 2、4 验证。
- **不支持的能力：** 模型 ID 不存在、类型/参数未声明、语音扩展参数不支持和空目录必须显式拒绝，不能按名称推断或自动换模型。Task 1、3、4 验证。
- **旧路径复活：** 新页面不能出现手工 Key、TF 余额、供应商选择或官方中转入口；旧画布数组形式 `[providerId, modelId]` 只能作为数据读取模型 ID，不得形成供应商运行时。Task 5、6 验证。
- **启动与失败恢复：** 未知任务只有上游任务 ID 时才允许查询恢复，无 ID 保持 `unknown`；接手下载失败只能回滚/续传本次新文件，不删除用户原文件。Task 2、4 验证。

## 方案选择

### 方案 A（推荐）：内部短期令牌 + 完整接力

使用 NewAPI 标准 `POST /api/token`、按唯一名称 `GET /api/token/search`、`POST /api/token/:id/key` 和 `DELETE /api/token/:id`。令牌只用于当前用户当前模型，短期加密保存在服务端任务密封数据或进程内上下文，不使用旧凭据表。该方案可完成真实模型链路和工程接力，但需要在文档中把原“无需令牌交换”修订为“只在服务端按任务创建短期内部令牌”。

### 方案 B：完全禁止 `sk-`，等待站点改造

不创建任何 `sk-`。只完成工程来源、接手和旧路径清理；文本与媒体生成必须等主站提供接受登录 JWT 的接口后才能接入。该方案在本阶段不能完成真实生成，不满足“删除后仍可生产”，只有用户明确接受暂停生成时才选择。

以下任务均按方案 A 执行。

## File Structure

### 身份与模型

- `packages/identity/src/types.ts`：增加内部 `RelayToken` 与签发输入类型。
- `packages/identity/src/newApi.ts`：复用当前用户鉴权请求，实现签发、精确查找、读取完整 key、撤销。
- `apps/lite/server/src/utils/cloud/identity.ts`：按 `session.profile.issuer` 路由签发和撤销，禁止跨站。
- `apps/lite/server/src/utils/cloud/modelCatalog.ts`：每站模型能力声明、Zod 校验、与 `entitlement.modelIds` 求交集。
- `packages/providers/src/media/newApi.ts`：固定 NewAPI 媒体协议，不包含官方地址、手工 Key、余额或第三方 fallback。
- `apps/lite/server/src/utils/cloud/{media,chat,tasks}.ts`：用站点内部令牌替换用户凭据，保存站点/会话/上游任务和结果。
- `apps/desktop/server/src/routes/cloud/ai/{models,generate}.ts`：桌面 Agent 的模型列表和 SaaS SSE 推理入口。
- `packages/media/src/{types,validation,models,client}.ts`：公开请求只保留 `modelId`，不再接受 `providerId`。

### 工程与接力

- `apps/lite/server/src/utils/cloud/{database,types,projects,assets}.ts`：工程来源、素材分类、幂等引用和公共能力校验。
- `apps/desktop/server/src/routes/cloud/projects/get.ts`：桌面接手的单工程读取。
- `apps/desktop/server/src/routes/desktop/cloud/`：按方法/路径白名单的项目、素材、上传下载代理；每个接口一个文件。
- `apps/desktop/server/src/utils/desktop/account.ts`：保留账号专用 client，另加进程内受限 `cloudFetch`，不把设备令牌暴露给页面。
- `apps/desktop/web/src/lib/projectManifest.ts`：`.coda.json` 校验、原子读写、素材映射。
- `apps/desktop/web/src/lib/cloudClient.ts`：本机代理、项目/素材/任务与本地副本协调。
- `apps/desktop/web/src/stores/workspace.ts`：以 `projectId` 为身份、目录为位置，处理目录移动与无清单旧目录。
- `apps/desktop/web/src/pages/home/index.vue`：创建桌面工程、选择并接手线上工程。
- `apps/desktop/web/src/pages/workspace/`：保留完整画布，使用本地副本与显式上传，不做云画布。
- `apps/lite/web/src/`：工程来源展示和桌面来源工程线上只读控制。

### 清理与文档

- 删除 `packages/providers/src/language/tfRouter.ts`、`packages/providers/src/media/{tfRouter,apiMart,metaso,compshare}.ts`、供应商 VM/余额/调试/内存队列和用户手工 Key 入口。
- 删除 `apps/desktop/server/src/routes/cloud/credentials/*` 与云端凭据存储，保留其他设置。
- 删除 `apps/desktop/web/src/components/settings/{tfAccount,tfRechargeDialog}.vue` 及手工供应商设置、官方中转登录/充值引导；不删除通用节点、工具、技能或 FFmpeg 能力。
- 新建 `docs/crossDeviceHandoff.md`：最终工程与内部令牌契约、接手/导出流程、错误与验证范围。
- 更新 `AGENTS.md`、`README.md`、`docs/{development,cloudRuntime,moduleBoundaries,videoSaasArchitecture,siteApiWhitepaper,newApiIntegration,readme}.md`、`packages/identity/readme.md`。

---

## 执行准备

- 使用 `superpowers:using-git-worktrees` 从 `f1c24ab` 创建 `.worktrees/crossDeviceHandoff`，分支为 `feat/crossDeviceHandoff`；不改动主工作树的 `jarA.txt` 或文档 stash。
- 将本计划保存为 `docs/archive/superpowers/plans/crossDeviceHandoff.md` 并提交 `docs: 规划跨端工程接力与模型路径清理`，随后按 Task 1–6 使用子代理驱动实施与逐任务审查。

---

### Task 1: 固定模型能力目录与内部短期凭据

**Files:**
- Modify: `packages/identity/src/types.ts`
- Modify: `packages/identity/src/newApi.ts`
- Modify: `apps/lite/server/src/utils/cloud/identity.ts`
- Create: `apps/lite/server/src/utils/cloud/modelCatalog.ts`
- Modify: `apps/lite/server/src/utils/cloud/index.ts`
- Modify: `apps/desktop/server/src/routes/cloud/media/models.ts`
- Modify: `packages/identity/readme.md`
- Modify: `docs/newApiIntegration.md`

**Interfaces:**

```ts
type RelayToken = { id: number; key: string; expiresAt: number };
type RelayTokenInput = { name: string; modelId: string; expiresAt: number };

createRelayToken(session: IdentitySession, input: RelayTokenInput): Promise<RelayToken>;
revokeRelayToken(session: IdentitySession, id: number): Promise<void>;
```

- `expiresAt` 在工具内使用 Unix 毫秒，NewAPI `expired_time` 使用 Unix 秒。默认签发有效期 60 分钟，禁止永久令牌。
- `POST /api/token` 使用 `name`、`expired_time`、`remain_quota`、`unlimited_quota:false`、`model_limits_enabled:true`、`model_limits:<modelId>`、`cross_group_retry:false`、`allow_user_quota_query:false`。
- 剩余额度取当前用户 `/api/user/self` 的 `quota`；缺失、非安全整数或小于等于 0 时拒绝签发，不能改为无限额度。令牌只用于当前站点、当前用户、当前模型。
- AddToken 不返回完整 key，必须按唯一任务名精确查找，再调用 `POST /api/token/:id/key`。只校验唯一名称对应的单条记录，不把搜索结果、掩码 key 或完整 key 返回给客户端。
- `modelCatalog` 用 `CODA_SITE_A_MODELS` / `CODA_SITE_B_MODELS` 的 JSON 数组声明 `id/label/type/protocol` 及类型能力。协议只允许 `openaiChatCompletions`、`openaiImages`、`newApiVideoAsync`、`openaiSpeech`。默认空数组表示未开放生成，非法配置在监听前失败。
- `GET /api/cloud/media/models` 只返回声明能力与当前权益 `modelIds` 的交集；`text` 单独用于文本/Agent 列表。`providerId` 不作为输入或用户选择项。

- [x] **Step 1: 定义令牌与目录契约。** 在身份类型和 NewAPI 适配器实现签发、精确查找、读取 key、撤销；在目录中校验每个模型 ID、协议及该协议允许的参数。模型能力必须由配置声明，不从名称推断。
- [x] **Step 2: 接入身份 facade 和模型目录。** 每次签发/撤销前通过 `authenticateStoredSession` 刷新当前用户会话；保持会话 issuer 与站点 Origin 一致。目录只读接口返回交集和明确空数组。
- [ ] **Step 3: 用两个隔离真实 NewAPI 验证无付费令牌生命周期。** 本次已完成创建、按名查找、服务器侧读取完整 key、约束、同条件复用和撤销；非法模型、零额度、错误 Origin 和重复任务名的完整负例矩阵未集中复验，保持未完成。
- [x] **Step 4: 类型检查并提交。** 已有提交 `3ab019e`；identity/server 在集中首轮通过，受影响 Web 在类型修复后聚焦通过，`git diff --check` 通过。

---

### Task 2: 工程来源、线上只读与线上工程接手

**Files:**
- Modify: `apps/lite/server/src/utils/cloud/database.ts`
- Modify: `apps/lite/server/src/utils/cloud/types.ts`
- Modify: `apps/lite/server/src/utils/cloud/projects.ts`
- Modify: `apps/lite/server/src/utils/cloud/assets.ts`
- Modify: `apps/lite/server/src/utils/cloud/index.ts`
- Create: `apps/desktop/server/src/routes/cloud/projects/get.ts`
- Create: `apps/desktop/server/src/routes/desktop/cloud/projects/list.ts`
- Create: `apps/desktop/server/src/routes/desktop/cloud/projects/get.ts`
- Create: `apps/desktop/server/src/routes/desktop/cloud/projects/create.ts`
- Create: `apps/desktop/server/src/routes/desktop/cloud/assets/list.ts`
- Create: `apps/desktop/server/src/routes/desktop/cloud/assets/download.ts`
- Modify: `apps/desktop/server/src/utils/desktop/account.ts`
- Create: `apps/desktop/web/src/lib/projectManifest.ts`
- Create: `apps/desktop/web/src/lib/cloudClient.ts`
- Modify: `apps/desktop/web/src/stores/workspace.ts`
- Modify: `apps/desktop/web/src/pages/home/index.vue`
- Modify: `apps/lite/web/src/api.ts`
- Modify: `apps/lite/web/src/projectPanel.vue`
- Modify: `apps/lite/web/src/assetsPanel.vue`
- Modify: `apps/lite/web/src/mediaPanel.vue`
- Modify: `apps/lite/web/src/chatPanel.vue`
- Modify: `apps/lite/web/src/tasksPanel.vue`
- Modify: `apps/desktop/server/src/cloudRouter.ts`（仅生成器）
- Modify: `apps/desktop/server/src/router.ts`（仅生成器）

**Interfaces:**

```ts
type ProjectOrigin = "cloud" | "desktop";
type ProjectChannel = "web" | "device";
type ProjectAction = "read" | "manage" | "produce" | "export";
type ProjectAccess = { channel: ProjectChannel; action: ProjectAction };

projects.get(userId: string, projectId: string, access?: ProjectAccess): CloudProject & { origin: ProjectOrigin };
projects.create(userId: string, name: string, input: { id?: string; origin: ProjectOrigin; channel: ProjectChannel }): CloudProject & { origin: ProjectOrigin };
```

- 数据库升级 `user_version=4`：`projects.origin TEXT NOT NULL DEFAULT 'cloud' CHECK(origin IN ('cloud','desktop'))`；`assets.kind TEXT NOT NULL DEFAULT 'input' CHECK(kind IN ('input','generated','export'))`；`assets.clientRef TEXT`；部分唯一索引 `(userId,projectId,clientRef) WHERE clientRef IS NOT NULL`。既有项目为 cloud、既有素材为 input。
- `desktop` 来源：`read` 对网页和设备开放；`manage` 两端均拒绝；`produce/export` 仅设备开放，网页一律 403。`cloud` 来源按现有个人工程规则允许。`POST /tasks/status` 是读操作，不按 HTTP 方法判断。
- 创建时 web 只能创建 cloud、设备只能创建 desktop。客户端 UUID 可传给 `create` 做幂等；同用户同 ID/来源/名称返回原记录，冲突或其他用户记录返回 409/404，不泄露内容。
- `.coda.json`：

```ts
{
  formatVersion: 1;
  projectId: string;
  origin: ProjectOrigin;
  siteId: "siteA" | "siteB" | null;
  userId: string | null;
  canvas: string;
  assets: { id: string; path: string; name: string; mimeType: string; size: number; kind: "input" | "generated" | "export"; clientRef?: string; state?: "pending" | "ready" }[];
}
```

- 新建桌面工程只创建本地 UUID 和清单，离线可编辑；第一次联网生成/导出时由本机代理幂等建立 cloud 记录。无清单旧目录首次打开分配 desktop UUID；已知 cloud 清单缺失不得改成 desktop。
- 首次接手只允许空目录或同 `projectId` 的未完成清单。先写清单和 `画布1.json`，逐个下载到 `assets/<assetId>.<受支持扩展>`，generated 素材使用 `assets/generated/<assetId>.<受支持扩展>`；下载前先登记 `state:"pending"`，成功后才改为 `ready`（旧清单缺省按 ready），全部 exclusive；每个文件完成后原子更新清单，允许同工程续传，禁止覆盖其他文件。
- 同一已绑定工程允许显式增量同步新增或缺失素材，以承接生成结果回流；仍不自动轮询、不上传画布，也不把完成初次接手误当成永久禁止更新。缺文件可 exclusive 补下载，已有但大小不符必须停止并保留原文件。
- 本地副本只做元数据映射，不上传画布。目录移动时新旧清单 `projectId` 必须相同，否则停止，不能把两个目录合并成一个工程。
- 网页看到 desktop 工程时隐藏/禁用写操作，但服务端仍逐接口拒绝。

- [x] **Step 1: 完成迁移与公共能力闸门。** 所有现有项目/素材/任务/对话读写调用都传入 channel/action，不能只拦截 UI 或只按 HTTP 方法。生成器更新路由。
- [x] **Step 2: 实现受限本机代理与工程清单。** `cloudFetch` 只接受白名单路径/方法，Bearer 由本机保存；支持流式下载和正确的 Content-Length，不返回设备令牌。
- [x] **Step 3: 实现线上工程接手。** 复用原生目录选择、画布创建、清单校验和原子写，逐步保存素材映射并支持同工程续传。桌面打开后得到与云端相同 `projectId` 和 `origin:"cloud"`。
- [ ] **Step 4: 验证真实接手和只读。** 本次已验证 projectId/origin、跨用户/跨站 404、rename/generate 403 和读取可用；remove/upload/cancel/send 全量 403、tasks/status 及目录冲突矩阵未集中复验，保持未完成。
- [x] **Step 5: 类型检查、构建并提交。** 已有提交 `85f5baa`；受影响类型检查、`build:server` 与 `git diff --check` 已在既往及本次集中阶段完成。

---

### Task 3: 文本与 Agent 经 SaaS 推理

**Files:**
- Modify: `apps/lite/server/src/utils/cloud/chat.ts`
- Create: `apps/desktop/server/src/routes/cloud/ai/models.ts`
- Create: `apps/desktop/server/src/routes/cloud/ai/generate.ts`
- Modify: `apps/desktop/server/src/utils/ai/index.ts`
- Modify: `apps/desktop/server/src/routes/ai/models.ts`
- Modify: `apps/desktop/server/src/routes/ai/generate.ts`
- Modify: `apps/desktop/server/src/utils/desktop/account.ts`
- Modify: `apps/lite/server/src/utils/cloud/index.ts`
- Modify: `apps/desktop/server/src/cloudRouter.ts`（仅生成器）
- Modify: `apps/desktop/server/src/router.ts`（仅生成器）

**Interfaces:**
- 云端 `POST /api/cloud/ai/generate` 使用当前会话和 `modelId`，复用 `streamAi` 的 OpenAI Completions SSE 与错误边界，不接受 `providerId`、API 地址或用户 Key。
- 本机 `/api/ai/models`、`/api/ai/generate` 保持现有调用形状，内部改为 `desktopAccount.cloudFetch` 调用 SaaS，设备令牌不进入页面。
- 文本任务仍保存 `requestId/requestHash/sessionId`；普通 `chat/send` 的同用户、同 `requestId`、同内容返回原记录，SSE `/ai/generate` 的重复 `requestId` 返回 409/`duplicate_request`。已跨过调用边界的失败标 `unknown`，不自动重发。

- [x] **Step 1: 替换文本凭据与目录。** `cloud/chat.ts` 使用 Task 1 的站点内部令牌和模型交集，Origin 只取 `session.profile.issuer`；删除 `CODA_CLOUD_TEXT_ORIGIN/MODELS` 与 `accountText` 依赖。
- [x] **Step 2: 实现 SaaS SSE 推理。** 复用 `streamAi` 的协议、消息、工具调用和传输限制，令牌仅注入服务端；每次调用前刷新会话，结束/失败撤销内部令牌。
- [x] **Step 3: 本机代理现有 Agent 路径。** 保留本地 Agent 编排和工具执行，SaaS 只负责模型消息；透传 SSE 状态、header 和关闭信号，不把桌面绝对路径发给云端。
- [x] **Step 4: 验证鉴权与协议。** Task 3 已用两个真实 NewAPI 验证模型隔离、错误模型/无权益/跨站/失效设备拒绝、错误 SSE、流关闭和令牌撤销；未把失败路径写成成功 delta/toolCall/usage，未执行付费文本生成。
- [x] **Step 5: 类型检查、构建并提交。** 已有提交 `f7a54f8`；Task 3 记录受影响类型检查、`build:server` 和 `git diff --check` 通过，本次另完成两个标准构建。

---

### Task 4: 媒体生成、结果回流与显式导出

**Files:**
- Create: `packages/providers/src/media/newApi.ts`
- Modify: `packages/media/src/types.ts`
- Modify: `packages/media/src/validation.ts`
- Modify: `packages/media/src/models.ts`
- Modify: `packages/media/src/client.ts`
- Modify: `apps/lite/server/src/utils/cloud/media.ts`
- Modify: `apps/lite/server/src/utils/cloud/tasks.ts`
- Modify: `apps/lite/server/src/utils/cloud/types.ts`
- Modify: `apps/lite/server/src/utils/cloud/assets.ts`
- Create: `apps/desktop/server/src/routes/desktop/cloud/assets/upload.ts`
- Modify: `apps/desktop/server/src/utils/desktop/account.ts`
- Modify: `apps/desktop/server/src/routes/ai/media/generate.ts`
- Modify: `apps/desktop/server/src/routes/ai/media/models.ts`
- Modify: `apps/desktop/server/src/routes/ai/media/tasks/status.ts`
- Modify: `apps/desktop/server/src/routes/ai/media/tasks/cancel.ts`
- Modify: `apps/desktop/web/src/lib/cloudClient.ts`
- Modify: `apps/desktop/web/src/lib/projectManifest.ts`
- Modify: `apps/desktop/web/src/pages/workspace/index.vue`
- Modify: `apps/desktop/web/src/pages/workspace/panels/canvas/components/fileTree.vue`
- Modify: `apps/desktop/web/src/pages/workspace/panels/canvas/components/canvasMenu.vue`
- Modify: `packages/nodeShared/src/groupNodeModels.ts`
- Modify: `packages/nodeScaffold/src/nodeAi.ts`
- Modify: `packages/nodes/imageGenerationNode/src/index.vue`，统一只传 `modelId`。
- Modify: `packages/nodes/videoGenerationNode/src/index.vue`，统一只传 `modelId`。
- Modify: `packages/nodes/audioGenerationNode/src/index.vue`，统一只传 `modelId`。
- Modify: `packages/nodes/textNode/src/index.vue`，统一只传 `modelId`。
- Modify: `packages/nodes/frameAnalysisNode/src/aiAnalysis.ts`，保留分析结果但不再传递供应商。
- Modify: `packages/nodes/frameAnalysisNode/src/videoAnalysis.ts`，历史分析记录只保留模型与审计信息。
- Modify: `packages/nodes/frameAnalysisNode/src/index.vue`，模型选择只传 `modelId`。
- Modify: `packages/nodes/imageNode/src/components/imageVariationGenerator.vue`，模型选择只传 `modelId`。
- Modify: `packages/nodes/director3dNode/src/directorPanel.vue`，模型选择只传 `modelId`。
- Modify: `packages/nodes/director3dNode/src/index.vue`，推理由 SaaS 执行且只传 `modelId`。
- Modify: `packages/tools/mediaGeneration/src/index.ts`，统一只传 `modelId`。

**Interfaces:**
- 公开生成请求为 `{ projectId, requestId, mediaType, modelId, input }`，不接受 `providerId`。历史数据库 `providerId` 只作审计，新记录固定 `newApi`。
- `CloudTaskData` 增加 `channel` 和可选的内部令牌密封字段；`view()` 只返回结果，不返回令牌。
- `assets.upload(..., { kind, clientRef })`：相同用户/工程/clientRef 返回原素材，其他冲突 409；SaaS 生成输出为 `generated`，明确导出为 `export`，`clientRef` 使用任务/上传 UUID。
- 本机代理把返回的 cloud `assetId` 下载为 `assets/generated/<assetId>.<ext>`，再返回本地路径。生成结果已入 S3，不得再次上传同一结果。

- [x] **Step 1: 实现 NewAPI 媒体协议。** 图片走 `/v1/images/generations`，视频走 `/v1/video/generations` 与同用户任务查询，音频走 `/v1/audio/speech`。只发送目录声明的字段；不支持的高级音频参数、未知 task_id、异常状态或资源 Origin 必须显式拒绝。复用 `createMediaGenerator` 的结果解码与 S3 保存。
- [x] **Step 2: 持久化任务与内部令牌生命周期。** `submit` 先检查工程归属、来源能力、当前权益和幂等；`execute` 使用密封的站点/会话和内部令牌。每次请求前刷新身份；过期仅允许换令牌查询，不能重新 POST 生成。终态撤销；退出登录撤销该会话的内部令牌并如实返回撤销结果。
- [x] **Step 3: 查询恢复与结果保存。** `running` 重启后仍是 `unknown`；有上游 ID 只查询恢复，无 ID 保持待确认。生成结果写 `kind:"generated"` 且 `clientRef=task.id`，保存失败回滚本批，不删除既有素材。
- [x] **Step 4: 实现本机生成与下载。** 本机 `/api/ai/media/*` 维持原调用形状，内部通过设备 Bearer 调用 SaaS 并附当前 `projectId`；下载结果为本地副本并更新清单。不得让页面读取站点或设备令牌。
- [x] **Step 5: 实现显式导出与幂等。** 在现有文件树/导出菜单增加“上传到工程”，只处理支持的图片/视频/音频，串行上传并显示真实结果；`createReadStream` 保持 Content-Length、MIME 和实际大小一致。上传重试和连点返回同一素材，不重复占配额；没有监听目录或自动上传画布。
- [x] **Step 6: 模型选择与旧画布数据。** 新请求只用 `modelId`；旧 `[providerId, modelId]` 只在读取已有画布时提取模型 ID，不创建供应商、不把原值写回成可用配置。缺少模型时要求用户重选，不静默选择其他模型。
- [ ] **Step 7: 验证。** 已有提交 `60b15a0`、`dfe62e8`，本次完成真实 A/B 目录、正常内部令牌生命周期和上传重试/连点/配额；真实到期换发查询、完整任务恢复与付费媒体行为仍未验证，保持未完成。类型修复后聚焦检查及两个构建通过，`git diff --check` 通过。

---

### Task 5: 删除旧模型路径并同步规则

**Files:**
- Delete: `packages/providers/src/language/tfRouter.ts`
- Delete: `packages/providers/src/media/tfRouter.ts`
- Delete: `packages/providers/src/media/apiMart.ts`
- Delete: `packages/providers/src/media/metaso.ts`
- Delete: `packages/providers/src/media/compshare.ts`
- Delete: `apps/desktop/server/src/utils/media/provider.ts`
- Delete: `apps/desktop/server/src/utils/media/billing.ts`
- Delete: `apps/desktop/server/src/utils/media/debug.ts`
- Delete: `apps/desktop/server/src/utils/media/tasks.ts`
- Delete: `packages/taskQueue/`（先确认无调用方）
- Delete: `apps/desktop/server/src/routes/cloud/credentials/`
- Delete: `apps/desktop/server/src/routes/providers/`
- Delete: `apps/desktop/server/src/routes/desktop/providerFile/`
- Delete: `apps/desktop/web/src/components/settings/tfAccount.vue`
- Delete: `apps/desktop/web/src/components/settings/tfRechargeDialog.vue`
- Delete: 手工供应商模型设置、官方中转登录/充值引导和供应商调试界面。
- Modify: `packages/providers/index.ts`、`apps/desktop/server/src/app.ts`、`apps/desktop/server/src/utils/conf/index.ts`、`apps/lite/server/src/utils/cloud/{database,settings,index}.ts`
- Modify: `apps/desktop/server/src/utils/plugins/install.ts`、`apps/desktop/web/src/lib/desktopProtocol.ts`、`apps/desktop/web/src/stores/settings.ts`
- Modify: `apps/desktop/web/src/components/settings/index.vue`、`apps/desktop/web/src/router/index.ts`、`apps/desktop/web/src/components/settings/panels/account.vue`
- Modify: `apps/desktop/server/scripts/build.ts`、`electrobun.config.ts`、`bun.lock`（仅在删除无用 workspace/依赖时由包管理器更新）
- Modify: `AGENTS.md`、`README.md`、`docs/{development,cloudRuntime,moduleBoundaries,videoSaasArchitecture,siteApiWhitepaper,newApiIntegration,readme}.md`、`packages/identity/readme.md`
- Create: `docs/crossDeviceHandoff.md`

- [x] **Step 1: 用 Grep 证明调用方已迁移。** 逐项检查 `tfRouter`、`customProviders`、`mediaProviderConfigs`、`accountText`、`/api/cloud/credentials`、`mediaTasks`、`providerFile` 和旧模型队列没有生产调用方。先保留 Agent 编排、画布、FFmpeg 和非模型扩展，不误删更新器。
- [x] **Step 2: 删除不可逆旧配置和运行时。** `removeLegacySettings` 只删除旧键、旧供应商生成文件及云端 `credentials` 表，不打印值；迁移文档明确不可逆，历史任务 providerId 仅作审计。非模型扩展继续可用，不保留新旧链路开关。
- [x] **Step 3: 清理 UI 和打包清单。** 删除手工 Key、TF 余额/充值、官方中转登录和供应商调试入口，保留当前双站账号入口。构建清单不得再引用已删除文件，依赖只在没有调用方时由包管理器更新。
- [x] **Step 4: 同步契约。** `docs/crossDeviceHandoff.md` 写明工程来源、清单、下载/导出、内部短期令牌、撤销和异常语义；`videoSaasArchitecture.md` 将“无需令牌交换”修订为“只在服务端按任务创建短期内部令牌”，不得保留旧描述的完成状态。白皮书补充站点必须支持的令牌管理与模型协议，不能把目标接口写成官方已实现。
- [x] **Step 5: 全仓检查并提交。** 已有提交 `9a55c3e`；本次首轮全仓 typecheck 的一处类型错误已修复并聚焦复验，`build:server` 与 `git diff --check` 通过，旧代表路径真实 HTTP 404，Chrome 设置页无手工 Key/旧供应商入口。真实旧数据迁移仍单列为未验证。

---

### Task 6: 真实双端验收与交付

**Files:**
- Modify: `README.md`
- Modify: `docs/crossDeviceHandoff.md`
- Modify: `docs/cloudRuntime.md`
- Modify: `docs/development.md`
- Modify: `docs/videoSaasArchitecture.md`
- Modify: `docs/archive/superpowers/plans/crossDeviceHandoff.md`

- [x] **Step 1: 全仓标准检查。** 已按要求执行一次组合；首轮 typecheck 暴露 `nodeScaffold` 泛型类型错误，修复后聚焦类型检查、两个构建和 `git diff --check` 通过，未声称原组合一次通过。路由仅改实现未改路径，无需重新生成。
- [x] **Step 2: 真实 NewAPI 无付费验收。** 两个独立 Docker volume 实例完成内部令牌创建、按名查找、完整 key 仅服务器侧读取、限模型/限时/禁跨组、复用、撤销和主动登录刷新；未用 mock、公共管理 Key、TF-Router 或付费生成。
- [x] **Step 3: 真实接力验收。** 以 macOS ARM 桌面 `createApp` 本机 HTTP 和真实 Chrome DOM 完成 cloud 接手、真实素材/画布、FFmpeg 导出与显式上传、export 幂等配额、desktop 首次导出补建、线上只读、跨用户/跨站 404 和云端无画布；未声称完成 Electrobun UI 或节点矩阵。
- [ ] **Step 4: 故障与恢复验收。** 本次仅实际上传连点、真实锁冲突取消、退出撤销后 no-proof 和主动登录刷新；断网、超时、进程重启、真实 15 分钟到期、下载中断续传、目录移动冲突、重名素材及未知任务恢复矩阵未执行，保持未完成。
- [x] **Step 5: 标记未验证边界。** 已在 README、交接契约、运行与架构文档记录真实付费生成、R2/AWS、生产 HTTPS、Windows/Intel、签名公证、Turnstile、真实迁移、自然并发和最终审查边界；构建通过未当成功能验收。
- [x] **Step 6a: 完整分支独立审查。** 用户最新指定的 gpt-6-astra 审查者完整读取 `f1c24ab..76f8d5d` 审查包全部 42,007 行；Critical 0、Important 11、Minor 0，两个 Task 2 parked 项关闭，初审时不建议合并。
- [x] **Step 6b: 集中修复与必要验证。** 在同一集中修复波次提交 `56ed7bd`、`6581cfc`、`f790bf7`、`17e4e18`，修复 11 项 Important 及复审发现的直接残留；受影响包聚焦检查通过，最终代码全仓 typecheck、build:server、build:desktop 和 diff check 均通过。未重复原完整真实主链路，未执行付费生成，新增竞态与平台矩阵仍按未验证边界披露。
- [x] **Step 6c: 针对性复审与交付。** 原审查者在同一 scoped review 过程中确认原 11 项及直接残留全部 Closed，最终没有剩余 Critical/Important/Minor；规格复核为 DONE_WITH_CONCERNS，四处文档/契约问题及轻量网页图片参考入口均已闭环。最终代码为 `fcdf642`，cloudWeb 类型检查和构建通过。不推送或合并，合并/推送仍需用户单独确认；未验证运行范围继续保持原披露。

## 验收与停止规则

- 如果实际 NewAPI 不允许当前登录用户创建/读取/撤销内部令牌，停止模型生成接入并报告具体上游权限，不能回退到手工 Key、管理 Key 或旧 TF-Router。
- 如果真实媒体协议与文档不符，只实现已证实能力，其余类型明确未开放；不得按模型名称猜测或静默降级产生不同费用。
- 如果用户选择方案 B，则 Task 1、3、4 的模型生成部分停止，先由主站实现登录 JWT 的媒体接口；不得在没有生成能力的情况下宣称全阶段完成。
- 合并或推送必须得到用户单独确认；旧文档 stash 和 `jarA.txt` 不属于本阶段，不读取、不恢复、不删除。
