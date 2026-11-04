# tone-music 歌词与外部来源 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 完整接入司凤化、中文/日文歌词处理、网易云取词和B站无损取音频，并保持草稿、上传与付费任务边界。

**Architecture:** 歌词和模板在 `packages/music` 本地执行；第三方访问集中在 Express 的受限适配器；提取音频复用核心计划的上传状态机，不直接创建音乐任务。

**Tech Stack:** TypeScript、Vue、Bun、Express、Zod、现有 Web Locks/fetch/identity/cloud assets。

**Spec:** `docs/archive/superpowers/specs/toneMusicIntegrationDesign.md`

## Global Constraints

- 不调用写词模型，不因取词/取音自动发起付费任务，不新增手工音频 URL。
- 默认关闭第三方功能；浏览器不直连第三方，不记录上游正文或密钥。
- 新文件小驼峰；不新增测试模块/mock/fixture；不执行真实付费生成；不新增 Git commit。
- 歌词词典和第三方资源保留许可；旧宿主数据不能清空。

## Review Focus

- 重复失焦/切换模式：不能重复同音替换或叠加段落标签（Task 1 的公开 API 场景验证）。
- 用户手改/切换账号后的迟到取词响应：必须丢弃，不覆盖草稿（Task 3 的浏览器验证）。
- 日文词典未加载：依赖罗马音的提交必须阻止（Task 1 的资源状态验证）。
- 恶意短链/CDN/Range 响应：必须拒绝，不能 SSRF 或无限下载（Task 4 的实际 HTTP 验证）。
- 上传 processing/failed：不得自动设为当前来源或触发创作（Task 4 的联合状态验证）。

---

### Task 1: 歌词处理与司凤核心

**Files:**
- Create: `packages/music/src/lyrics/index.ts`, `packages/music/src/lyrics/format.ts`, `packages/music/src/lyrics/homophone.ts`, `packages/music/src/lyrics/japanese.ts`, `packages/music/src/lyrics/sifeng.ts`
- Create: `packages/music/assets/lyrics/*`（仅实际源资源与 NOTICE）
- Modify: `packages/music/src/index.ts`, `packages/music/src/types.ts`

**Interfaces:**
- Produces: `formatLyrics()`, `prepareLyrics()`, `applySifengTemplate()`, `ensureJapaneseDictionary()`, `containsJapanese()`, `sifengStylePresets`。
- `prepareLyrics(raw, { mode, dictionary? })` 不访问网络；资源加载由 `ensureJapaneseDictionary(fetcher?)` 显式完成。

- [ ] **Step 1: 移植纯歌词管线**
  - 从源 `frontend/src/lyrics/` 移植格式、同音、拼音、日文罗马音和四档模板。
  - 保留原词/结果语义、显式模式选择、日文默认规则和词典型阻塞。

- [ ] **Step 2: 保留资源与许可**
  - 复制实际中文表、`ja-readings-v1.txt`、`ja-costs-v1.bin` 及 NOTICE；按需加载，不进入首屏。
  - 不复制 `.env`、测试快照或无关资源。

- [ ] **Step 3: 验证公开 API**
  - 运行包 typecheck。
  - 用 `bun -e` 检查署名/LRC 清理、三种模式、重复处理、手改结果、日文词典就绪/未就绪、5000 字上限不截断。

### Task 2: 司凤化创作界面与模型配对

**Files:**
- Create: `packages/nodes/audioGenerationNode/src/components/sifengPanel.vue`, `packages/nodes/audioGenerationNode/src/sifengDraft.ts`
- Modify: `packages/nodes/audioGenerationNode/src/components/musicComposer.vue`, `packages/nodes/audioGenerationNode/src/index.vue`
- Modify: `apps/lite/web/src/musicComposer.vue`

**Interfaces:**
- Consumes: Task 1 歌词 API 和核心计划的模型 `modelFamily`/来源能力。
- Produces: 同一司凤草稿状态与 generate/cover 提交衔接。

- [ ] **Step 1: 接入模板状态**
  - 四档风格、示例、三档处理、权重和 variety；关闭恢复原词，手改结果不被重写。
  - 无来源 generate、有来源 cover，仅同模型家族；纯音乐模型不提供司凤。

- [ ] **Step 2: 验证**
  - 插件/cloudWeb build；真实界面验证模型切换、来源变化、刷新草稿和提交体与歌词框一致。

### Task 3: 网易云搜索与取词

**Files:**
- Create: `apps/desktop/server/src/utils/music/netease.ts`, `apps/desktop/server/src/routes/ai/music/search.ts`, `apps/desktop/server/src/routes/ai/music/prepare.ts`
- Create: `packages/nodes/audioGenerationNode/src/components/neteaseDialog.vue`
- Modify: `apps/lite/web/src/musicComposer.vue`, `apps/desktop/server/src/utils.ts`, `docs/newApiIntegration.md`

**Interfaces:**
- Produces: `searchNeteaseLyrics()`、`prepareNeteaseLyrics()` 与同源 GET/POST 接口。
- 前端只接收歌曲和歌词文本，不接收第三方媒体地址。

- [ ] **Step 1: 服务端固定适配**
  - 只允许配置的 HTTPS 基址与固定路径，限制 80 字关键词、数字 ID、20 条、1 MiB、100000 字符、10/15 秒、禁止 redirect。
  - 默认关闭；身份、Origin、用户一致性和配置在服务端再次检查。

- [ ] **Step 2: 搜索、预览与确认导入**
  - 使用可访问弹窗；保留搜索状态和四字段回退。
  - 旧搜索/取词/账号/草稿响应全部失效；已有歌词需确认，超长不覆盖。

- [ ] **Step 3: 验证**
  - `bun run routes`、typecheck/build；实际 HTTP 和浏览器验证空搜索、无歌词、超时、超长、迟到响应和零付费调用。

### Task 4: B站识别、无损提取与上传衔接

**Files:**
- Create: `apps/desktop/server/src/utils/music/bilibili.ts`, `apps/desktop/server/src/utils/music/bilibiliMp4.ts`, `apps/desktop/server/src/utils/music/outbound.ts`
- Create: `apps/desktop/server/src/routes/ai/music/bilibili/resolve.ts`, `apps/desktop/server/src/routes/ai/music/bilibili/audio.ts`
- Create: `packages/nodes/audioGenerationNode/src/components/bilibiliDialog.vue`
- Modify: `apps/lite/web/src/musicComposer.vue`, `apps/desktop/server/src/utils.ts`, `docs/development.md`

**Interfaces:**
- Produces: `resolveBilibiliVideo()`、`readBilibiliAudio()`、`remuxFragmentedAacToM4a()`。
- 输出仅 M4A 字节/准确长度或本地中性错误；之后调用核心计划的上传接口。

- [ ] **Step 1: 实现受限解析与下载**
  - 仅 BV/av、标准视频页和一次严格 b23.tv 跳转；只调用固定公开 API。
  - CDN/HTTPS/443/DNS/Range/大小/时长/速率/并发全部限制；不读视频网页、不使用 Cookie/yt-dlp/外部进程。

- [ ] **Step 2: 移植 MP4 无损重封装**
  - 用 Bun/TypeScript 纯函数处理单一未加密 AAC，校验样本范围、单调时序和数量；拒绝加密和不支持编辑。
  - 保留 AAC 样本，输出普通 M4A，不做转码。

- [ ] **Step 3: 接入上传而非创作**
  - 一次操作依次识别、提取、上传；已有来源先确认，只有 ready 且上下文一致才合并。
  - processing/failed 留上传记录；迟到结果不覆盖新来源，不改歌词，不自动生成。

- [ ] **Step 4: 验证与文档**
  - `bun run routes`、typecheck/build；用实际本地 HTTP 检查恶意链接、非法 CDN、错误 Range、超限和取消。
  - 不连接正式账号或付费生成；文档如实标记真实公开B站/网易云的验证范围。
