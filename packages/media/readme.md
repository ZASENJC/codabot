# 媒体生成与任务模块（`@coda/media`）

`@coda/media` 提供跨端共享的图片、视频、语音与音乐生成协议类型、参数校验、生成编排、媒体结果解码，以及客户端任务轮询与传输适配。

## 公开入口

| 入口 | 源文件 | 职责 |
| --- | --- | --- |
| `@coda/media/types` | `src/types.ts` | `MediaModel`、纯 `modelId` 的 `MediaGenerationRequest`、`MusicGenerationRequest`、`MediaStorage` / `MediaOutput` 存储接口，以及 `hasMediaModelPrice`、`buildModelPricingRows`、`estimateMediaPrice` 定价计算函数 |
| `@coda/media/validation` | `src/validation.ts` | 图片、视频、音频与音乐生成请求的 Zod 校验（`imageGenerationSchema`、`videoGenerationSchema`、`audioGenerationSchema`、`musicGenerationSchema` 及云端输入变体），强制工作区内相对路径与参考数量上限 |
| `@coda/media/assets` | `src/assets.ts` | `maxMediaSize`（100 MiB）、MIME 别名归一 `normalizeMediaMime`、文件头魔数识别 `detectMimeType`、受支持格式判定 `isSupportedMediaMime`，以及 URL / Base64 / 二进制结果解码与受控下载 `decodeMediaAsset` |
| `@coda/media/generation` | `src/generation.ts` | `createMediaGenerator`：顺序读取参考素材、调用宿主注入的 `MediaProvider`（图片/视频/音频/音乐）、校验解码生成结果并经 `MediaOutput` 保存，异常时调用 `rollback()` 回滚本次输出 |
| `@coda/media/client` | `src/client.ts` | `createMediaClient`、`createMusicClient` 及工作区（`/api/ai/media/*`）与云端（`/api/cloud/tasks/*`）传输适配器，负责单次提交、批量状态轮询、90 秒临时断线容忍、只查恢复与取消 |

## 职责与边界

- **内部依赖**：`@coda/i18n`、`@coda/music`、`@coda/providers`（及 `zod`）。
- **使用方**：`apps/lite/server`、`apps/desktop/web`（移动端工作台用 `@coda/media/validation`）、`@coda/music-server`、`@coda/nodes-scaffold`、`@coda/tools-scaffold`、`@coda/node-audio-generation`。桌面 `/api/ai/media/*` 任务引擎与原生 `mediaGeneration` 工具在 Rust 宿主（`crates/codaRuntime/src/media/`、`crates/codaRuntime/src/builtinTools/mediaGeneration.rs`）。
- **明确不做**：
  - 不解析本机绝对路径，也不直接读写本地磁盘或 S3；参考素材读取与生成产物落盘全部通过宿主注入的 `MediaStorage` 完成。
  - 不持有或管理上游凭据或用户会话；生成请求只使用纯 `modelId`，不包含供应商选择或工作台节点状态。
  - 客户端（`src/client.ts`）不依赖 Vue、Pinia 或工作台；`scope`（工作区目录或云端项目 ID）仅作为传给 `MediaTaskTransport` / `MusicTaskTransport` 的隔离键，本身不构成鉴权。
  - 提交失败或任务处于 `unknown` 状态时不自动重发生成请求；`resume` / `wait` 只查询既有任务。

## 常用命令

```bash
bun --cwd packages/media run typecheck
```

## 相关文档

- [AGENTS.md · 工程清单与工程位置](../../AGENTS.md#工程清单与工程位置详见-docscrossdevicehandoffmd)
- [双端模块边界 · 当前共享边界](../../docs/moduleBoundaries.md#当前共享边界)
- [跨端工程交接与最终模型边界](../../docs/crossDeviceHandoff.md)
