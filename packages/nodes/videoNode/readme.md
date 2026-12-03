# 视频节点（`@coda/node-video`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"node"` |
| `name` | `"videoNode"` |
| 包名 | `@coda/node-video` |
| `displayName` | `"视频"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop", "web"]` |
| 全局导出与构建产物 | `window.codaNodes.videoNode` / `build/nodes/videoNode.umd.js`（开发同步至 `data/nodes/`） |

## 功能职责

在工作台中导入、播放本地视频素材（非空且不超过 `100 MB`），提供当前帧/首帧/尾帧截取为图片节点，以及在桌面宿主下提取音轨、分离音视频、截取片段与一键创建逐帧拉片节点，并将视频作为 `VIDEO` 参考输出给下游节点。同时公开导出 `./videoPlayer` 与 `./videoActions` 供其他节点复用。

## 接口与能力

1. **连接端口（`handles`）**：
   - `video`（`source`，`"VIDEO"`）：输出当前视频素材 `{ url, mimeType }`。
2. **注册的节点函数（`nodeTools.register`）**：
   - `setVideo`：接收工作区相对路径 `path` 与 `mimeType`（`/^video\/[a-zA-Z0-9.+-]+$/`），校验文件存在且大小不超过 `100 MB` 后设为当前节点的 `VIDEO` 输出。

## 配置规则

- `configRules: []`：本节点无独立配置项。

## 运行环境与边界

- `environments` 声明为 `["desktop", "web"]`（`"web"` 仅为清单兼容保留；线上 Web 已移除工作台，当前只在桌面加载）：视频上传、播放、提供 `VIDEO` 输出以及浏览器 `<video>` + `<canvas>` 截取当前帧/首帧/尾帧在桌面端运行；“提取音轨”“分离音视频”“截取片段”调用宿主本地 FFmpeg（`/api/ffmpeg/execute`），原视频文件始终保留。
- 截帧与分离产物节点依赖对应的 `imageNode`、`audioNode`、`frameAnalysisNode` 插件启用状态。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/nodes/videoNode typecheck
bun run --cwd packages/nodes/videoNode build
```

执行 `bun run --cwd packages/nodes/videoNode dev` 或设置 `NODE_ENV=dev` 构建会自动同步至 `data/nodes/videoNode.umd.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
