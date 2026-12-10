# 模型协议与媒体兼容层（`@coda/providers`）

`@coda/providers` 定义媒体与文本模型调用协议，并通过 `@coda/providers/compat` 提供图片、视频、语音与音乐固定通用端口契约、模型目录校验及上游多厂商协议兼容转换。

## 公开入口

| 入口 | 源文件 | 职责 |
| --- | --- | --- |
| `@coda/providers` | `index.ts` | 汇总导出 `types.d.ts` 中的媒体请求/产物类型，以及 `@coda/ffmpeg/types` 的 `FfmpegFactory`、`FfmpegCommand` |
| `@coda/providers/types` | `types.d.ts` | `ImageRequest`、`VideoRequest`、`AudioRequest`、`MusicRequest`、`MediaInput`、`MediaAsset`、`MusicAsset`、`MusicResult` 等基础类型 |
| `@coda/providers/compat` | `src/compat/index.ts` | 独立媒体兼容层，汇总导出 `src/compat/{types,catalog,endpoints,imageAdapters,videoAdapters,audioAdapters}.ts` 与 `src/compat/videoChannels/index.ts` |
| `@coda/providers/media/newApi` | `src/media/newApi.ts` | `createNewApiMediaProvider`、`validateNewApiMediaRequest`、`validateMusicModelPair`，封装超时、幂等键、网关与伙伴音乐路径映射、错误脱敏与 HTTP 状态转换 |
| `@coda/providers/chat` | `src/chat.ts` | `completeChat`：非流式文本对话，按模型声明的 `preferredProtocol` / `supportedProtocols` 在 `/v1/chat/completions`、`/v1/responses`、`/v1/messages`（`anthropic-messages`）与 `/v1beta/models/<模型>:generateContent`（`google-generative-ai`）间选路，协议探测结果按模型缓存；经网关时只在明确的端点不支持（免扣费）或 404 `not_found` 时换下一个候选协议；解析网关错误码、`Retry-After` 与 `X-Coda-No-Charge` / `X-Partner-No-Charge`（头值 `1` 或 `true`）免扣费标记，限制 2 MiB 响应体并禁止重定向与自动重试 |

## `@coda/providers/compat` 兼容层组成

- **目录与模型归一**（`src/compat/catalog.ts`、`src/compat/endpoints.ts`）：`modelCatalogEntrySchema` 严格校验文本、图片、视频、音频/音乐目录项；`resolveModelVendor` 与 `resolveUpstreamCompatModel` 归一模型家族与默认能力声明。
- **地址与鉴权上下文**（`src/compat/endpoints.ts`）：定义内部固定通用端口 `fixedCanonicalPorts`。`resolveCompatBaseUrl` 支持在线网关模式（`mode: "site"`，必须显式传入 `origin` 并校验 HTTPS 根地址，不回退内置站点地址，本机调试允许 loopback HTTP）与桌面离线自定义供应商模式（`mode: "custom"`，注入 `baseUrl`、`apiKey`、`endpointStyle` 与 `vendor`）。
- **多家族协议适配**（`src/compat/{imageAdapters,videoAdapters,audioAdapters}.ts`）：先按模型声明校验参数（`assertCompat*Request`），再在统一接口（`unified`）与厂商原生接口（`official`）之间转换 Seedance、海螺 Hailuo、Suno、MiniMax Music、Lyria、Seed Audio、OpenAI Speech 与 OpenAI Images（纯文生图走 `/v1/images/generations` JSON，带参考图或蒙版走 `/v1/images/edits` 二进制 `multipart/form-data`）请求，处理异步轮询、只查恢复（`recoverCompat*`）与产物提取。
- **视频渠道专用适配**（`src/compat/videoChannels/{index,flow2api,botcf,video03}.ts`）：`findVideoChannelAdapter` 与 `listVideoChannelAdapters` 按精确模型 ID 匹配 `flow2api`、`video-botcf01`、`video-03` 渠道规则（带 `@<分组>` 的多分组条目经 `upstreamModelId` 或分组后缀解析真实模型 ID 后匹配适配器，请求体 `model` 仍保留分组条目 ID 供网关路由；已匹配渠道适配器的模型由适配器校验比例参数，通用参考素材 `mode` 支持自动推断与按声明上限包容校验），在提交前拦截上游不支持的参数组合与静默忽略字段。新增或改名视频模型须在 `videoChannels/index.ts` 的唯一登记点 `registrations` 按精确模型 ID 逐个登记（旧 ID 只增不删），并同步 Rust 镜像 `crates/codaRuntime/src/media/videoChannels.rs`（规则见 [AGENTS.md](../../AGENTS.md)「兼容层适配器登记」）。

## 职责与边界

- **内部依赖**：`@coda/ffmpeg`、`@coda/music`（及 `zod`）。
- **使用方**：`@coda/media`、`@coda/music-server`、`@coda/tools-scaffold`、`apps/lite/server`。桌面媒体任务由 Rust 宿主 `crates/codaRuntime/src/media/`（`compat.rs`、`videoChannels.rs`）对照本包实现，改动协议须两侧同步。
- **明确不做**：
  - 不管理用户身份会话、OIDC 流程、自定义供应商凭据存储或 S3/磁盘文件落盘。
  - 出站请求强制 `redirect: "error"`，不跟随重定向；`safeReason` 在对外错误信息中剥离 `sk-`、Bearer 令牌、API Key 与 URL。
  - 上游返回未知状态或缺失必需媒体/文本产物时不猜测为成功，也不自动重发付费请求或静默切换厂商与站点。

## 常用命令

```bash
bun --cwd packages/providers run typecheck
```

## 相关文档

- [AGENTS.md · 模块边界](../../AGENTS.md#模块边界)
- [视频与音频固定通用端口及独立兼容层规范](../../docs/mediaCompatibilityLayer.md)
- [双端模块边界](../../docs/moduleBoundaries.md)
