# 逐帧拉片节点（`@coda/node-frame-analysis`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"node"` |
| `name` | `"frameAnalysisNode"` |
| 包名 | `@coda/node-frame-analysis` |
| `displayName` | `"逐帧拉片"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]` |
| 全局导出与构建产物 | `window.codaNodes.frameAnalysisNode` / `build/nodes/frameAnalysisNode.umd.js`（开发同步至 `data/nodes/`） |

## 功能职责

通过本地镜头切点检测算法（75% RGB 空间差异 + 25% 平滑色彩直方图差异，支持 `Adaptive` 与 `Content` 模式）分析输入视频，按切点提取每个镜头的中间关键帧（JPG）、分镜视频片段（H.264/AAC MP4）和第一条原音轨（M4A），并在工作台中生成对应的图片、视频、音频节点分组；可选开启 AI 辅助拉片（单次最多处理 200 个镜头，填写最多 2000 字分析重点）生成逐镜头景别/角度/运动说明与全片总结报告。

## 接口与能力

1. **连接端口（`handles`）**：
   - `in`（`target`，`"VIDEO"`）：接收上游视频素材输入；无右侧 `source` 端口，拆分出的关键帧、视频片段和音轨直接创建为工作台中的独立素材节点。
2. **拉片报告与导出**：
   - 在节点上槽“查看结果”打开拉片报告预览各镜头关键帧、片段与 AI 分析，并可下载包含切点、参数、文件路径及 AI 描述的拉片清单 JSON。

## 配置规则

- `configRules: []`：本节点无独立插件配置表单，检测模式、阈值、最短镜头（默认 `0.6` 秒）与 AI 辅助开关均在节点底部操作卡片内配置。

## 运行环境与边界

- `environments` 声明为 `["desktop"]`：本地拉片解码（`rawvideo`、`segment`、`libx264`、`aac`）与 AI 参考帧提取强依赖 `useNodeFfmpeg()` 调用桌面宿主 `/api/ffmpeg/execute` 直接处理本地磁盘视频，因此仅在桌面端提供，线上 Web 后端（`apps/lite/server`）不列出且不允许读取本节点。
- 生成独立素材节点需启用对应的 `imageNode`、`videoNode`、`audioNode` 插件。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/nodes/frameAnalysisNode typecheck
bun run --cwd packages/nodes/frameAnalysisNode build
```

执行 `bun run --cwd packages/nodes/frameAnalysisNode dev` 或设置 `NODE_ENV=dev` 构建会自动同步至 `data/nodes/frameAnalysisNode.umd.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
