# 视频生成节点（`@coda/node-video-generation`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"node"` |
| `name` | `"videoGenerationNode"` |
| 包名 | `@coda/node-video-generation` |
| `displayName` | `"视频生成"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop", "web"]` |
| 全局导出与构建产物 | `window.codaNodes.videoGenerationNode` / `build/nodes/videoGenerationNode.umd.js`（开发同步至 `data/nodes/`） |

## 功能职责

根据提示词与参考素材（文本、图片、视频、音频）调用视频模型生成视频，支持模型声明的文生视频、单图、首尾帧及多模态参考模式，并支持播放、把当前帧/首帧/尾帧截取为图片节点或创建逐帧拉片节点。

## 接口与能力

1. **连接端口（`handles`）**：
   - `in`（`target`，`["IMAGE", "VIDEO", "AUDIO", "STRING"]`）：接收图片、视频、音频和文本参考输入。
   - `video`（`source`，`"VIDEO"`）：输出生成的视频 `{ url, mimeType }`。
2. **注册的节点函数（`nodeTools.register`）**：
   - `getConfig`：读取当前配置、可选视频模型能力及适配当前引用的模式与 `durationResolutionMap`。
   - `setConfig`：修改节点的 `modelId`、`duration`、`resolution`、`mode` 或 `generateAudio`。
   - `setPrompt`：修改视频生成提示词（支持 `{{ref 1}}` 等参考标记）。
   - `generateVideo`：启动后台视频生成。
   - `getGenerationStatus`、`cancelGeneration`：由 `@coda/node-shared` 的 `useNodeGeneration` 统一注册，用于查询生成状态或请求停止。

## 配置规则

- `configRules: []`：本节点无独立插件配置表单，视频模型由宿主媒体服务提供。

## 运行环境与边界

- `environments` 声明为 `["desktop", "web"]`（`"web"` 仅为清单兼容保留；线上 Web 已移除工作台，当前只在桌面加载）。
- 播放器与操作栏复用 `@coda/node-video/videoPlayer` 与 `@coda/node-video/videoActions`；视频画面截帧需启用 `imageNode` 插件。
- 线上账号的模型网关当前只开放文本模型，模型列表为空时节点提示在「设置 → 模型供应商」添加离线自定义供应商（见 [媒体兼容层规范](../../../docs/mediaCompatibilityLayer.md)）。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/nodes/videoGenerationNode typecheck
bun run --cwd packages/nodes/videoGenerationNode build
```

执行 `bun run --cwd packages/nodes/videoGenerationNode dev` 或设置 `NODE_ENV=dev` 构建会自动同步至 `data/nodes/videoGenerationNode.umd.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
