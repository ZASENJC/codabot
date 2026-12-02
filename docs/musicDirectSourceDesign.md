# 音乐生成节点「改编续写」与分轨提取直连来源设计

> 状态：第二阶段实现已完成（2026-12-01，已按用户拍板全部 5 项推荐方案落地至分支 `claude/music-direct-source-844855`，待主线审查合入与生产发布）。
> 适用范围：macOS 单 Rust 桌面宿主（`apps/desktop/shell`、`crates/codaCore`、`crates/codaRuntime`）、模型网关（`apps/gateway`）、共享目录与节点前端（`packages/music`、`packages/ssoData`、`packages/providers`、`packages/nodeShared`、`packages/nodes/audioGenerationNode`、`crates/codaRuntime/src/builtinTools/mediaGeneration.rs`）。Android（`apps/desktop/server`）暂不改动，记为后续。

---

## 1. 背景与现状定位

音乐生成节点（`packages/nodes/audioGenerationNode`）的「改编续写」（`cover`、`extend`、`replace_section`、`add_vocals`、`add_instrumental`、`mashup`）与「分轨提取」（`vocal_separation`、`stem_separation`、`stem_extract`），以及参考创作（`inspire`），均需要把用户工作区中的音频作为来源交给上游音乐模型。

当前主线（`refactor/rust-tauri`，`0a4520c0`）中，所有音乐模型的来源能力均处于硬关闭状态，原因分布在整条链路的 7 处：

| 层级 | 文件位置 | 现状 |
| --- | --- | --- |
| TS 音乐能力目录 | `packages/music/src/catalog.ts:90` | `getDirectMusicCapabilities` 固定写死 `sources: { min, max, upload: false, work: false }` |
| SSO 权益目录合成 | `packages/ssoData/src/identity.ts:223,444` | 覆盖后台 `specs.music` 为 `upload: false, work: false` |
| Rust 音乐能力目录 | `crates/codaRuntime/src/media/musicCatalog.rs:537,569` | 与 TS 同步写死 `upload: false, work: false` |
| Rust 桌面媒体模型投影 | `crates/codaRuntime/src/media/tasks.rs:447`、`plugins/services/media.rs:352` | 将网关下发的 `music.sources` 强制覆写为 `upload: false, work: false` |
| Rust 音乐配置与上传路由 | `crates/codaRuntime/src/routes/music/manifest.rs:121`、`upload.rs` | `publicMusicConfig()` 返回 `sourceUpload: false`；`upload.rs` 与 `uploads/{content,status,remove}` 仍走已停用的 Web 工作台伙伴通道（`WorkbenchCloudAction::MusicUpload*`） |
| Rust 音乐兼容提交 | `crates/codaRuntime/src/media/compat.rs:2247-2256` | `executeCompatMusic` 组装 `POST /music/v1/tasks` 请求体时未序列化 `input["sources"]` |
| 模型网关音乐提交 | `apps/gateway/src/utils/gateway/schemas.ts:415-434`、`music.ts:119-124` | `musicTaskBodySchema` 严格拒绝 `source_upload*`/`source_artifact*` 及 `audio_url*`，上游转发体仅含 `model/action/params/prompt` |
| 节点前端 | `packages/nodes/audioGenerationNode/src/components/musicComposer.vue:221-229`、`index.vue:446-460` | 因 `cap.upload === false`，选中任何需来源的操作后一律显示含糊报错「来源数量或类型不符合操作和模型要求」且禁用提交 |

同时，`AGENTS.md` 硬性规定「伙伴专用的来源上传与作品引用不能用登录凭证冒充，暂不对新任务开放」，且生产 Web 工作台容器（`web.codabot.app`）已于 2026-11-20 停用（见 `docs/productionDeployment.md`），旧 `WorkbenchCloudAction::MusicUpload*` 链路既违反边界又在生产不可达。因此必须经模型网关 `apps/gateway` 建立一条**不依赖伙伴通道、独立鉴权与安全可控的直连来源路径**。

---

## 2. 第一阶段源码调研结论

### 2.1 上游 上游站点 如何接收来源音频

经核查 `<本机外置卷>/Code/上游站点/work/new-api-tree-v2.12-beta` 与线上 AITREEZ 运行分支 `<本机外置卷>/Code/上游站点/上游合作站点`（v4.0.65）源码，以及实测读取 `https://aitreez.com/api/pricing` 公开目录，结论如下：

1. **上游没有非伙伴上传接口**：
   - `POST /music/v1/uploads` 在 `music-kie`、`music-sunoapi`、`music-ttapi` 三个插件中均**永久下线**，一律返回 `400 unsupported_action`（注释明确说明：*"Host the file yourself and pass a public `audio_url`."*）。
   - `/api/partner/coda/v1/source-uploads*` 与请求体 `source_upload(s)` / `source_artifact(s)` 严格绑定伙伴音乐会话（`X-Partner-Session` + S2S 签名 + `scope=coda.music`）。在 `middleware/partner_key.go` 中：
     - `coda` 租户渠道 `sk-` 密钥走 `TokenAuth`，完全不进入伙伴来源解析；
     - `siteA`/`siteB` 的 `coda.models` 合作站点登录会话命中 `partnerModelRelay`，明确清空 `partner_purpose` 与 `partner_session_mac`，禁止访问 `/api/partner/coda/v1/source-uploads*` 且不解析 `source_upload(s)` / `source_artifact(s)`。
2. **非伙伴直连 `POST /music/v1/tasks` 唯一接受公网 HTTP(S) `audio_url` / `audio_urls`**：
   - 顶层 `audio_url`（单来源）或 `audio_urls`（多来源列表）由原生解码器折叠进 `params`；不支持 `base64`、`multipart`、`upload_id` 或上游 `clip_id` 引用（所有 `origin_task_id` / `upload_id` / `audio_id` 等字段均被插件直接拒绝 `400 unsupported_action`）。
   - 上游站点 各音乐插件的实证能力矩阵：

| 上游站点 插件 | 模型 ID（代表） | 支持来源操作 | 来源字段 | 限制与备注 |
| --- | --- | --- | --- | --- |
| `music-sunoapi`（**AITREEZ 线上在售 `-03-aitreez` / `-3`**） | `suno-v6-*-03-aitreez`、`suno-v6-mini-*-03-aitreez`、`suno-v6-wild-*-03-aitreez`、`suno-vocal-separation-03-aitreez`、`suno-stem-separation-03-aitreez`、`suno-stem-extract-03-aitreez`、`music-v6-*-3` 等 | 改编续写 6 类（`cover`、`extend`、`add_vocals`、`add_instrumental`、`mashup`、`replace_section`）+ 分轨提取 3 类（`vocal_separation`、`stem_separation`、`stem_extract`） | `audio_url`（单来源）；`mashup` 需 `audio_urls` 恰好 2 个 | 开启 `stage_file_upload` 时在预扣成功后自动通过 `sunoapiorg.redpandaai.co/api/file-url-upload` 预转存源 URL；下游需从公网无鉴权 GET 拉取该 URL |
| `music-kie`（无后缀 / `-1` / `-01`） | `music-v6-*-1`、`suno-v6-*` 等 | 同上 9 类 | 同上 | KIE 文档限制：`extend`/`cover` ≤ 8 分钟；`replace_section` 片段 ≥ 10 秒且 ≤ 原曲 50%；分轨 ≤ 20 MB、≤ 20 分钟；下游 KIE 异步从公网无鉴权 GET 拉取 |
| `music-ttapi`（`-2` / `-02` 及 QW） | `music-v6-*-2`、`music-qw-cover`、`music-qw-cover-2` | Suno V6：`cover`、`extend`（`continue_at >= 1`）、`inspire`；QW：`cover` | `audio_url`（`cover`/`extend`/QW）；`audio_urls` 1–4 个（`inspire`） | 不支持 `add_vocals`、`add_instrumental`、`mashup`、`replace_section` 与分轨 |
| `music-colab`（Music3） | `music-music3*`、`music-v3*`、`music-minimax*` | **不支持任何来源** | — | 显式拒绝 `audio_url(s)`，仅 `generate` |
| `music-fal` / `music-apiframe` / `music-lyria*` | `music-lyria3pro-generate`、`music-lyria35-generate` 等 | **不支持任何来源** | — | FlowMusic 翻唱需独立付费上传与 `clip_id`，未开放 |

3. **上游站点 公网 URL 强校验（`service/public_url.go` + `relay/channel/task/jsplugin/public_url_params.go`）**：
   - 在 `ValidateRequestAndSetAction`（价格计算与预扣前）执行，失败返回 `400 invalid_source_url`：
     - 绝对 `http` 或 `https` URL，长度 1–2048 字节，**端口仅限 80 或 443**；
     - 禁止 userinfo、空白字符、控制字符、反斜杠、Unicode 格式字符；
     - **必须是公网 DNS 域名**：拒绝一切 IP 字面量（IPv4/IPv6/整数/十六进制/八进制）、`localhost`、`*.localhost`、`*.local`、`*.internal` 与单标签主机名；
     - 实时 DNS 解析（3 秒超时，整请求 5 秒上限），**全部 A/AAAA 记录必须为公网单播 IP**（拒绝回环、RFC 1918、CGNAT `100.64/10`、链路本地 `169.254/16`、ULA `fc00::/7`、`198.18/15` 等）；
     - 单次请求合计最多 5 个来源 URL。
   - 随后下游音乐供应商（SunoAPI / RedpandaAI / KIE / TTAPI / QW）会以**普通公网 HTTP GET（无自定义认证头）**直接拉取该 URL。
4. **上游计费与非伙伴错误语义（关键发现）**：
   - 上游对来源传递本身**不单独计费**；仅在 `POST /music/v1/tasks` 时按模型的固定单次价格（`model_price × groupRatio`）扣费（例如当前 AITREEZ `音乐分组` 公开标价：`cover`/`extend`/`add-vocals`/`add-instrumental`/`mashup` 均为 0.46，`replace-section` 0.19，`vocal-separation` 0.38，`stem-extract` 0.77，`stem-separation` 1.92）。
   - **重要计费安全细节**：经查 `上游合作站点/controller/partner_session.go:569` 与 `middleware/utils.go:45`，上游站点 仅对伙伴会话（`ContextKeyPartnerPurpose == TokenPurposeTone`）下发 `X-Partner-No-Charge: true` 和 `error.no_charge: true`。对非伙伴调用方（`sk-` 渠道 Key 与 `coda.models` 会话），上游即使在预扣前返回 400 也不带 `no_charge` 标志。按 `docs/cloudSso.md` §6 的防误退规则，网关在收到不带 `no_charge: true` 的非 2xx 响应时会将 `coda` 预扣置为 `unknown` 等待人工核对。**因此，Coda 网关必须在预扣前把来源所有权、格式、大小、数量、租约及 URL 合规性全部拦死**，确保不良请求在预扣前即以 400 + `X-Partner-No-Charge: true` 拒绝，绝不锁住用户积分。

### 2.2 现有模型网关 `apps/gateway` 与生产环境边界

- `apps/gateway/src/app.ts` 对**全部路径**全局强制执行：安全头（HSTS/CSP/no-store）→ Host/Origin 校验 → IP 限流 → `authenticateRequest`（仅接受 `aud="codaGateway"` + `coda.gateway` scope 的 SSO 访问令牌并实时查库核验）→ 每用户 16 并发槽位。不存在任何免鉴权路由（见 `docs/archive/gatewaySecurity.md`）。
- 生产机 `生产机` 上，`gateway.codabot.app` 经 Cloudflare 代理并开启浏览器完整性检查（`docs/productionDeployment.md` 已记录非浏览器 HTTP 客户端会被 Cloudflare 以 1010 拒绝）；同时网关以蓝绿双槽容器运行（`<内网地址>` / `.21`），容器间无共享业务磁盘。
- `apps/gateway/dockerfile` 基于 `oven/bun:1.4.4` 精简镜像，未安装 `ffmpeg`/`ffprobe`。
- `apps/gateway` 以最小权限 PostgreSQL 角色 `codaGateway` 连接数据库，启动时通过 `assertLeastPrivilege` 校验不得读取 `ssoConfig` 与 SSO 私密列；新增持久化表须通过 SSO 编号迁移建表并在同一迁移中精确授列级权限。

### 2.3 现有伙伴上传链路参照与差异

- 参照实现：`apps/lite/server/src/utils/music/sourceUploads.ts`（幂等 `requestId` 持久化、并发与总容量限流、格式魔数探测）、`crates/codaRuntime/src/routes/music/upload.rs`（工作区路径安全、禁止软链接、写队列锁、上传期间文件变更检测、`.coda/musicUploads/<requestId>.json` 本地幂等收据、配对设备内部文件保护 `pairedGuard::checkMusic`）。
- 差异：旧链路依赖 `apps/lite/server`（`web.codabot.app`，已停用）+ SSO `musicPartner`（`scope=coda.music`），经过「桌面 → Web R2 → Web FFprobe → AITREEZ 伙伴上传」四跳；直连链路改为「桌面 Rust 宿主 → `apps/gateway` → 网关私有 R2/S3 → 网关生成短时预签名 URL 给上游」，完全不经 `web.codabot.app`、不经 `musicPartner`、不触碰伙伴凭据。

### 2.4 节点前端与工具/MCP 现状

- `packages/nodes/audioGenerationNode/src/index.vue`：
  - `handles` 声明 `in` 端口为「图片或音频限 1 个，视频限 1 个，文本不限」（`referencesAllowed` 限制 `IMAGE`/`AUDIO` 合计 ≤ 1）。
  - `startMusic` 在改编续写（`remix`）与分轨提取（`stem`）模式下，会先调用 `uploadConnectedAudio` 上传已连线音频（当前走 `uploads/create` → 轮询 `uploads/content`/`uploads/status`），再拼接进 `submitted.sources`（若是 `mashup`，会把连线音频作为第 1 份，并追加 `draft.sources` 里的第 2 份！）。
  - `musicComposer.vue` 在 `sourceOp` 模式下，当 `draft.op === "mashup"` 或非 `sourceOp`（如 `inspire`、司凤模板页）时显示 `<slot name="sources" />`（即 `musicSources.vue`）。
  - `musicComposer.vue:227` 的 `sourceError` 把「来源数量不够」「操作不支持」「模型不支持」「上传通道未开放」揉成同一句「来源数量或类型不符合操作和模型要求」。
- 工具与 MCP（`AGENTS.md`「工具化与 MCP」）：
  - `crates/codaRuntime/src/builtinTools/mediaGeneration.rs` 与 `packages/bot/src/index.ts` 已存在 `createMusicUpload` / `sendMusicUpload` / `getMusicUpload` / `removeMusicUpload` 及 `reviewToolCall` 风险登记（归为对外上传/删除，需主人授权）。直连来源复用并对齐同一套服务动作，确保节点、Coda 对话与对外 MCP 共用同一份 Rust 宿主实现，不另写双份逻辑。

---

## 3. 直连来源架构设计

### 3.1 总体架构与数据流

采用**「网关私有对象存储中继 + 服务端短时 SigV4 预签名 URL」**架构，完全复刻 上游站点 自身经生产验证的私有来源模式，但存储与生命周期完全由 Coda 模型网关托管：

```text
[桌面工作区音频]
  │ 1. Rust 宿主校验工作区边界 / 禁软链 / 大小与音频魔数 / 读入字节
  ▼
[coda_core::desktopAccount] (OS 钥匙串持 aud="codaGateway" 访问令牌，禁重定向 + 安全出站)
  │ 2. POST https://gateway.codabot.app/v1/music/sources  (multipart/form-data 或二进制 + Idempotency-Key)
  ▼
[apps/gateway] (实时核验 JWT + sid + 用户状态 + 配额/限流 + 音频魔数/容器校验)
  │ 3. 写入私有 R2/S3 桶 (对象键: directSources/<tenant>/<userId>/<sourceId>)
  │    元数据写入 PostgreSQL 表 "musicDirectSources" (无 URL/凭据)
  │    同步返回 { source_id: "msrc_<32hex>", request_id, state: "ready", bytes, mime_type, duration_ms?, expires_at }
  ▼
[节点前端 / Agent 工具]
  │ 4. POST /v1/music/tasks { model, action, params, prompt?, direct_source: { source_id } | direct_sources: [...] }
  ▼
[apps/gateway]
  │ 5. 预扣前校验：能力核对 + 行锁核验归属(userId/tenant)/状态 ready/未过期/未删 + 授予租约
  │ 6. 校验无误后：按稳定 source_id 计算 requestHash → 预扣积分(coda)或校验站点权益(siteA/siteB)
  │ 7. 派发前即时生成短时 SigV4 预签名 GET URL (仅内存使用，校验符合公网 HTTPS/443，不落库/不返客户端/不记日志)
  │ 8. 构造上游体 { model: upstreamModelId, action, params, prompt?, audio_url | audio_urls } → POST {upstream}/music/v1/tasks
  ▼
[上游 上游站点 → 下游 SunoAPI/KIE/TTAPI]
  │ 9. 上游站点 校验公网 R2 域名 (HTTPS 443 公网单播 IP) 通过 → 下游直接无鉴权 GET 拉取 R2 预签名对象
  ▼
[后台定时清理 (gateway reconcile 同周期)]
  └─ 到期且租约已过的对象 → 删除 R2 对象 → 标记 cleaned（保留墓碑 24h 用于滚动配额统计）
```

### 3.2 备选方案对比与淘汰原因

| 方案 | 结论 | 原因 |
| --- | --- | --- |
| **A. 网关私有 R2/S3 桶 + 服务端短时 SigV4 预签名 GET URL（推荐）** | **采用** | 1) 与 上游站点 `music-aitreez-source-audio` 同构，已验证与 SunoAPI/RedpandaAI/KIE/TTAPI 兼容且零出站流量费；2) R2 S3 域名不经过 Cloudflare 1010 浏览器检查；3) 网关零免鉴权入口，完全保持 `docs/archive/gatewaySecurity.md` 防线；4) 蓝绿双槽完全无状态，切槽不中断在途任务拉取；5) 预签名 URL 永不暴露给客户端或写入日志。 |
| B. 网关本地磁盘 + `gateway.codabot.app` 签名免鉴权下载路由 | 淘汰 | 1) 打破 `gateway.codabot.app` 全局先鉴权再路由的安全底线；2) `codabot.app` 开启了 Cloudflare 浏览器完整性检查（1010），会拦截上游非浏览器拉取；3) `生产机` 蓝绿槽无共享盘，切槽会令在途任务 404。 |
| C. 提交 `POST /v1/music/tasks` 时直接用 multipart/base64 内联上传音频 | 淘汰 | 1) 混搭 2 份（40 MiB）/参考创作 4 份（80 MiB）超出 JSON 限额且 base64 膨胀 33%；2) 违反「上传与付费提交分离」原则（上传超时难以区分是否触发付费提交，且重调参数/换模型被迫重复上传）；3) 服务端最终仍需写入对象存储才能产出 `audio_url`，不如独立上传接口清晰。 |
| D. 复用或冒充伙伴上传 `/api/partner/coda/v1/source-uploads` | 禁止 | 违反 `AGENTS.md` 硬性约束；且 `coda` 租户 `sk-` 与站点 `coda.models` 会话在上游本身即被拒绝。 |

### 3.3 能力模型与前后端目录语义

核心约束：
- 必须清晰区分「直连网关来源上传」与「伙伴上传 / 伙伴本人作品引用」；
- 伙伴 `work`（本人作品引用）与历史伙伴上传继续关闭；
- 离线自定义供应商模型（`custom:<providerId>:<modelId>`）不经过 Coda 模型网关，**不得**获得网关直连上传能力；
- 向后兼容现有客户端（旧版桌面/Android 仍只读 `sources.upload` 与 `sources.work`，且 `musicModelCapabilitiesSchema` 当前为 `.strict()`！）。

**关键兼容性注意**：
`packages/music/src/validation.ts:30` 的 `musicModelCapabilitiesSchema` 使用了 `.strict()`：
```ts
sources: z.object({ min: z.number().int().nonnegative(), max: z.number().int().nonnegative(), upload: z.boolean(), work: z.boolean() }).strict()
```
如果在 SSO/网关下发的 `modelSpec.music.sources` 中直接**新增未知键**（如 `directUpload: true`），**旧版桌面客户端与 Android 客户端**（运行旧版 `@coda/music` 的 `.strict()` 校验）在解析 `modelSpec.music` 时会校验失败，导致所有音乐模型在旧客户端从目录里消失！

因此给出两层兼容设计：
1. **`modelSpec.music.sources` 复用 `upload: boolean` 表达「是否允许经当前通道上传来源音频」，`work` 保持 `false`**（不破坏旧客户端的 `.strict()` schema！）：
   - 对精确登记在 `packages/music/src/catalog.ts` 且经源码/实测确认支持 `audio_url` / `audio_urls` 的模型，且仅当 `max > 0` 时：
     - `packages/music/src/catalog.ts` 新增显式档案标记 `directSource: true`（只标在已核实支持公网 `audio_url(s)` 的精确模型档案上；`music-music3*`、`music-lyria*` 等明确不标；无须按名称前缀猜）。
     - **SSO 后台「能力规格（JSON）」的 `specs.music`** 同样支持显式声明 `sources.upload: true`（供个别未进代码档案的新模型按精确 ID 开启）；`sources.work` 在直连路径下始终强制收口为 `false`。
   - **网关与 SSO 权益下发时的运行时门控**：
     - 仅当**网关已配置并启用直连来源存储**（见 §3.9 环境变量）且模型档案/后台声明允许 `directSource` / `upload` 时，权益目录才将 `sources.upload` 下发为 `true`；否则（如生产尚未配置 R2 桶、或开关关闭时）一律下发 `false`，前端据此准确提示「当前服务未开放来源音频上传」而非模糊报错。
     - **离线自定义供应商**（`crates/codaRuntime/src/media/validation.rs:653` 及 TS `providers.ts`）：因不经过 Coda 网关，仍强制将 `sources.upload = false, sources.work = false`。
2. **`MusicSource` 协议类型保持 `{ kind: "upload", uploadId: string }`**（但在 ID 前缀上与伙伴严格隔离！）：
   - 伙伴上传 ID 前缀为 `upl_<32hex>`；
   - **网关直连来源 ID 固定前缀 `msrc_<32hex>`**（`^msrc_[0-9a-f]{32}$`），并在网关请求体使用独立字段 `direct_source: { source_id }` / `direct_sources: [{ source_id }, ...]`（彻底与伙伴 `source_upload(s)` 划清界限，网关继续拒绝 `source_upload(s)` 与 `source_artifact(s)`，绝不混用或误认）。
   - Rust 宿主 `media/compat.rs` 与 TS `audioAdapters.ts` 仅在 `uploadId` 匹配 `msrc_*` 时将其序列化为 `direct_source` / `direct_sources` 提交给网关 `/v1/music/tasks`；任何 `upl_*` 或 `kind: "work"` 在直连网关通道一律拒绝，防止误将伙伴引用发往直连通道。
3. **桌面配置 `GET /api/ai/music/config`**：
   - `sourceUpload` 改为由桌面宿主结合当前网关直连来源能力（或探测/目录状态）动态反映：网关开放时为 `true`，未登录或未开放时为 `false`；同时 `workSources`、`bilibiliAudio` 保持 `false`。

### 3.4 模型网关接口契约

所有新路由均挂载在 `apps/gateway` 的 `/v1/music/sources*` 下，自动受全局安全链保护（Host/Origin 校验、IP 限流、`aud="codaGateway"` + `coda.gateway` 实时鉴权、用户并发槽位）。

#### 3.4.1 上传直连来源：`POST /v1/music/sources`
- **输入格式**：`multipart/form-data`（复用 `apps/gateway/src/utils/gateway/multipart.ts` 的 `extractMultipartBoundary` / `readMultipartRequestBuffer` / `splitMultipart`）：
  - 文本字段：`request_id`（必填，UUID，亦接受 `Idempotency-Key` 头，两者同时提供时须一致）；
  - 文件字段：`file`（必填，单文件，原始音频字节）。
- **单步原子校验与写入**：
  1. 校验请求头与总大小（上限 `20 MiB + 64 KiB` multipart 开销；超出返 `413 payload_too_large`）；
  2. 校验用户与租户并发上传槽位（每用户同时 2 个、进程全局 8 个，超出返 `429 rate_limited` + `Retry-After`）；
  3. 校验 `request_id` 幂等：查 `musicDirectSources(userId, requestId)`——若已存在，核对 `tenant` 与 `sha256` 一致则返回原记录（`200`，不重复写 R2）；参数或内容摘要不一致返回 `409 request_id_conflict`；
  4. 音频格式与内容校验：
     - 拒绝空文件（400）；
     - 文件字节头魔数探测（不信任客户端 `Content-Type` 或扩展名），只允许白名单格式：`audio/mpeg` (MP3)、`audio/wav` (WAV)、`audio/flac` (FLAC)、`audio/mp4` (M4A/AAC)、`audio/aac` (ADTS AAC)、`audio/ogg` / `audio/opus` (OGG Vorbis/Opus)；非允许音频（含视频容器、未知二进制）返 `415 unsupported_media_type`；
     - 纯 TS 轻量头解析提取时长（WAV/FLAC/OGG/MP4 moov/MP3 Xing/VBRI 等；详见待拍板第 5 项），可确定时长且超过上限（默认 600 秒）时返 `422 invalid_audio`；
  5. 滚动配额核验（事务内加锁，仅统计 `userId` 名下）：
     - 每小时新建上限（建议 20 次/小时）；
     - 滚动 24 小时累计字节上限（建议 200 MiB）；
     - 活跃未清理总字节上限（单用户建议 100 MiB，全局建议 10 GiB）；
     - 超限返 `429 quota_exceeded` + `Retry-After`；
  6. 预占数据库行（`state = 'uploading'`，`sourceId = "msrc_" + randomBytes(16).toString("hex")`，`objectKey = "directSources/<tenant>/<userId>/<sourceId>"`），再经独立 `musicSourceStorage.ts` 写入私有 R2 桶（无 ACL、写后 `stat` 核对精确字节数），失败立即删对象并置 `state = 'failed'`；成功后更新 `state = 'ready'` 与 `expiresAt`，返回 `201`。
- **响应体**（不含任何桶名、对象键、S3 域名或签名 URL）：
  ```json
  {
    "source_id": "msrc_0123456789abcdef0123456789abcdef",
    "request_id": "550e8400-e29b-41d4-a716-446655440000",
    "state": "ready",
    "bytes": 3482910,
    "mime_type": "audio/mpeg",
    "duration_ms": 182400,
    "created_at": 1796100000,
    "expires_at": 1796186400
  }
  ```

#### 3.4.2 查询直连来源（幂等恢复）
- `GET /v1/music/sources/:sourceId`：按 `(userId, tenant, sourceId)` 查询；不存在或跨用户/跨租户一律返回 `404 source_not_found`。
- `GET /v1/music/sourceRequests/:requestId`：按 `(userId, tenant, requestId)` 查询（与 `GET /v1/music/requests/:requestId` 对称，遵守单文件单方法单路径且避免与 `:sourceId` 冲突）；不存在或跨用户/跨租户返回 `404 source_not_found`。

#### 3.4.3 删除直连来源
- `POST /v1/music/sources/:sourceId/delete`：仅操作本人同租户记录（单文件单方法，与 `cancel` 路由一致）；将其置为 `state = 'deleted'`（立即禁止被新任务引用；若无活跃租约则尝试同步删除 R2 对象并置 `cleanedAt`，有在途 24 小时租约则保留对象直至租约结束后由定时任务物理删除）；不存在或跨用户/跨租户返 `404 source_not_found`，本人重复删除幂等返 `200`。

#### 3.4.4 音乐任务提交扩展：`POST /v1/music/tasks`
- `musicTaskBodySchema` 新增可选字段（与 `source_upload(s)` / `source_artifact(s)` 严格互斥，后者继续一律拒绝）：
  - `direct_source?: { source_id: string }`（单来源操作：`cover`、`extend`、`replace_section`、`add_vocals`、`add_instrumental`、`vocal_separation`、`stem_separation`、`stem_extract`，以及 SunoAPI `-3` `generate` 简单模式单来源）；
  - `direct_sources?: { source_id: string }[]`（多来源操作：`mashup` 恰好 2 个、`inspire` 1–4 个、SunoAPI `-3` `generate` 简单模式 1–5 个，上限 5 个）。
  - 仍然**禁止客户端传入 `audio_url` / `audio_urls`**（防止客户端把网关当开放代理或向外部传入未审计 URL）。
- **预扣前校验顺序（关键：零误扣保障）**：
  1. 校验请求体 schema、`direct_source(s)` 与操作/模型能力的匹配（调用 `validateMusicBodyAgainstCapabilities` 将 `direct_source(s)` 还原为 `sources: [{ kind: "upload", uploadId: source_id }]` 复用同一套 `@coda/music` 规则，并额外核对 `cap.sources.upload === true`）；
  2. 在 `musicDirectSources` 事务行锁内一次性校验全部 `source_id`：必须属于当前 `(claims.sub, claims.tenant)`、`state === 'ready'`、`expiresAt > now()`，符合当前操作大小/时长上限（`cover`/`extend` 强制 ≤ 480 秒即 8 分钟，其余 ≤ 600 秒，超出返 `400 audio_too_long`），并原子延长 `leaseUntil = GREATEST(leaseUntil, now() + leaseTtl)`（默认 24 小时，防止在途任务拉取前对象被清理）；任何一项不满足立即经 `rejectBeforeDispatch` 返回 400（附 `X-Partner-No-Charge: true`），不预扣；
  3. 用含稳定 `direct_source(s)` 的原始请求体计算 `requestHash`（不含动态预签名 URL，确保 `requestId` 幂等重试稳定命中）；
  4. 调用 `precheckEndpoint`（补齐音乐端点预检）与 `billing.holdForRequest` 预扣；
  5. 派发前即时为每个 `objectKey` 生成短时 SigV4 预签名 GET URL，并本地校验 URL 合法性（HTTPS、端口 443、公网 DNS、≤ 2048 字符、无空白/userinfo）；
  6. 构造 `upstreamBody`：剔除 `direct_source` / `direct_sources`，写入 `audio_url`（单来源）或 `audio_urls`（多来源）发往上游 `POST /music/v1/tasks`；同步返回文本结果的操作（`boost_style`、`lyrics`）经 `extractMusicTextResult` 直接落盘收据并在提交、幂等重复提交及查询时直返结果；
  7. `sealedTask`、`usage.telemetry` 与错误日志中**严禁保存预签名 URL**（只可记录脱敏的 `sourceIds` 供排查）。

### 3.5 数据库迁移与最小权限角色

在 `apps/sso/server/src/migrations/` 新增 `m045MusicDirectSources.sql`（不修改历史迁移）：

- 表 `"musicDirectSources"`：
  - `"id"` (`TEXT PRIMARY KEY`，`msrc_<32hex>`)
  - `"userId"` (`UUID NOT NULL REFERENCES "users"("id") ON DELETE CASCADE`)
  - `"tenant"` (`TEXT NOT NULL CHECK ("tenant" IN ('coda', 'siteA', 'siteB'))`)
  - `"requestId"` (`TEXT NOT NULL`)
  - `"sha256"` (`TEXT NOT NULL`)
  - `"objectKey"` (`TEXT NOT NULL UNIQUE`)
  - `"mimeType"` (`TEXT NOT NULL`)
  - `"bytes"` (`BIGINT NOT NULL CHECK ("bytes" > 0)`)
  - `"durationMs"` (`INTEGER`)
  - `"state"` (`TEXT NOT NULL CHECK ("state" IN ('uploading', 'ready', 'failed', 'deleted', 'expired'))`)
  - `"errorCode"` (`TEXT`)
  - `"leaseUntil"` (`TIMESTAMPTZ`)
  - `"expiresAt"` (`TIMESTAMPTZ NOT NULL`)
  - `"cleanedAt"` (`TIMESTAMPTZ`)
  - `"createdAt"` (`TIMESTAMPTZ NOT NULL DEFAULT now()`)
  - `"updatedAt"` (`TIMESTAMPTZ NOT NULL DEFAULT now()`)
- 索引：
  - `UNIQUE ("userId", "requestId")`（幂等键唯一）
  - `("userId", "createdAt")`（滚动小时/24h 配额统计）
  - `("state", "expiresAt", "leaseUntil") WHERE "cleanedAt" IS NULL`（定时清理扫描）
- 最小权限授权：
  - 向 `"codaGateway"` 授予 `"musicDirectSources"` 的 `SELECT`、`INSERT`、`UPDATE`（不授 `DELETE`，墓碑记录保留供 24h 滚动配额与审计，或仅清理超过 7 天的已清理墓碑由 SSO 定时任务负责）；不触及任何 SSO 私密列，`assertLeastPrivilege` 原样通过。

### 3.6 桌面 Rust 宿主、前端与工具/MCP 适配

#### 3.6.1 `crates/codaCore`（凭据隔离）
- 复用 `coda_core::desktopAccount::DesktopAccountAuthority::gatewayMediaRequest` 模式（凭据不出 `coda-core`，逐请求核对 `DesktopAccountSnapshot`、从 OS 钥匙串取 `aud="codaGateway"` 访问令牌、禁重定向、`connectOrigin` 绑定公网 IP）：
  - `allowedGatewayMediaPath` 已放行 `/v1/music/`（涵盖 `/v1/music/sources` 及 `/v1/music/sources/*`）；
  - 如有需要，在 `desktopAccount.rs` 补充 `gatewayMediaRequest` 支持的超时与流式/20 MiB 请求体上限控制（现有 `gatewayMediaRequest` 已支持 `GET`/`POST`/`DELETE` 与自定义 `contentType` + `Vec<u8>` payload，只需核对 `POST /v1/music/sources` 上传超时 90–120 秒与响应体限制）。

#### 3.6.2 `crates/codaRuntime`（macOS 单 Rust 宿主）
- **上传与查询/删除路由**（`routes/music/upload.rs`、`routes/music/mod.rs`、`media/service.rs`）：
  - 保留现有工作区边界校验、符号链接拒绝、`WriteQueue` 写锁、`pairedGuard::checkMusic`（阻止配对设备上传 Coda 内部文件）、上传前后文件变更检测与 `.coda/musicUploads/<requestId>.json` 本地幂等收据；
  - **不再调用** `WorkbenchCloudAction::AssetUpload` / `WorkbenchCloudAction::MusicUpload*`（已停用的 `web.codabot.app` 伙伴通道）；
  - 改为在本地做大小（≤ 20 MiB）与音频魔数预检后，直接经 `account.gatewayMediaRequest` 向网关发起：
    - `POST /api/ai/music/uploads/create` → 单步 `POST /v1/music/sources`（`multipart/form-data`，直接返回 `ready` 状态与 `uploadId: "msrc_..."`，前端无需再发起多余的 `uploads/content`）；
    - `POST /api/ai/music/uploads/status` → `GET /v1/music/sources?request_id=...`（或用本地收据记录的 `sourceId` 查 `GET /v1/music/sources/:sourceId`）；
    - `POST /api/ai/music/uploads/content` → 对直连记录幂等转为状态查询（保持旧接口契约不报错）；
    - `POST /api/ai/music/uploads/remove` → `DELETE /v1/music/sources/:sourceId`。
  - **上传前音频预处理（「司凤化」翻唱模板，`preprocessCoverAudio`，2026-12-01 起）**：本地大小/魔数预检通过后、向网关上传前，FFmpeg 可用时先把来源音频转码预处理再上传，FFmpeg 未安装或探测/转码失败时按原始字节上传（与未预处理行为一致，幂等收据仍绑定原文件摘要）。预处理直接复用原「司凤化」翻唱工作室 `src/media.js` 的 `preprocessForCover`：M/S 反相伴奏 + 干净中置载波——将原曲立体声差信号 `S = 0.75(L − R)` 以反相写入左右声道（单声道输入按 `±0.55·M`），同相中置叠加 `aevalsrc` 干净和弦载波 `P`（220/277.18/329.63 Hz，`d = min(600, max(10, ceil(时长)))`），`amix duration=first` + `alimiter 0.95` 后输出 44.1 kHz 立体声 192 kbps MP3；效果为单声道和 `(L+R)/2 = P` 中原曲指纹严格抵消为 0 且非静音，立体声差 `(L−R)/2 = S` 完整保留原曲伴奏。ffprobe 探测要求时长有效且声道为单/双声道，不满足或时长超 600 秒上限时跳过预处理。预处理在 `.coda/musicUploads/.coverPrep-<uuid>.mp3` 落临时文件，读取后即删；节点前端手动上传（`sourceUpload`）、连线音频上传（`uploadConnectedAudio`）与工具/MCP（`createMusicUpload`）共用 `createInDirectory` 同一实现。
  - **伪立体声分支与分轨豁免（2026-12-01 实测修复）**：原模板只按声道数分流，未覆盖「声道数为 2 但左右完全一致」的伪立体声（AI 生成/平台转制音频常见）——stereo 差分 `0.75(L−R)` 等于纯静音、原曲全部丢失，上游只能听到载波和弦，cover 类任务必然失败或产出与原曲无关。修复：`channels == 2` 时先以 `pan=mono|c0=c0-c1,volumedetect` 一次解码实测差分电平，峰值 < −40 dB 判定为伪立体声并改走单声道等效分支 `±0.275(L+R)`（与单声道输入的 `±0.55·M` 完全等价），分支选择与差分电平写入 stderr 日志（真实样本：伪立体声 −91 dB，正常立体声音乐 −1.2 ~ −12.5 dB，阈值余量充足）。同时，`vocal_separation`/`stem_separation`/`stem_extract` 分轨提取是对上传音频本身做分离分析、不属于上传二次创作，预处理消去中置人声并混入载波后分轨必然无效：节点前端 `sourceUpload`/`uploadConnectedAudio` 与工具/MCP `createMusicUpload` 在上传时透传可选 `op` 字段，宿主按白名单豁免预处理；缺失或未知 `op` 一律按二次创作处理（预处理），与「二次创作都加预处理」的意图方向一致。
- **音乐提交序列化**（`crates/codaRuntime/src/media/compat.rs`）：
  - 补齐 `executeCompatMusic` 中对 `input["sources"]` 的处理：校验每个 `source.kind == "upload"` 且 `uploadId` 匹配 `^msrc_[0-9a-f]{32}$`，按操作单/多来源写入 `direct_source: { source_id }` 或 `direct_sources: [{ source_id }, ...]`。
- **音乐能力与配置**（`media/musicCatalog.rs`、`media/tasks.rs`、`plugins/services/media.rs`、`routes/music/manifest.rs`）：
  - 不再把网关返回的 `music.sources.upload` 强行覆写为 `false`（仅对离线自定义供应商和 `sources.work` 维持 `false`）；
  - `GET /api/ai/music/config` 的 `sourceUpload` 根据当前登录账号模型目录中是否存在 `sources.upload === true` 的在线音乐模型（或网关能力响应）动态返回 `true`/`false`，`workSources` 与 `bilibiliAudio` 维持 `false`。
- **Coda 工具与对外 MCP**（`crates/codaRuntime/src/builtinTools/mediaGeneration.rs`、`crates/codaRuntime/src/media/service.rs`、`packages/bot/src/index.ts`）：
  - `createMusicUpload`、`getMusicUpload`、`removeMusicUpload`、`generateMusic` 继续走同一份 `NativeMediaTasks` 宿主执行器与 `reviewToolCall` 权限审查（对外上传/删除默认需主人授权），满足「一份实现，多处对接」。

#### 3.6.3 节点前端（`packages/nodes/audioGenerationNode`、`packages/nodeShared`）
- `audioGenerationNode/src/index.vue`：
  - `uploadConnectedAudio` 复用 `uploads/create` 单步返回 `ready` 的新行为（若遇 `unknown` 则走 `uploads/status` 幂等恢复，兼容无中断重试）；对 `msrc_*` 来源校验身份代次，防止账号/工程切换串号。
  - `sourceUpload`（供 `musicSources.vue` 上传额外音频，如 `mashup` 第 2 首、`inspire` 或司凤模板）同步走同一路径。
- `musicComposer.vue`：
  - 拆分 `sourceError` 校验逻辑，彻底替换原来含糊的「来源数量或类型不符合操作和模型要求」，按具体原因给出明确中文说明：
    1. 未登录或网关未开放直连来源上传（`cap.max > 0 && !cap.upload && !cap.work`）：提示「当前模型或服务暂未开放来源音频上传（不支持此操作），请确认已登录账号并选择支持直连来源的模型」；
    2. 操作需要连线音频但未连线：沿用明确的连线引导文案；
    3. 混搭（`mashup`）只连线了 1 份音频、尚未补充第 2 份：明确提示「混搭需要 2 份来源音频：已连线 1 份，请在下方再上传 1 份」；
    4. 参考创作（`inspire`）缺少来源或超出上限：提示「参考创作需要 1–4 份来源音频」；
    5. 其他来源类型/数量不匹配：明确指出所需数量范围与类型。

#### 3.6.4 Android 后续说明
- 本次不修改 `apps/desktop/server`（Android 当前仍走 Bun）；`apps/sso/server`、`apps/gateway`、`packages/ssoData` 与 `packages/music` 的改动保持向后兼容，不破坏 Android 现有生成与查询功能。待 Android 后续接入直连来源时，只需在 `apps/desktop/server/src/utils/desktop/music.ts` 与 `packages/providers/src/compat/audioAdapters.ts` 对接同一 `/v1/music/sources` 网关接口即可。

### 3.7 分轨提取接通分析

经核查 上游站点 源码（`music-kie/plugin.js:673-686`、`music-sunoapi/plugin.js:627-641`）：
- `vocal_separation`（人声分离）、`stem_separation`（全部分轨）、`stem_extract`（提取单轨，98 种 `STEM_NAMES`）与改编续写使用**完全相同的 `audio_url` 公网来源机制**；
- 当前 AITREEZ 线上在售目录已包含 `suno-vocal-separation-03-aitreez`、`suno-stem-separation-03-aitreez`、`suno-stem-extract-03-aitreez`；
- 唯一额外限制为 KIE/SunoAPI 对分轨源文件限制 ≤ 20 MB，与本设计 20 MiB 上限对齐。
- **结论**：技术上可与改编续写**同一套机制一并接通**，无额外协议障碍。

### 3.8 安全与硬性约束核对

| 硬性约束 | 本设计落实方式 |
| --- | --- |
| 所有在线调用仅经网关，`aud="codaGateway"` 实时核验，桌面不持有上游 Key | 上传与提交全走 `apps/gateway` `/v1/music/sources*` 与 `/v1/music/tasks`，由 `coda_core::desktopAccount` 持 OS 钥匙串令牌代发 |
| 禁重定向、HTTPS 白名单、防私网/回环 SSRF | 桌面出站走 `connectOrigin`（禁重定向、绑定公网 IP）；网关 R2 端点与预签名 URL 校验强制 HTTPS 443 + 公网 DNS，拒绝客户端手工传 URL |
| 伙伴来源上传与作品引用继续关闭，不冒充伙伴 | `source_upload(s)` / `source_artifact(s)` 继续在网关 400 拒绝，`sources.work` 强制 `false`，直连使用独立 `msrc_*` 与 `direct_source(s)` 字段，零触碰 `musicPartner` 凭据 |
| 能力按精确模型 ID 登记，不按前缀猜 | 在 `packages/music/src/catalog.ts` 的 `musicProfiles` 精确条目与 SSO 后台 `specs.music` 中显式声明，离线自定义供应商保持关闭 |
| 状态码语义遵循 `AGENTS.md` | 401 会话失效、402 积分不足、403 权限/跨租户/功能未开、404 跨用户资源、409 `requestId` 冲突、413 超大小、415 不支持格式、422 音频损坏/超时长、429 限流/配额、502 上游响应无法解析、503 上游/存储不可达（5xx 统一对外文案） |

### 3.9 未来生产上线所需的迁移与配置（仅记录，不执行）

第二阶段实现完成并获批上线 `生产机` 时，需要：
1. **R2 私有桶**：按拍板结果创建或配置私有桶（禁公开域 / `r2.dev` / ACL，验证匿名访问返 403），配置 R2 兜底生命周期规则（如 7 天自动过期）。
2. **环境变量**（同步写入 `生产机` 蓝绿双槽 `compose.{blue,green}.json` 与 `<服务器路径>`，权限 `0600`）：
   - `CODA_GATEWAY_MUSIC_SOURCE_ENABLED=1`
   - `CODA_GATEWAY_MUSIC_S3_ENDPOINT`
   - `CODA_GATEWAY_MUSIC_S3_BUCKET`
   - `CODA_GATEWAY_MUSIC_S3_ACCESS_KEY_ID`
   - `CODA_GATEWAY_MUSIC_S3_SECRET_ACCESS_KEY`
   - `CODA_GATEWAY_MUSIC_S3_REGION`（可选，R2 为 `auto`）
   - 以及可选的留存时长/预签名有效期覆盖变量（默认按拍板值固化）。
3. **SSO 环境变量（如需统一目录门控）**：`sso.env` 需同步感知直连来源开关（如 `CODA_GATEWAY_MUSIC_SOURCE_ENABLED=1`），以便 SSO `GET /api/sso/account/entitlement` 与网关 `GET /v1/models` 下发完全一致的 `sources.upload`。
4. **数据库迁移**：应用 `m045MusicDirectSources.sql`（含 `codaGateway` 最小权限授权），因含新表迁移，生产必须走受控维护窗口（不得传 `--compatible` 绕过门闸；同时注意 `生产机` 当前 `web` 容器停用状态对 `deploy.py` 探针的影响）。
5. **Nginx 确认**：`gateway.codabot.app` 现行 `client_max_body_size` 与 360s 代理超时须确认允许 `/v1/music/sources` 接收 ≤ 21 MiB 的上传体（不放大其他 JSON 路由的网关应用层限制）。
6. **`AGENTS.md` 同步修订**：在「云端对象存储」中补充说明 `apps/gateway/src/utils/gateway/musicSourceStorage.ts` 为模型网关音乐直连来源的唯一私有 S3/R2 入口，仍严禁其他文件或前端接触 S3。

---

## 4. 已定决策（2026-12-01 用户拍板）

用户确认全部 5 项按推荐方案实施，以下规则已固化为第二阶段实现基线：

1. **存储承载与 `AGENTS.md` 边界**：模型网关使用独立私有 R2 桶（例如 `coda-music-source`，禁用公开域 / `r2.dev` / ACL），通过 `CODA_GATEWAY_MUSIC_S3_*` 配置；`AGENTS.md`「云端对象存储」已同步修订，将 `apps/gateway/src/utils/gateway/musicSourceStorage.ts` 登记为第二个、也是网关唯一的受控 `Bun.S3Client` 单入口。
2. **计费与开放租户**：来源上传免费，仅在音乐生成或分轨任务提交时按模型定价扣费；`coda`、`siteA`、`siteB` 三租户正常活跃账号全部开放；强制配额：单文件 ≤ 20 MiB、时长 ≤ 600 秒、单用户并发 2（进程全局 8）、每小时 20 次、每日 200 MiB、单用户活跃容量 100 MiB、全局活跃容量 10 GiB。
3. **留存与预签名有效期**：来源对象默认留存 24 小时，被任务引用时续租 24 小时（租约未到期不物理删除）；交给上游的 SigV4 预签名 GET 地址有效期 6 小时（21600 秒），永不返回客户端，也不写入 `sealedTask`、`usage` 或日志。
4. **开放模型、分轨与节点交互**：`packages/music/src/catalog.ts` 与 `crates/codaRuntime/src/media/musicCatalog.rs` 中全部已核实支持 `audio_url(s)` 的精确模型（含改编续写 6 类与分轨提取 3 类、`inspire` 及 `music-qw-cover`，以及 `-aitreez` 别名）均按精确 ID 登记 `directSource: true`；`music-music3*`、`music-lyria*` 与离线自定义供应商继续关闭。节点 `in` 端口仍限 1 个音频连线，`musicSources` 组件开放直连「上传音频」按钮用于混搭补传第 2 首、参考创作与司凤模板翻唱；`sources` 保持 `{ min, max, upload, work }` 结构（`work` 恒为 `false`）确保旧版桌面与 Android 客户端不丢模型。
5. **时长与格式校验**：网关采用纯 TypeScript 模块 `musicAudioInspect.ts` 做魔数识别与常见容器（WAV / FLAC / OGG / M4A / MP3 / ADTS AAC）时长解析，不在网关镜像安装 `ffmpeg`；桌面端（Rust `upload.rs` 与前端节点组件）同步增加本地预检提示。

---

## 5. 生产发布清单（已于 2026-12-01 按用户要求直接上线，执行记录见 [`productionDeployment.md`](productionDeployment.md)「音乐直连来源直接上线」）

以下操作须在代码合入主线并获用户批准上线后，按 `docs/productionDeployment.md` 受控流程执行：

> 注意：R2 端点必须使用路径风格（不设置 `CODA_GATEWAY_MUSIC_S3_VIRTUAL_HOSTED_STYLE`），虚拟主机风格在当前实现下会让全部直连来源失败，见 §6 已知限制第 11 条。

1. **Cloudflare R2 建私有桶与兜底生命周期**：
   - 在 Cloudflare R2 新建独立私有桶 `coda-music-source`（与 Web 中继桶 `coda-r2` 物理隔离）；
   - 确认**未绑定自定义域名**、**禁用 `r2.dev` 公开开发地址**、**不配置公开访问策略与对象 ACL**；
   - 为桶创建专用最小权限 R2 API Token（仅限 `coda-music-source` 桶的对象读/写/删）；
   - 配置 R2 生命周期规则：对 `directSources/` 前缀设置 **7 天自动过期删除**（作为数据库/定时清理的兜底，不替代网关 24 小时过期 + 24 小时租约清理）；
   - 上线前实测验证：对桶内测试对象执行匿名 `GET` 必须返回 `403`/`404`，随后清理测试对象。
2. **同步配置双槽环境变量（`0600` 权限，不入库、不打印）**：
   - 修改 `生产机` 上 `<服务器路径>` 与 `compose.green.json`（双槽一致），透传下方变量至 `gateway` 与 `sso`；
   - `<服务器路径>` 新增：
     - `CODA_GATEWAY_MUSIC_SOURCE_ENABLED=1`
     - `CODA_GATEWAY_MUSIC_S3_ENDPOINT=https://<accountId>.r2.cloudflarestorage.com`
     - `CODA_GATEWAY_MUSIC_S3_BUCKET=coda-music-source`
     - `CODA_GATEWAY_MUSIC_S3_ACCESS_KEY_ID=<keyId>`
     - `CODA_GATEWAY_MUSIC_S3_SECRET_ACCESS_KEY=<secret>`
     - `CODA_GATEWAY_MUSIC_S3_REGION=auto`
     - 可选：`CODA_GATEWAY_MUSIC_S3_SESSION_TOKEN`、`CODA_GATEWAY_MUSIC_S3_VIRTUAL_HOSTED_STYLE`（已与 `compose.yaml` 对齐透传）
   - `<服务器路径>` 新增：
     - `CODA_GATEWAY_MUSIC_SOURCE_ENABLED=1`（确保 SSO `/api/sso/account/entitlement` 与网关 `/v1/models` 下发一致的 `sources.upload`）；
   - 确认 `CODA_CLOUD_DOWNLOAD_ORIGINS` 及各渠道 `downloadOrigins` 不包含音乐直连来源的私有 R2 桶 Origin（网关启动时与产物清洗时均会主动拦截）。
3. **上线前核对生产 `siteModelDeclarations`**：
   - 只读查询生产 PostgreSQL `"siteModelDeclarations"`，核对在售音乐模型是否内联了 `spec.music`：已登记代码档案的精确 ID（如 `suno-*-03-aitreez`）将由 `resolveDirectMusicUpload` 按 `profile.directSource && directSourceEnabled` 自动放行直连上传；仅靠后台自定义 `spec.music` 登记、未进代码档案的音乐模型，须确认其 `sources.upload` 与实际能力一致。
4. **应用数据库迁移（受控维护窗口）**：
   - 本次新增迁移 `apps/sso/server/src/migrations/m045MusicDirectSources.sql`（新建表 `"musicDirectSources"`、3 条索引，并仅向最小权限角色 `"codaGateway"` 授予列级 `SELECT`/`INSERT`/`UPDATE`，不授 `DELETE`）。
   - **严禁传 `--compatible` 绕过门闸**：先在隔离网络基于生产 PostgreSQL 快照预演迁移及 `codaGateway` 最小权限启动自检（`assertLeastPrivilege`），注意 `生产机` 当前 `web` 容器停用对 `deploy.py` 探针的影响，再在受控维护窗口执行冷备 → 停旧槽 → 新槽 SSO 执行 `m045` → 启动新槽 Gateway（核验 `assertLeastPrivilege` 与 S3 初始化通过）→ 切流观察。
5. **Nginx 请求体上限与超时核对**：
   - 检查 `<服务器路径>`（及 `nginxBlue.conf` / `nginxProduction.conf` 模板）的 `gateway.codabot.app` 块，确认 `client_max_body_size` 至少为 `50m`（与现行 `/v1/images/edits` 50 MiB 及 `/v1/music/sources` 20 MiB + 64 KiB 一致），代理超时保持统一的 `360s`。
6. **`AGENTS.md` 规范改动**：
   - 已在本分支同步修订 `AGENTS.md`「云端对象存储」与「工程清单与工程位置」两处：登记 `apps/gateway/src/utils/gateway/musicSourceStorage.ts` 为模型网关唯一的受控 `Bun.S3Client` 入口，保持与 `apps/lite/server` 同等严格的私有桶、禁 ACL 与单入口约束；伙伴来源上传与作品引用继续保持关闭。
7. **对账运维注意事项**：
   - 预扣之后若上游仍拒绝来源 URL（例如外网 DNS 抖动、或无元数据流式音频触发上游时长/大小限制），网关将按非伙伴无 `no_charge` 语义把该笔记录置为 `unknown` 保留预扣、绝不自动重发，须核实上游未建任务后再由管理员人工释放。

---

## 6. 实现自查、首轮审查修复与本地联调记录（2026-12-01）

- **首轮审查修复（正确性 1 项 P1 + 9 项 P2/P3 全部闭合；安全审查首轮无 P0/P1）**：
  - **P1**：`apps/gateway/src/utils/gateway/schemas.ts` 在解析 `directSourceIds` 后强制检查 `(!cap || cap.sources.upload !== true)`，未登记精确能力声明或未开放直连上传的模型一律在预扣前返回 400 `invalid_request`（「当前模型不支持上传音频来源」）并带 `X-Partner-No-Charge: true`。
  - **P2-1**：`@coda/music` 新增 `resolveDirectMusicUpload`，`packages/ssoData/src/identity.ts`、`apps/gateway/src/utils/gateway/{schemas,music}.ts` 与 Rust `crates/codaRuntime/src/media/musicCatalog.rs` 统一对齐：代码档案中存在该精确 ID 时按 `profile.directSource && directSourceEnabled` 计算 `upload`，不再被站点声明内联的旧 `upload: false` 屏蔽。
  - **P2-2**：`musicSources.ts` 上传改为先抢占并发槽（每用户 2 / 全局 8）并做小时配额快速拒绝（保留已有 `Idempotency-Key` 重放），随后在 `try/finally` 内读取 multipart 正文，超限 413 或中断均释放槽位。
  - **P2-3**：`musicSources.ts` 存储写入失败分支不再将 `cleanedAt` 置为 `now()`，留交后台 `cleanupExpiredSources` 确认清理。
  - **P2-4**：`musicSources.ts` 提交任务引用他人或不存在的 `msrc_` 改为返回 `404 source_not_found`（`music.ts` `rejectBeforeDispatch` 放行 404，保留预扣前拒绝与 `X-Partner-No-Charge: true`）；Rust `compat.rs` 与 TS `newApi.ts` 同步映射到清晰文案与 `source_not_found`。
  - **P2-5**：`musicSourceStorage.ts` 暴露 `storageOrigins`（含虚拟主机形式），网关启动时断言其不在 `CODA_CLOUD_DOWNLOAD_ORIGINS` 中，且 `upstream.ts` `validateDownloadUrl`（覆盖 `taskQuery.ts` `sanitizeTaskArtifacts`）无条件拒绝指向该 Origin 的产物地址（502）。
  - **P3-6**：`musicSourceStorage.ts` `assertValidUpstreamSourceUrl` 增加校验 host 等于配置端点或 `bucket.端点`，且路径以 `directSources/`（或 `/<bucket>/directSources/`）开头。
  - **P3-7**：`crates/codaRuntime/src/routes/music/upload.rs` `probeMp4` 全部 `offset + size` / `cur + size` 改用 `checked_add` 与 `usize::try_from` 防溢出。
  - **P3-8**：`musicSources.ts` 拒绝未知 multipart 字段时不再回显客户端提交的字段名。
  - **P3-9**：`apps/sso/server/compose.yaml` 网关段补透传 `CODA_GATEWAY_MUSIC_S3_SESSION_TOKEN` 与 `CODA_GATEWAY_MUSIC_S3_VIRTUAL_HOSTED_STYLE`。
- **静态检查与构建**：
  - 路由生成：`bun run --cwd apps/gateway routes` 更新 `apps/gateway/src/router.ts`，新增 4 条 `/v1/music/{sources,sourceRequests}` 路由无冲突。
  - TypeScript 类型检查（11 个包/应用全部通过）：`packages/music`、`packages/ssoData`、`packages/providers`、`packages/nodeShared`、`packages/nodes/audioGenerationNode`、`packages/workbench`、`apps/gateway`、`apps/sso/server`、`apps/desktop/web`、`apps/desktop/server`、`apps/lite/server`。
  - 生产构建：`apps/gateway` 与 `apps/sso/server` 构建通过；`packages/nodes/audioGenerationNode` `vite build` 因本干净工作树未预编 `packages/musicAudio` WASM（`dist/coda_audio_tools.js`）报错，按单次尝试规则未另编 WASM。
  - Rust 检查（`CARGO_TARGET_DIR=<本机外置卷>/Code/codaWorktrees/targets/musicSource`）：`cargo check --locked -p coda-core -p coda-runtime -p coda-desktop`、`cargo clippy --locked -p coda-core -p coda-runtime -p coda-desktop --all-targets -- -D warnings`、`cargo clippy --locked -p coda-desktop --target aarch64-linux-android -- -D warnings` 全部零错误、零警告；`cargo build --locked -p coda-desktop --bin coda-desktop` 编译通过。
- **隔离本地 E2E 联调（真实 PostgreSQL 16 + 真实 SSO + 真实网关 + 本地 S3 桩 + 本地音乐上游桩，测完已全量清理）**：
  - `m001`–`m045MusicDirectSources` 迁移全量执行成功；网关以最小权限角色 `codaGateway` 通过 `assertLeastPrivilege` 启动。
  - 全部 10 项网关场景实测通过：① `/v1/models` 精确下发 `cover`/`vocal_separation`/`mashup` `upload: true, work: false` 且 `music-music3-generate` `upload: false`；② WAV 上传返回 201 `msrc_*` 且无 URL/桶/键泄露，私有 S3 桩匿名 GET 返回 403；③ 同 `request_id` 同内容重放返回 200 同 ID，不同内容返回 409，`/v1/music/sourceRequests/:requestId` 与 `/v1/music/sources/:sourceId` 查询 200；④ 非音频 415、601 秒 WAV 422、伙伴 `source_upload` / 手工 `audio_url` / 缺失 `direct_source` 均 400 且余额零变动、零 `held` 预扣、零 `unknown` 记录；⑤ 跨用户访问 `GET`/`DELETE` 返回 404、跨用户提交任务返回 400 + `X-Partner-No-Charge: true` 且零扣分；⑥ `cover` 任务提交成功，上游桩收到 `audio_url`（`X-Amz-Expires=21600`）并从 S3 桩拉回精确一致 SHA-256 的 WAV，24 小时租约已落库，`sealedTask`/`telemetry` 与客户端响应无预签名 URL，查询任务成功并精确结算 0.46 积分；⑦ `vocal_separation` 分轨提取端到端通过；⑧ `mashup` 2 份 `direct_sources` 正确发送 `audio_urls`（2 项）并拉回两份精确 WAV；⑨ 删除已续租来源保持 S3 对象且立即禁新任务引用，删除未续租来源立即清除 S3 对象；⑩ 每小时 20 次上限第 21 次返回 429 + `Retry-After`。
  - 首轮修复后补测 6 项全通过（本地 S3 桩 + 本地音乐/站点上游桩）：① 无声明模型带 `direct_source` 返回 400 + `X-Partner-No-Charge: true`，余额零变动、零 `held`、零 `unknown`、零上游调用；② 跨用户引用 `msrc_` 返回 404 `source_not_found` + `X-Partner-No-Charge: true`，零扣分零锁分；③ 站点租户 `siteA` 内联旧 `spec.music.sources.upload: false` 的精确模型在 `/v1/models` 正确投影 `upload: true, work: false` 且完成直连 `cover` 提交（上游桩拉回精确 WAV）；④ 单用户并发上限 2 时第 3 个流式上传在未读完正文前即时返回 429 + `Retry-After`，中断前两路后槽位正常释放、后续上传 201；⑤ 产物地址指向私有音乐 S3 Origin 时即使出现在渠道 `downloadOrigins` 中也被 `validateDownloadUrl` 拦截返回 502；⑥ `cover` 与 `vocal_separation` 端到端回归通过。
- **未实测项**：
  - 桌面开发入口实测：按 `apps/desktop/shell/scripts/dev.ts` 与临时 `CODA_DEV_ROOT`、临时 `HOME` 拉起时，因覆写 `HOME` 未透传 `RUSTUP_HOME`/`CARGO_HOME` 导致子进程 `cargo run` 报 rustup 未选定工具链而退出；按单次尝试规则未重试，未在真实桌面开发窗口完成连线音频端到端提交（已核实运行中的 `~/Applications/Coda Bot.app` PID 84646 未受影响）。
  - `packages/nodes/audioGenerationNode` `vite build`：干净工作树未预编译 `packages/musicAudio` WASM（缺少 `dist/coda_audio_tools.js`），已跳过（`vue-tsc --noEmit` 通过）。
  - 真实 Cloudflare R2 私有桶、线上 AITREEZ（`-03-aitreez`）公网预签名拉取、真实付费翻唱/分轨，以及 Windows / Linux / Android 真机均未实测（本地 `<合作方测试栈>` 上游站点 的 `ValidatePublicSourceURL` 拒绝回环地址，上游拉取与存储均由本地桩验证）。
- **已知限制（只记录，不改）**：
  1. 时长未知的音频（如流式 FLAC/OGG、缺少 `mvhd` 的 M4A）不受 600 秒静态时长校验约束，若上游按时长拒绝会按非伙伴无 `no_charge` 规则结算为 `unknown`；
  2. 全局 10 GiB 活跃量不是跨用户原子判定，高并发下最多可超出约 160 MiB（8 并发 × 20 MiB），且三租户共享，约 100 个满载账号即可占满；
  3. 删除与上传竞态或 `remove()` 存储故障可能残留孤儿对象，由 R2 7 天生命周期规则兜底清理；
  4. `reconcile` 主循环若在任务对账阶段抛错，会跳过本周期的过期来源清理（下一分钟重试）；
  5. 蓝绿切换过渡期若两个网关槽短暂同时运行，进程内并发上传上限（单用户 2 / 全局 8）会临时翻倍；
  6. 预扣积分之后上游仍可能拒绝来源 URL（例如外网 DNS 抖动），会结算为 `unknown` 留待人工核对（已写入 §5 对账注意事项）；
  7. Rust 桌面端读取工作区音频时 `symlink_metadata` 检查与 `File::open` 之间存在 TOCTOU 窗口（与既有实现一致，可利用性极低）；
  8. 网关 `CODA_GATEWAY_MUSIC_S3_ENDPOINT` 仅做字面主机名与端口合规校验，启动时不解析 DNS（由运维配置保障）；
  9. Rust 桌面端本地预检对 MP3/ADTS AAC 仅做魔数与大小校验，精确时长由网关 `musicAudioInspect.ts` 把关；
  10. Android（`apps/desktop/server`）暂未接入网关直连来源，记为后续。
  11. 第 2 轮审查签收后只记录不改：开启 `CODA_GATEWAY_MUSIC_S3_VIRTUAL_HOSTED_STYLE` 时，Bun 生成的虚拟主机风格地址（主机已含桶名、路径为 `/<key>`）会被 `assertValidUpstreamSourceUrl` 按路径风格判定而全部拒绝（503 `storage_presign_invalid`，发生在预扣前，不扣费）。生产 R2 使用路径风格，部署时必须保持路径风格；修复前不得开启该变量。
  12. 只在 multipart 表单字段里带 `request_id`、不带 `Idempotency-Key` 请求头的幂等重放，在每小时配额已满时会先被快速拒绝为 429；自家 Rust 客户端同时发送请求头，不受影响。第三方客户端做幂等重放须带 `Idempotency-Key`。
  13. 已登记代码档案的模型，`upload` 只按档案的 `directSource` 与全局开关计算，后台声明里的 `upload:false` 不再生效；要关闭直连只能用 `CODA_GATEWAY_MUSIC_SOURCE_ENABLED` 全局开关（为让站点租户已保存的内联声明不屏蔽直连所做的取舍）。

