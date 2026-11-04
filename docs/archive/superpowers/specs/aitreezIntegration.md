# 词元树（AITREEZ）文本、视频与音频链路对接设计

> 状态：已与用户确认范围，待执行。实施计划见 `docs/archive/superpowers/plans/aitreezIntegration.md`。
> 编写日期：2026-10-27。

## 1. 背景与问题

Coda Bot 的 cloud 服务已接入 siteA = `https://aitreez.com`（NewAPI v4.0.49，系统名「词元树」）。桌面账号登录、设备授权、模型目录读取均正常，但**没有任何一次模型调用被受理过**：cloud 数据库中 `aiRequests`、`tasks` 均为 0 条。

只读排查已确认或推断出的原因：

1. **文本 / Agent 请求被本服务的入参校验拦截（已确认）**。`/tmp/coda-cloud-server.log` 记录了：
   ```
   Field context.tools.28.name Invalid string: must match pattern /^[a-z][a-zA-Z0-9]{0,63}$/
   Field context.tools.29.name ...
   Field context.tools Too big: expected array to have <=32 items
   ```
   问题位于 `apps/desktop/server/src/utils/ai/index.ts` 的 `aiContextSchema`（第 90–99 行）：
   - 工具名正则不接受下划线，而内置工具 `web_search`、`web_fetch` 带下划线；
   - 工具数上限为 32，桌面 Agent 实际一次携带超过 32 个工具。

   OpenAI 兼容接口的函数名规则是 `^[a-zA-Z0-9_-]{1,64}$`，工具数上限为 128。被拦截后请求根本没有发往上游。
2. **视频、音频协议很可能与 aitreez 不匹配（推断，待核实）**。本服务的媒体适配器 `packages/providers/src/media/newApi.ts` 只实现了三种协议：
   - 视频 `newApiVideoAsync` → `POST /v1/video/generations`（再按任务轮询）；
   - 音频 `openaiSpeech` → `POST /v1/audio/speech`；
   - 图片 `openaiImages` → `POST /v1/images/generations`。

   而 aitreez 公开的 `/api/pricing` 显示：
   - `grok-imagine-video`、`grok-imagine-video-1.5`、`grok-imagine-video-1.5-lite` 属于「视频分组」，端点类型为 `openai` 与 `openai-response`，分别对应 `/v1/chat/completions` 和 `/v1/responses`；
   - `music-*`（含 `music-speech-2`）属于「音乐分组」，端点类型仅 `openai`，对应 `/v1/chat/completions`；
   - 没有任何模型声明视频任务接口或语音合成接口。
3. **默认模型目录按名字批量硬编码**。`apps/lite/server/src/utils/cloud/modelCatalog.ts` 给所有视频模型写了同一套模式、时长和分辨率，音频只写了 `music-speech-2` 一个，均未经 aitreez 核实，违反了「不从模型名推断能力」的约定（`docs/newApiIntegration.md` 5.1 节）。
4. **上游的明确拒绝被记录成「结果待确认」**。文本（`apps/lite/server/src/utils/cloud/ai.ts`）和媒体任务（`apps/lite/server/src/utils/cloud/tasks.ts`）都是一旦发起上游请求就置 `dispatched = true`。之后即使 aitreez 在受理前就明确返回 4xx，本地状态也是 `unknown`，界面无法区分「被拒绝」与「结果不明」。
5. **错误原因没有透传到界面**。桌面端 `fetchDesktopAi` 只取 `result.message`，参数错误时界面只看到 `Parameter error`。

## 2. 目标与范围

**目标**：桌面端的三条模型链路都能把请求正确送到 aitreez，并被 aitreez 受理：

- **文本**：Agent 对话，含工具调用；
- **视频插件**：`packages/nodes/videoGenerationNode`；
- **音频插件**：`packages/nodes/audioGenerationNode`。

**范围内**：

- 修正 Agent 工具校验；
- 用免费方法核实 aitreez 视频、音频模型的真实接口格式，据此调整媒体适配器和模型目录；
- 把上游明确拒绝与结果未知区分开；
- 让拒绝原因可读；
- 同步更新相关文档。

**范围外**：

- 任何真实付费调用（用户明确不授权）；
- 图片链路：保持现状，只在其使用的公共代码被修改时确保不回归；
- siteB、Windows/Intel、R2、安装包；
- cloudWeb 新功能。cloudWeb 与桌面共用同一服务端链路，只要求不回归。

**已定事项**：

- aitreez 的 Turnstile 已由用户配置完毕。
- **保留**现有的访问令牌登录兜底（`packages/identity/src/newApi.ts` 中的 `loginWithAccessToken`），不清除。
- aitreez 后台由用户方控制，渠道配置可以向用户询问。

## 3. 「受理」的定义与免费验收方法

验收用一个专门的测试账号，**额度设为 1（NewAPI 最小单位）**，可用分组包含一个文本分组、「视频分组」和「音乐分组」。

NewAPI 处理转发请求的顺序是：

1. 令牌鉴权：令牌状态、有效期、模型限制；
2. 分组与渠道分配；
3. 请求解析与校验；
4. 预扣额度：额度不足时在这里直接拒绝；
5. 转发给模型供应商。

额度只有 1 时，任何请求都会停在第 4 步，不会转发、也不会产生费用。因此：

- **「受理」**指 aitreez 返回额度不足类拒绝（403，或 2xx/4xx 中含 `quota` / 额度不足语义）。这证明令牌、模型限制、分组路由和请求格式都已通过。
- **以下都不算受理**：参数错误（400 `invalid_request`）、找不到可用渠道（`no available channel` / 503）、模型不允许（403 model 类）、协议不支持（404 / `not supported`）、令牌无效（401）。
- **安全约束**：测试账号额度必须保持为 1。若某次请求意外返回 2xx 并开始生成，立即停止，并向用户报告这次真实调用。

同样的方法可以用来**免费探测协议**：用测试账号的受限令牌，向某个模型分别按候选格式发请求。若返回额度不足，说明格式已被接受；若返回 400 / 404，说明格式不对。具体操作见实施计划。

## 4. 设计

### 4.1 Agent 工具校验

修改 `apps/desktop/server/src/utils/ai/index.ts` 中 `aiContextSchema` 的 `tools`：

- 名称改为 `^[a-zA-Z0-9_-]{1,64}$`；
- 数量上限改为 128；
- 保留去重、参数结构和 100 KB 上限这几项校验。

桌面 `/api/ai/generate` 和 cloud `/api/cloud/ai/generate` 共用这个 schema，改一处即可。

### 4.2 上游明确拒绝与结果未知的区分

规则：

- 上游已返回 HTTP 状态、属于 4xx（429 除外）、且没有产生任何生成内容（文本尚未收到任何 SSE 增量；媒体在提交阶段被拒）时，判定为**明确拒绝**。状态记为 `failed`，同时记录上游 HTTP 状态和非敏感的拒绝原因摘要，用于显示「上游拒绝：额度不足 / 参数错误 / 无可用渠道…」。
- 网络错误、超时、5xx、429、流式中途中断，**仍按现有规则记为 `unknown`**，不自动重试。

这与 `docs/newApiIntegration.md` 5.2 节「只有上游真实 HTTP 4xx（429 除外）才算明确拒绝」的原则一致，只是从令牌签发推广到模型调用。实现上要在公共位置判定（文本在 `streamAi` 及其调用方，媒体在 `send()` 抛出的 failure 上补充上游拒绝标记），不在各调用方分别打补丁。

明确拒绝后，内部短期令牌仍按现有流程撤销。

### 4.3 视频、音频协议

先探测、后实现，不预设结论：

1. 对 `grok-imagine-video-1.5-lite` 和 `music-speech-2` 等候选模型，用 3 节的方法依次探测以下格式：
   - 现有的 `/v1/video/generations`、`/v1/audio/speech`；
   - `/v1/chat/completions`；
   - `/v1/responses`。

   同时向用户确认后台渠道类型，这是最快的依据。
2. 现有协议若被受理，只修正模型目录。
3. 若只有 chat/responses 被受理，就在 `packages/providers/src/media/newApi.ts` 新增**最少一个**协议值（名称按小驼峰，如 `openaiChatMedia`），并同步加入：
   - `packages/media/src/types.ts` 的协议联合类型；
   - `modelCatalog.ts` 的协议白名单和 `type` 对应关系；
   - 媒体适配器的协议校验表。

   结果解析只实现探测和渠道资料能证明的字段。拿不到真实成功响应的部分，要用 `ACT:` 注释写明「结果解析未经真实成功响应验证」及后续升级方式，不得声称已验证。
4. 视频插件、音频插件只在参数集合确实变化时修改，保持现有交互。插件改动后需执行 `bun run dev:plugins` 同步到 `data/nodes/`。

### 4.4 默认模型目录

`modelCatalog.ts` 中 siteA 的默认媒体目录只保留经 3 节方法确认受理的视频、音频模型。参数（模式、时长、分辨率、音色、格式）只写渠道资料或探测能证明的值，其余留空，交给上游默认值处理。

文本模型目录不在本次范围内，但 Agent 验收所用的那个模型必须确认被受理。图片目录保持不变。

### 4.5 错误可读性

- 桌面 `apps/desktop/server/src/utils/desktop/ai.ts` 的 `fetchDesktopAi`：遇到 4xx 时把服务端返回的 `data` 校验明细合进错误文案。
- 媒体任务的 `failed` 状态要显示 4.2 节的拒绝原因。
- 错误中不得出现内部 `sk-`、签名地址或上游原始错误体全文。

## 5. 不变的约束

- 内部 `sk-` 只存在于服务端内存、密封数据和上游请求头中。
- 付费 POST 不自动重试，结果未知时不重放。
- 不新增依赖、测试文件、mock 或自检脚本（见根 `AGENTS.md`）。
- 文件命名使用小驼峰，磁盘读写通过 `@coda/file`。
- 修改行为时同步更新 `docs/newApiIntegration.md`（5.1、5.3 节及验证记录）和 `docs/cloudRuntime.md` 的相关段落，验证记录要写清是「受理验证」而不是真实生成验证。

## 6. 完成标准

1. 桌面 Agent 携带完整工具集，对 aitreez 的一个文本模型发起请求，aitreez 返回额度不足。`aiRequests` 有记录、状态为 `failed`、原因可读，内部令牌已撤销。
2. 视频插件节点对至少一个视频模型发起生成，aitreez 返回额度不足。`tasks` 有记录、状态为 `failed`、节点上显示可读原因，内部令牌已撤销。
3. 音频插件节点对至少一个音乐 / 音频模型发起生成，结果要求同第 2 条。
4. 在 aitreez 测试账号的令牌列表中，没有残留的 `coda-*` 令牌，或残留项已在报告中如实列出。
5. `bun run typecheck` 通过；按改动范围执行 `bun run build` / `bun run build:server` 并通过；cloudWeb 的文本、视频、音频提交不出现新的校验错误。
6. 文档已更新，最终报告逐条列出：哪些已验证到受理、哪些未验证（特别是成功结果的解析）。
