# 词元树（AITREEZ）文本、视频与音频链路对接实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans (or superpowers:subagent-driven-development). Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 桌面端的文本 / Agent、视频插件、音频插件三条链路，都能对真实 `https://aitreez.com` 发出请求，并被受理到「额度不足」这一步。全程不产生任何付费调用。

**Spec:** `docs/archive/superpowers/specs/aitreezIntegration.md`（必读，尤其是第 3 节「受理」的定义），另见 `docs/newApiIntegration.md`、`docs/cloudRuntime.md` 和根目录 `AGENTS.md`。

**Tech Stack:** Bun 1.3.14、TypeScript、Express 5、Zod、Vue 3、NewAPI v4.0.49。

## 全局约束（每一步都适用）

- **禁止任何真实付费调用。** 验收账号额度必须为 1。任何请求一旦返回 2xx 并开始生成，立即停止，并向用户报告。
- 保留 `packages/identity/src/newApi.ts` 中的 `loginWithAccessToken`，不删除。Turnstile 已由用户配置完毕，不改动。
- 不新增依赖、测试文件、mock 或自检脚本，不在 package scripts 里加检查入口。探测请求只在终端里用 `curl` 临时执行，不写入仓库。
- 内部 `sk-` 和用户自建的探测令牌不得进入仓库、文档、日志或回复正文；在回复中引用时一律打码。
- 文件和标识符使用小驼峰；修复要落在公共函数里，不在各调用方分别打补丁。
- git 提交、建分支属于需要用户同意的操作，先问再做。

## 现有环境（2026-10-27 只读确认，开工前复核）

| 进程 | 端口 | 关键配置 |
| --- | --- | --- |
| cloud 服务（`bun --watch`） | 3200 | `CODA_SERVER_MODE=cloud`、`CODA_DATA_DIR=/tmp/coda-cloud-live`、`CODA_SITE_A_ORIGIN=https://aitreez.com`、`CODA_SITE_B_ORIGIN=http://127.0.0.1:33041`（本地 NewAPI 镜像）、`CODA_CLOUD_TEXT_ENABLED=1`、`CODA_CLOUD_GENERATION_ENABLED=1`、`CODA_CLOUD_DOWNLOAD_ORIGINS=https://aitreez.com`、`CODA_S3_ENDPOINT=http://127.0.0.1:19300` |
| 桌面 local 服务 | 3201 | `CODA_SERVER_MODE=local`、`CODA_DESKTOP_ACCOUNT_ORIGIN=http://127.0.0.1:5174` |
| web（Vite） | 5173 | 完整画布 |
| cloudWeb（Vite） | 5174 | 代理到 3200 |

- 日志位置：`/private/tmp/coda-cloud-server.log`、`/private/tmp/coda-local-server.log`。
- 测试工作区：`/Volumes/STU/Code/TEST`，已有 `.coda.json`，绑定 siteA 的用户 `sam`。
- 查数据库（只读）：`sqlite3 -readonly /tmp/coda-cloud-live/cloud/state.sqlite "select state,count(*) from aiRequests group by 1"`，`tasks` 表查法相同。
- 本机桌面代理请求需要带三个请求头：`x-coda-desktop: 1`、`x-coda-workspace: 1`、`Origin: http://127.0.0.1:3201`。示例：`GET http://127.0.0.1:3201/api/ai/models?siteId=siteA`。
- 工作区当前有约 582 个未提交改动（全仓 Toonflow→Coda Bot 改名，加上一批 AITREEZ 适配）。是否先拆分提交、是否新建分支，开工前询问用户。

---

### Task 0：准备测试账号与探测令牌（需要用户操作）

- [ ] **Step 1**：请用户在 aitreez 后台完成以下设置，完成后告知账号名：
  - 新建测试账号，例如 `coda-probe`；
  - 把额度设为 **1**；
  - 所属分组能使用一个文本分组（例如「国模特价」或「公益分组」）、「视频分组」和「音乐分组」。
- [ ] **Step 2**：请用户以该测试账号登录 aitreez，在「令牌」页新建一个探测令牌：
  - 额度上限 1，有效期 1 天；
  - 不限制模型，或只限制为 Task 2 列出的候选模型。

  请用户只在本机终端里设置环境变量 `AITREEZ_PROBE_KEY`，不要把令牌贴进对话。
- [ ] **Step 3**：向用户索取以下模型在 aitreez 后台对应的**渠道类型和上游接口说明**，这是判断协议最快的依据：
  - `grok-imagine-video`、`grok-imagine-video-1.5`、`grok-imagine-video-1.5-lite`；
  - `music-speech-2`、`music-v6-generate-2`、`music-lyrics-2`。

### Task 1：修正 Agent 工具校验

**Files:** `apps/desktop/server/src/utils/ai/index.ts`（`aiContextSchema`，约第 90–99 行）

- [ ] **Step 1**：`tools[].name` 的正则改为 `/^[a-zA-Z0-9_-]{1,64}$/`，`.max(32)` 改为 `.max(128)`。保留去重、`parameters` 结构与 100 KB 校验。
- [ ] **Step 2**：用 Grep 查找 `aiContextSchema` 的所有使用方（目前有 `apps/desktop/server/src/routes/ai/generate.ts` 和 `apps/lite/server/src/utils/cloud/ai.ts`），确认没有别处另有一套工具名规则。
- [ ] **Step 3**：在仓库根目录执行 `bun run typecheck`，必须通过。
- [ ] **Step 4**：`bun --watch` 会自动重启 3200 和 3201。在桌面画布对一个文本模型发起 Agent 对话（这时仍在用 `sam`），确认 `/private/tmp/coda-cloud-server.log` 不再出现 `context.tools` 校验错误。**注意**：`sam` 有真实额度，这一步只能确认请求通过了本地校验，看到错误消失后立即在界面上中止生成。更稳妥的做法是先切换到测试账号（见 Task 6 Step 1）再做这一步。

### Task 2：免费探测视频与音频的真实接口格式

只在终端临时执行，命令和输出都不写入仓库。每条命令都必须用测试账号的 `AITREEZ_PROBE_KEY`。

- [ ] **Step 1**：用一个文本模型做基线，确认「额度不足」的响应长什么样：
  ```sh
  curl -sS -m 30 https://aitreez.com/v1/chat/completions \
    -H "Authorization: Bearer $AITREEZ_PROBE_KEY" -H "Content-Type: application/json" \
    -d '{"model":"glm-5.3-flash","messages":[{"role":"user","content":"hi"}],"max_tokens":1}' -w '\nHTTP %{http_code}\n'
  ```
  记下 HTTP 状态和错误类型。后续凡是出现同类响应，都判定为「受理」。如果这里返回 2xx 并带有生成内容，**立即停止**：说明额度没有设对，回到 Task 0。
- [ ] **Step 2**：视频。对 `grok-imagine-video-1.5-lite` 依次探测：
  - `POST /v1/video/generations`，body `{"model":…,"prompt":"a cat","duration":5}`；
  - `POST /v1/chat/completions`，body `{"model":…,"messages":[{"role":"user","content":"a cat"}]}`；
  - `POST /v1/responses`，body `{"model":…,"input":"a cat"}`。

  记录每种格式的 HTTP 状态和错误类型。
- [ ] **Step 3**：音频。对 `music-speech-2`（如有需要，再加 `music-v6-generate-2`）依次探测：
  - `POST /v1/audio/speech`，body `{"model":…,"input":"你好","response_format":"mp3"}`；
  - `POST /v1/chat/completions`（同 Step 2）。
- [ ] **Step 4**：结合 Task 0 Step 3 的渠道资料，给每个模型定下「唯一被受理的格式」，并整理一份结论表：模型、接口、请求字段、依据（探测结果和渠道资料）。结论表写入 `docs/newApiIntegration.md` 新增的 AITREEZ 小节，不包含令牌。
- [ ] **Step 5**：若某个模型的所有格式都未被受理（例如提示无可用渠道），就把它从目录中排除，并在报告中写明原因。

### Task 3：区分上游明确拒绝与结果未知

**Files:** `apps/desktop/server/src/utils/ai/index.ts`（`streamAi`）、`apps/lite/server/src/utils/cloud/ai.ts`、`packages/providers/src/media/newApi.ts`（`send` / `failure`）、`apps/lite/server/src/utils/cloud/tasks.ts`

- [ ] **Step 1**：读懂现有状态机：
  - 文本：`dispatched` 标志在 `ai.ts` 约第 99–180 行；
  - 媒体：`dispatched`、`upstreamTerminal`、`nextState` 在 `tasks.ts` 约第 158–290 行。
- [ ] **Step 2**：媒体部分。在 `send()` 对非 2xx 响应抛出 failure 时补充标记 `upstreamRejected: true`，**仅限** 4xx 且不是 429 的情况；同时读取上游错误体，提取一段非敏感的拒绝原因摘要（取 `error.message` 或 `message` 的前 200 字，去掉任何疑似令牌的内容）。现在的写法是直接 `body.cancel()`，要改为先有界读取，再取消。`tasks.ts` 计算 `nextState` 时，若带有 `upstreamRejected` 且属于提交阶段（`generateVideo` / `generateAudio` 的首个 POST），记为 `failed`，并把原因写入密封数据的 `result`。视频轮询阶段的 4xx 维持现有规则不变。
- [ ] **Step 3**：文本部分。在 `streamAi` 链路上，上游以 4xx（非 429）结束、且尚未产生任何文本或工具调用增量时，让 `ai.ts` 记为 `failed`，不记为 `unknown`。原因摘要的处理方式同 Step 2，SSE 的 error 事件中携带可读原因。先查清 `@earendil-works/pi-ai` 的错误事件里能拿到哪些字段（HTTP 状态和响应体），只使用确实存在的字段，**不要**解析错误文案去猜状态码。
- [ ] **Step 4**：两种情况下内部令牌的撤销流程都不变，确认 `failed` 路径同样会走撤销。
- [ ] **Step 5**：执行 `bun run typecheck`。

### Task 4：媒体协议适配（依据 Task 2 的结论）

**Files:** `packages/providers/src/media/newApi.ts`、`packages/media/src/types.ts`、`apps/lite/server/src/utils/cloud/modelCatalog.ts`，必要时还有 `packages/nodes/videoGenerationNode/src`、`packages/nodes/audioGenerationNode/src`

- [ ] **Step 1**：若现有 `newApiVideoAsync` / `openaiSpeech` 已被受理，跳过 Step 2 和 Step 3。
- [ ] **Step 2**：否则只新增被证明需要的协议值（小驼峰命名，例如 `openaiChatMedia`），并同步修改以下位置：
  - `packages/media/src/types.ts` 的 `protocol` 联合类型；
  - `packages/providers/src/media/newApi.ts` 第 7 行的类型、第 46 行的 `protocols` 校验表、对应的 `generateVideo` / `generateAudio` 分支；
  - `modelCatalog.ts` 的 `modelSchema` 判别联合。
- [ ] **Step 3**：请求体只放 Task 2 证明会被接受的字段。成功结果的解析只实现渠道资料能证明的字段：
  - 视频结果的下载地址仍须经过 `resultUrl()`，受 `CODA_CLOUD_DOWNLOAD_ORIGINS` 约束；
  - 音频结果仍需经过 MIME 与大小校验。

  无法用真实成功响应验证的部分，用 `ACT:` 注释写明「成功结果解析未经真实响应验证」和后续升级方式。
- [ ] **Step 4**：用 Grep 搜索 `newApiVideoAsync` 和 `openaiSpeech` 的全部引用（包括 `apps/lite/web`、`packages/nodeScaffold`、`packages/nodeShared`），确认新协议不会让现有界面判断失效。
- [ ] **Step 5**：插件节点只在参数集合确实变化时修改。修改后执行 `bun run dev:plugins`，把产物同步到 `data/nodes/`。
- [ ] **Step 6**：执行 `bun run typecheck`。

### Task 5：模型目录与错误可读性

**Files:** `apps/lite/server/src/utils/cloud/modelCatalog.ts`、`apps/desktop/server/src/utils/desktop/ai.ts`、媒体任务状态的展示位置（视频、音频插件节点，以及 `packages/nodeScaffold/src/nodeAi.ts`）

- [ ] **Step 1**：`defaultSiteAVideoIds` 和音频默认项只保留 Task 2 确认受理的模型。
  - 视频的 `modes`、`durationResolutionMap`、`audio`，以及音频的 `voices`，只写有依据的值，其余省略。
  - 每个默认值旁边的注释写依据，例如「渠道资料」或「2026-10-27 受理探测」。
  - 图片、文本目录不动。
- [ ] **Step 2**：`fetchDesktopAi` 在 4xx 时把服务端返回的 `data` 校验明细（字符串数组）拼进错误文案，最多取前 3 条。
- [ ] **Step 3**：确认媒体任务 `failed` 时，桌面节点能显示 Task 3 写入的拒绝原因。按现有的 `/api/ai/media/tasks/status` 返回结构，在最少的地方接入，不新增接口。
- [ ] **Step 4**：执行 `bun run typecheck`。

### Task 6：受理验收（真实 aitreez，零费用）

- [ ] **Step 1**：桌面退出 `sam`，改用测试账号登录 siteA：设置 → 账号 → 登录，在 5174 页面完成 Turnstile 并确认设备。
- [ ] **Step 2**：在测试工作区新建或打开工程，然后：
  - **Agent 文本**：选 Task 2 Step 1 用过的文本模型，发一句话。预期：界面显示上游拒绝（额度不足），`aiRequests` 新增一条 `failed` 记录。
  - **视频插件**：添加视频生成节点，选一个已确认的视频模型，以纯文本模式提交。预期：节点显示额度不足，`tasks` 新增一条 `failed` 记录。
  - **音频插件**：添加音频生成节点，选一个已确认的音频模型提交。预期：同视频。
- [ ] **Step 3**：如实记录每条链路的现象。若出现参数错误或无可用渠道，回到 Task 2 / Task 4 修正，**不算通过**。
- [ ] **Step 4**：在 aitreez 测试账号的令牌页（或经 `GET /api/token/search?keyword=coda-`）确认没有残留的 `coda-*` 内部令牌；若有残留，如实列出。
- [ ] **Step 5**：回归检查：cloudWeb（5174）以测试账号分别提交文本、视频、音频，不出现新的本地校验错误（预期同样是额度不足）。图片链路不做功能验收，但其代码编译和类型必须通过。
- [ ] **Step 6**：验收结束后提醒用户：删除或停用 Task 0 的探测令牌；如有需要，删除测试账号，或继续保持其额度为 1。

### Task 7：构建与文档

- [ ] **Step 1**：执行 `bun run typecheck`、`bun run build:server`（它会构建 `build/web` 和 `build/cloudWeb`），两者都必须通过。插件改过的话，再执行 `bun run build:nodes`。
- [ ] **Step 2**：更新 `docs/newApiIntegration.md`：
  - 5.1 节写明新协议（如有）；
  - 5.3 节写明上游明确拒绝的判定规则；
  - 新增「词元树受理验证（2026-10-xx）」记录，区分「已验证到受理」和「未验证（成功结果解析、真实生成、计费）」。
- [ ] **Step 3**：更新 `docs/cloudRuntime.md` 的「持久任务与恢复」和「文本会话」段落中关于 `unknown` / `failed` 的描述，内容与 Task 3 保持一致。
- [ ] **Step 4**：若改动涉及 `AGENTS.md` 中已记录的内容，同步更新 `AGENTS.md`。
- [ ] **Step 5**：最终报告按 spec 第 6 节的完成标准逐条给出证据，包括日志片段、数据库计数和界面现象，令牌一律打码。

## 风险与应对

| 风险 | 应对 |
| --- | --- |
| 测试账号额度不是 1，导致真实生成 | Task 2 Step 1 用基线请求先确认；一旦出现 2xx 生成内容就停止并报告 |
| NewAPI 在请求解析之前就预扣额度，导致格式错误也返回额度不足，探测失去区分度 | 对比「故意写错的 body」与「候选 body」的响应；如果两者相同，说明探测无效，改为完全依靠渠道资料，并在报告中降级说明 |
| 内部令牌的 `remain_quota` 取自用户额度（1），签发时被拒 | 这本身就是受理前的拒绝，需在报告中说明；如果签发直接失败（`remain_quota ≤ 0` 会被本服务拒绝），请用户把额度设为 1 而不是 0 |
| 媒体结果的解析无法验证 | 用 `ACT:` 注释写明，并在文档中列为未验证；不要声称可用 |
