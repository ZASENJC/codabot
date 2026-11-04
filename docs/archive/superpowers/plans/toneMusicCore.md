# tone-music 核心创作与任务 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 在现有画布、cloudWeb、持久任务和素材体系上接入 tone-music 的 15 类操作、完整结果与作品生命周期。

**Architecture:** `packages/music` 提供纯操作/草稿/能力契约，`packages/media` 与 NewAPI 适配器负责媒体映射，现有云任务负责幂等和恢复，Vue 节点与 cloudWeb 只通过公开接口调用。

**Tech Stack:** Bun、TypeScript、Vue、Express、Zod、SQLite、现有 NewAPI/S3/identity/media 模块。

**Spec:** `docs/archive/superpowers/specs/toneMusicIntegrationDesign.md`

## Global Constraints

- 新文件/文件夹使用小驼峰；服务端保持 Bun + TypeScript + ESM + Express，一个接口一个文件。
- 不新增测试模块、mock/fixture、测试依赖或自检入口；不执行真实付费生成；不新增 Git commit。
- 付费 POST 每个用户动作最多一次；未知结果只按原 taskId/requestId 查询。
- 模型请求只使用真实 `modelId`；不从名称推断能力，不恢复 `providerId` 或手工 Key。
- S3 只经 `createCloudObjects()`；身份按 `issuer + subject` 隔离；文件磁盘原语只经 `@coda/file`。
- 旧任务、工程、素材和草稿必须兼容读取，不能清库。

## Review Focus

- 同 requestId 不同请求体：必须 409，不能再次 POST（Task 3 的并发/重放手工 HTTP 验证）。
- 无 prompt 的纯音乐或分轨：必须按 op 校验，不被通用 prompt 规则误拒（Task 1 的逐 op 构建检查）。
- 多歌曲、文本、分轨：全部结果保留，旧媒体任务仍可读（Task 3 的结果兼容验证）。
- 作品来源跨站/过期：必须 404/409 且不上传、不生成（Task 4 的来源所有权验证）。
- 节点多结果：当前 AUDIO 输出必须指向用户选择，不能静默使用第一项（Task 5 的画布操作验证）。

---

### Task 1: 来源快照与音乐域操作核心

**Files:**
- Create: `packages/music/package.json`, `packages/music/tsconfig.json`, `packages/music/src/index.ts`
- Create: `packages/music/src/operations.ts`, `packages/music/src/types.ts`, `packages/music/src/validation.ts`, `packages/music/src/sourceManifest.json`
- Modify: `bun.lock`（仅由包管理器更新）

**Interfaces:**
- Produces: `musicOperations`, `stemNames`, `musicDraftSchema`, `musicModelCapabilitiesSchema`, `buildMusicInput()`。
- `buildMusicInput(draft: MusicDraft, model: MusicModelCapabilities): MusicInput` 返回含 `op` 与真实 `modelId` 的严格输入；不读取 UI、文件或身份。

- [ ] **Step 1: 冻结实际来源**
  - 在 `/Volumes/STU/Code/tone-music` 用 `git ls-files -co --exclude-standard` 枚举 tracked 与未忽略 untracked 文件，打包到 `/tmp/tone-music-source-20261028.tgz`；拒绝任何 `.env`、凭据、node_modules 或构建产物进入快照。
  - 在 `sourceManifest.json` 记录来源 HEAD、快照时间和实际复制文件的 SHA-256，不复制无关站壳。

- [ ] **Step 2: 建立严格公共类型**
  - 从源 `frontend/src/ops.rs` 移植 15 op、分类、字段和 98 个 stem 名称。核心形状：
```ts
export type MusicOperation = "generate" | "lyrics" | "boost_style" | "sounds" | "inspire" | "speech" | "cover" | "extend" | "replace_section" | "add_vocals" | "add_instrumental" | "mashup" | "vocal_separation" | "stem_separation" | "stem_extract";
export type MusicSource = { kind: "work"; taskId: string; clip: number } | { kind: "upload"; uploadId: string };
export type MusicDraft = {
  op: MusicOperation; modelId: string; mode?: "simple" | "custom";
  prompt?: string; title?: string; style?: string; lyrics?: string; fullLyrics?: string;
  instrumental?: boolean; negativeTags?: string; vocalGender?: "m" | "f";
  styleWeight?: number; weirdnessConstraint?: number; audioWeight?: number;
  duration?: number; variety?: 0 | 1 | 2 | 3 | 4; sources?: MusicSource[];
  continueAt?: number; infillStartS?: number; infillEndS?: number; stemName?: string;
  soundLoop?: boolean; soundTempo?: number; soundKey?: string; grabLyrics?: boolean;
  backgroundMusic?: boolean;
};
```
  - 不允许索引签名留在最终请求 schema；草稿仅用于迁移阶段的字段收集，最终输入必须 strict。

- [ ] **Step 3: 移植参数构建与目录裁剪**
  - `buildMusicInput()` 按操作和模型 `supportedParams` 白名单生成请求，校验必填、长度、数值、来源数量、`customOnly`、`instrumentalOnly`、时长与模型家族。
  - 版本无关 op 不在 `input` 内伪造 model/version，但顶层真实 `modelId` 始终保留。
  - 手工 audioUrl/audioUrls 永远拒绝，不能从旧草稿恢复。

- [ ] **Step 4: 验证核心**
  - 运行 `bun run --cwd packages/music typecheck`。
  - 用 `bun -e` 调用公开导出，逐一构建 15 op 的合法/非法输入；检查 pure instrumental 无 prompt 可通过、mashup 非 2 来源必拒、stem 非注册名必拒、hidden 字段不进入结果。此命令只执行公开业务 API，不创建检查文件。

### Task 2: 模型目录与 NewAPI 音乐协议

**Files:**
- Modify: `packages/media/src/types.ts`, `packages/media/src/validation.ts`, `packages/media/src/generation.ts`, `packages/media/src/client.ts`
- Modify: `packages/providers/types.d.ts`, `packages/providers/src/media/newApi.ts`
- Modify: `apps/lite/server/src/utils/cloud/modelCatalog.ts`
- Modify: `docs/newApiIntegration.md`

**Interfaces:**
- Consumes: Task 1 的 `MusicInput` 与模型能力。
- Produces: `MusicGenerationRequest`、`MusicTaskPayload`、`NewApiMediaProvider.generateMusic()`、`recoverMusic()`。

- [ ] **Step 1: 建立音乐专用请求/结果分支**
  - 保留旧 `MediaGenerationRequest` 调用兼容；新增判别分支，不让旧语音接收音乐字段。
```ts
export type MusicTaskPayload = { kind: "media"; assets: GeneratedMedia[] } | { kind: "text"; operation: "lyrics" | "boost_style"; text: string };
export type GeneratedMusicAsset = GeneratedMedia & { music?: { songId?: string; title?: string; lyrics?: string; tags?: string; duration?: number; upstreamTaskId?: string; clip?: number; stemName?: string } };
```

- [ ] **Step 2: 扩展目录**
  - 在 audio 模型声明中加入 `music` 能力对象；只有部署声明与权益交集才可下发。
  - `toMediaModel()` 原样传递已校验能力；空能力不默认开启 15 op。

- [ ] **Step 3: 扩展协议**
  - `generateMusic()` 映射真实 `modelId`、op、参数与来源，提交时带 `Idempotency-Key`。
  - 支持 task/request 查询、文本与全部 artifacts；结果 URL 继续使用现有限制，不能转发授权头到存储。
  - `openaiSpeech`、图片、视频路径不变。

- [ ] **Step 4: 验证**
  - 运行相关包 typecheck；用公开协议校验函数检查 15 op 请求体。
  - 不调用真实付费端点；在文档中明确哪些响应形状来自 tone-music 合同、哪些尚未真实成功验证。

### Task 3: 持久任务、幂等与完整结果

**Files:**
- Modify: `apps/lite/server/src/utils/cloud/tasks.ts`, `apps/lite/server/src/utils/cloud/media.ts`, `apps/lite/server/src/utils/cloud/types.ts`, `apps/lite/server/src/utils/cloud/database.ts`
- Modify: `apps/desktop/server/src/routes/cloud/tasks/*.ts`, `apps/desktop/server/src/routes/ai/media/**/*.ts`
- Modify: `packages/media/src/client.ts`

**Interfaces:**
- Consumes: Task 2 的生成与恢复方法。
- Produces: 音乐任务提交/状态/取消/只查恢复，以及判别结果载荷。

- [ ] **Step 1: 持久化提交边界**
  - 在首次 POST 前保存 requestId/hash/queued；向 provider 传同一 requestId 作为幂等键。
  - 同键同体返回原任务，同键异体 409；启动时 running 只转 unknown，不重发。

- [ ] **Step 2: 恢复与结果**
  - 有 upstreamTaskId 时按 taskId 查询；无 upstreamTaskId 时仅按原 requestId 查询支持的恢复端点。
  - 保存全部媒体/文本结果和音乐元数据；旧结果 shape 显式适配。
  - 明确 4xx 拒绝、审核终态、结果缺失与 unknown 分开。

- [ ] **Step 3: 验证**
  - 先 `bun run routes`，再执行 server/media/providers typecheck。
  - 用实际本地 HTTP 重放同键同体/异体、取消、重启恢复和旧任务读取；检查日志/请求计数不出现第二次付费 POST，不创建 mock 文件。

### Task 4: 私有来源上传与作品引用

**Files:**
- Create: `apps/desktop/server/src/utils/music/sources.ts`, `apps/desktop/server/src/utils/music/sourceUploads.ts`
- Create: `apps/desktop/server/src/routes/cloud/music/uploads/index.ts`, `apps/desktop/server/src/routes/cloud/music/uploads/[id]/index.ts`, `apps/desktop/server/src/routes/cloud/music/uploads/[id]/content.ts`（最终路径以路由生成约定为准）
- Modify: `apps/lite/server/src/utils/cloud/database.ts`, `apps/lite/server/src/utils/cloud/media.ts`, `apps/desktop/server/src/utils.ts`

**Interfaces:**
- Produces: `ensureMusicSource()`、`createSourceUpload()`、`recoverSourceUpload()`、`removeSourceUpload()`。
- 上传记录关联 user/issuer/project/asset/request/upload/digest/state/expiry。

- [ ] **Step 1: 实现追加式持久记录和上传状态机**
  - 分离上传/生成 UUID；声明与实际字节、SHA-256、MIME、时长、配额、并发均校验。
  - 未知状态只按原 ID 查询；上传不创建生成任务。

- [ ] **Step 2: 接入任务来源**
  - 作品引用验证用户/站点/clip/有效期；素材引用先经宿主授权读取，再转换为受支持的上传来源。
  - 禁止跨站、跨用户、手工 URL 和混用来源；失效时阻止，不静默替换。

- [ ] **Step 3: 验证**
  - `bun run routes`、server typecheck、真实本地上传/查询/删除 HTTP；检查重复请求不重复占用配额或触发付费 POST。

### Task 5: 完整画布音乐节点与 Agent 工具

**Files:**
- Modify: `packages/nodes/audioGenerationNode/src/index.vue`, `packages/nodes/audioGenerationNode/src/audioSettings.ts`, `packages/nodes/audioGenerationNode/readme.md`
- Create: `packages/nodes/audioGenerationNode/src/components/musicComposer.vue`, `packages/nodes/audioGenerationNode/src/components/musicResults.vue`
- Modify: `packages/tools/mediaGeneration/src/index.ts`, `packages/tools/mediaGeneration/src/runtime.ts`

**Interfaces:**
- Consumes: 公开音乐目录、任务客户端、来源接口。
- Produces: 15 op 创作界面、多结果选择、文本输出和 Agent 工具。

- [ ] **Step 1: 建立按能力驱动的创作表单**
  - 功能/模型/来源/参数均来自目录；模型变化只保留可用草稿，提交前再次裁剪。
  - 支持 generate/sounds/inspire/speech、lyrics/boost_style、全部 remix/stem。

- [ ] **Step 2: 接入任务与结果**
  - 全部歌曲/分轨展示并选择；AUDIO 输出跟随选择，文本 op 提供 STRING 输出。
  - 原任务查询、停止跟踪、失败详情和恢复均只查不重发。

- [ ] **Step 3: Agent 与验证**
  - Agent 只能使用当前目录允许的 op/model/字段；不能绕过来源和 prompt 规则。
  - 执行插件 typecheck/build 和真实画布逐项操作，验证保存/刷新后草稿与结果选择一致。

### Task 6: cloudWeb 任务与作品闭环

**Files:**
- Modify: `apps/lite/web/src/mediaPanel.vue`, `apps/lite/web/src/tasksPanel.vue`, `apps/lite/web/src/assetsPanel.vue`, `apps/lite/web/src/api.ts`
- Create: `apps/lite/web/src/musicComposer.vue`, `apps/lite/web/src/musicLibrary.vue`, `apps/lite/web/src/musicStorage.ts`

**Interfaces:**
- Consumes: 与节点相同的公开核心和 HTTP 契约。
- Produces: cloudWeb 创作、任务、作品、本机保存和再利用。

- [ ] **Step 1: 复用音乐核心**
  - 不复制 op 校验；按工程只读/权益/目录渲染。
  - 作品支持多结果、搜索、筛选、文件夹、详情和来源复用。

- [ ] **Step 2: 本机保存与身份隔离**
  - IndexedDB 音频与元数据原子保存，按 issuer/user/project 分区；不重置旧数据。
  - 删除视图不删除幂等收据；多标签页用 Web Locks 和修订协调。

- [ ] **Step 3: 验证与文档**
  - 执行 cloudWeb build，实际浏览器验证刷新恢复、离线保存、删除、跨身份和窄屏/键盘。
  - 更新 `docs/moduleBoundaries.md`、`docs/cloudRuntime.md` 与包说明；运行最终 `bun run typecheck`、`bun run build`、`bun run build:desktop`。
