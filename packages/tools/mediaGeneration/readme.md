# 媒体生成（`@coda/tool-media-generation`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"tool"` |
| `name` | `"mediaGeneration"` |
| 包名 | `@coda/tool-media-generation` |
| `displayName` | `"媒体生成"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]`（工具插件不在 `build.ts` 声明，固定为桌面后端） |
| `components` / `configComponent` | `[]` / `false` |
| 构建产物与运行目录 | v2（桌面）：`build/toolsV2/mediaGeneration.tool.js` / `data/toolsV2/`；v1（Android）：`build/tools/mediaGeneration.tool.js` / `data/tools/` |

## 功能职责

让 Agent 查询宿主当前已配置且允许使用的媒体模型，按要求生成图片、视频、音频或提交与查询音乐任务，并将生成的媒体文件保存到当前工作区。

## 接口与能力

`createTools({ media, config })` 根据配置开关与 `context.media` 能力动态注册工具（请求 Schema 定义于 `./src/runtime.ts` 并经 `@coda/tool-media-generation/runtime` 导出）：

- **模型与通用任务查询**：
  - `listMediaModels`：查询当前已开启生成类型对应的媒体模型目录，返回 `modelId`、类型、模式及支持的尺寸、比例、时长、分辨率、音色与 `music` 能力。
  - `getMediaStatus`：按原 `requestId` 只读查询图片、视频或音频任务状态，不重新提交。
- **媒体生成工具（顺序执行 `executionMode: "sequential"`，分别受三个配置开关控制）**：
  - `generateImage`（当 `allowImage: true` 时启用）：根据提示词和可选工作区参考图、比例、尺寸生成图片。
  - `generateVideo`（当 `allowVideo: true` 时启用）：根据提示词和可选工作区图片、视频、音频、首尾帧及模式、时长、分辨率、声音选项生成视频。
  - `generateAudio`（当 `allowAudio: true` 时启用）：根据文本或提示词及可选工作区参考图片、音频生成音频。
- **音乐任务与来源工具（当 `allowAudio: true` 且存在 `media.music` 时启用）**：
  - 任务管理：`generateMusic`（覆盖「音乐与音频创作」「词曲辅助」「改编与续写」「人声与分轨」4 大分类 / 15 类操作，按模型 `music` 能力校验输入并绑定 `requestId` 提交；SunoAPI `-3` 模型 `generate` 的 `simple` 模式支持 1–5 段上传音频、`custom` 模式标题可选；声明 `simpleMode: true` 的 `speech` 模型如 `music-speech-3` 支持 `simple`/`custom` 双模式）、`getMusicStatus`、`recoverMusic`、`stopMusic`。
  - 来源操作：`getMusicConnection`、`listMusicWorks`、`createMusicUpload`、`sendMusicUpload`、`getMusicUpload`、`removeMusicUpload`、`resolveMusicBilibili`、`extractMusicBilibili`。

## 配置规则

| 字段 (`field`) | 控件类型 (`type`) | 标题 (`title`) | 默认值 (`value`) | 校验与说明 |
| --- | --- | --- | --- | --- |
| `allowImage` | `switch` | `允许 AI 生成图片` | `true` | 控制是否注册 `generateImage` 及在 `listMediaModels` 中返回图片模型 |
| `allowVideo` | `switch` | `允许 AI 生成视频` | `true` | 控制是否注册 `generateVideo` 及在 `listMediaModels` 中返回视频模型 |
| `allowAudio` | `switch` | `允许 AI 生成音频` | `true` | 控制是否注册 `generateAudio`、音乐工具及在 `listMediaModels` 中返回音频/音乐模型 |

## 运行环境与边界

- 仅在桌面后端运行，依赖宿主注入的 `context.media`；若三个开关全部关闭或不存在 `context.media`，`createTools` 返回空数组 `[]`。
- 引用素材的 `path` 必须为当前工作区内已存在的相对路径；生成结果写入工作区 `assets/generated/`（或指定输出目录），并在返回文本中输出 `工作区文件：<path>` 供资料库登记。请求结果未确认时保留原 `requestId` 查询，禁止重复提交消耗算力。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/tools/mediaGeneration typecheck
bun run --cwd packages/tools/mediaGeneration build
```

开发模式下设置 `NODE_ENV=dev` 构建会自动复制同步至 `data/tools/mediaGeneration.tool.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
