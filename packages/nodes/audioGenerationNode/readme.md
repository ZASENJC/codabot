# 音频生成节点（`@coda/node-audio-generation`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"node"` |
| `name` | `"audioGenerationNode"` |
| 包名 | `@coda/node-audio-generation` |
| `displayName` | `"音频生成"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]` |
| 全局导出与构建产物 | `window.codaNodes.audioGenerationNode` / `build/nodes/audioGenerationNode.umd.js`（开发同步至 `data/nodes/`） |

## 功能职责

提供「语音合成」「音乐创作」「画面配乐」与「模板」标签页：语音合成模式在未选模型时优先选 `seedAudio` 供应商的模型，支持无限文本、最多 1 个图片或音频参考及最多 1 个视频参考（自动带入视频时长）；音乐创作模式按 4 大分类（「音乐与音频创作」「词曲辅助」「改编与续写」「人声与分轨」）与模型目录能力提供 15 类音乐操作及司凤化（V6 系列）模板，其中 SunoAPI `-3` 创作模型的灵感模式支持 1–5 段来源音频、`music-speech-3` 支持灵感/文稿双模式，翻唱与续写来源音频前端与网关均限制 ≤ 8 分钟（480 秒，其余 ≤ 600 秒）；连接图片或视频后自动切换至「画面配乐」模式，使用 Gemini 视觉模型（默认 `gemini-3.8-flash-high`）分析画面并填写音乐草稿。生成结果支持试听、下载、音频编辑、格式转换、变速变调与频谱查看；音乐任务返回多首（如两首）时，每首卡片单独提供「下载音频」与「下载封面」（有封面时）按钮。下载文件名取歌名（含分轨名），没有歌名时取节点名，同名的多首带卡片序号（如 `夏日海风-1.mp3`、`夏日海风-1-封面.jpg`），并去掉系统不允许的字符；顶部工具栏的下载按钮对当前输出使用同一命名，桌面端仍弹出保存对话框可再改名。

## 接口与能力

1. **连接端口（`handles`）**：
   - `in`（`target`，`["IMAGE", "VIDEO", "AUDIO", "STRING"]`）：图片或音频合计最多 1 个，视频最多 1 个，文本数量不限。
   - `audio`（`source`，`"AUDIO"`）：输出当前选中的生成语音、歌曲或分轨音频 `{ url, mimeType }`。
   - `text`（`source`，`"STRING"`）：输出当前选中的歌词或文本版本。
2. **注册的节点函数（`nodeTools.register`）**：
   - 语音生成：`getConfig`、`setConfig`、`setPrompt`、`generateAudio`，以及 `@coda/node-shared` 注入的 `getGenerationStatus`、`cancelGeneration`。
   - 音乐与配乐：`getMusicConfig`、`setMusicConfig`、`analyzeVisualForMusic`、`generateMusic`、`getMusicStatus`、`recoverMusic`、`stopMusic`。

## 配置规则

- `configRules: []`：本节点无独立插件配置表单，模型与音频/音乐任务通过宿主媒体接口调用。

## 运行环境与边界

- `environments` 声明为 `["desktop"]`：音乐身份与来源操作调用桌面本机 `/api/desktop/account/*` 与 `/api/ai/music/*`，且视频无法在浏览器解码时回退使用宿主 FFmpeg 抽帧，因此仅在桌面端提供。
- 音乐模型选择器打开时刷新账号和离线模型，按当前操作过滤。语音合成仅使用离线自定义供应商（见 [媒体兼容层规范](../../../docs/mediaCompatibilityLayer.md)）。
- Vue、`@vue-flow/core`、`element-plus` 从宿主 `window.codaNodeHost` 复用。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/nodes/audioGenerationNode typecheck
bun run --cwd packages/nodes/audioGenerationNode build
```

执行 `bun run --cwd packages/nodes/audioGenerationNode dev` 或设置 `NODE_ENV=dev` 构建会自动同步至 `data/nodes/audioGenerationNode.umd.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`

添加人声时显示排除风格的字符数。任务栏根据提交时的草稿提示如何精简参数；普通 502 不推断具体原因，待查询任务先核对原任务。
