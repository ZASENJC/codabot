# 音乐领域契约与歌词处理（`@coda/music`）

`@coda/music` 提供前后端共用的音乐生成操作定义、模型能力与请求参数 Zod 校验、视频画面配乐提示词转换，以及中英日歌词结构格式化、同音/注音替换与司凤化草稿状态管理。

## 公开入口

| 入口 | 源码文件 | 职责 |
| --- | --- | --- |
| `@coda/music` | `./src/index.ts` | 汇总导出 `./src/catalog.ts`（`musicProfiles`、`musicBoundVersions`、`isV6MusicModel`、`getDirectMusicCapabilities`、`resolveDirectMusicUpload`）、`./src/operations.ts`、`./src/validation.ts`、`./src/vision.ts` 与 `./src/types.ts` |
| `@coda/music/types` | `./src/types.ts` | `MusicOperation`、`MusicDraft`、`MusicSource`、`MusicModelCapabilities`、`MusicInput` 类型定义 |
| `@coda/music/operations` | `./src/operations.ts` | 4 大功能分类 `musicCategories`、15 类音乐操作定义 `musicOperations`、中文说明 `musicOperationDescriptions`、`getMusicOperationMeta`、V6 档位元数据 `musicVersionTiers` / `resolveMusicVersionTier` 与分轨名称 `stemNames` / `stemLabels` |
| `@coda/music/validation` | `./src/validation.ts` | `musicDraftSchema`、`musicModelCapabilitiesSchema`、`musicInputSchema`、`musicInputForModelSchema`、`resolveMusicVariant`、`pairMusicModels`、`buildMusicInput`、`matchStemName` |
| `@coda/music/vision` | `./src/vision.ts` | Gemini 视觉模型筛选、画面配乐提示词构造 `buildVisionMusicPrompt`、JSON 结果解析 `parseVisionMusicResponse` 与草稿回填 `applyVisionToMusicDraft` |
| `@coda/music/lyrics` | `./src/lyrics/index.ts` | 歌词段落识别与格式化 `formatLyrics`（`format.ts`）、中文同音字/拼音替换（`homophone.ts`、`chineseData.ts`）、日文假名/罗马音与同音词替换（`japanese.ts`）、歌词处理流水线 `prepareLyrics` 与 `applySifengTemplate`（`pipeline.ts`）及司凤预设 `sifengStylePresets`（`sifeng.ts`） |
| `@coda/music/sifengDraft` | `./src/sifengDraft.ts` | 司凤化草稿状态机（`createSifengDraftState`、`enableSifeng`、`disableSifeng`、`refreshSifeng`、`editSifengLyrics`、`setSifengMode`、`setSifengPreset`、`loadSifengSample`） |

此外，`./assets/lyrics/` 存放中文与日文读音、同音词及转移代价矩阵词典文件（`pool.txt`、`pinyin.txt`、`jaHomophones.txt`、`jaReadingsV1.txt`、`jaCostsV1.bin`），桌面打包时复制为 `lyrics` 资源，经宿主 `GET /api/ai/music/lyrics/<文件名>` 按需读取。

## 职责与边界

- **内部依赖**：仅依赖 `zod`，不依赖任何 `@coda/*` 包。
- **使用方**：`apps/lite/server`、`apps/desktop/web`、`packages/musicServer`、`packages/media`、`packages/providers`、`packages/nodeShared`、`packages/nodes/audioGenerationNode`。Rust 宿主 `crates/codaRuntime/src/media/musicCatalog.rs` 对照 `catalog.ts`、`operations.ts`、`validation.ts` 镜像实现，登记规则见 [AGENTS.md](../../AGENTS.md#在线身份与模型网关接入边界)「兼容层适配器登记」。
- **模型别名**：目录中的带渠道后缀别名仅在对应基础模型（`music-*-3`）已登记时复用其操作、参数和固定版本；能力声明与请求始终保留完整模型 ID。其他未知别名不推断能力。桌面音乐列表、Coda 生成前选模型和司凤化筛选共用这份登记。
- **明确不做**：
  - 不发起网络请求、不直接读写文件系统，也不依赖浏览器或 Node/Bun 专属全局对象。
  - 外置词典资源通过调用方注入的 `LyricsAssetFetcher` 加载，不在包内硬编码磁盘或 HTTP 路径。
  - 不接受手工传入的 `audioUrl` / `audioUrls` 音频地址（在 `buildMusicInput` 中直接拒绝）。

## 常用命令

```sh
bun run --cwd packages/music typecheck
```

## 相关文档

- [AGENTS.md · 模块边界](../../AGENTS.md#模块边界)
- [双端模块边界（`docs/moduleBoundaries.md`）](../../docs/moduleBoundaries.md)
- [媒体兼容层规范（`docs/mediaCompatibilityLayer.md`）](../../docs/mediaCompatibilityLayer.md)
