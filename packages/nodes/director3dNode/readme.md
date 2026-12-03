# 3D 导演台（`@coda/node-director3d`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"node"` |
| `name` | `"director3dNode"` |
| 包名 | `@coda/node-director3d` |
| `displayName` | `"3D导演台"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop", "web"]` |
| 全局导出与构建产物 | `window.codaNodes.director3dNode` / `build/nodes/director3dNode.umd.js`（开发同步至 `data/nodes/`） |

## 功能职责

用文字和参考素材生成三维场景、16 关节低多边形人偶（`mannequin`）动作与镜头轨迹，支持在三维视口中自由取景（WASD 移动、空格上升、Shift 下降、滚轮调焦）、记录关键帧，并将关键帧导出为工作台图片节点（`imageNode`）或将动画录制导出为视频节点（`videoNode`）。

## 接口与能力

1. **连接端口（`handles`）**：
   - `in`（`target`，`["STRING", "IMAGE", "VIDEO"]`）：接收文本、图片和视频参考输入；节点无右侧固定 `source` 端口，导出时直接在工作台中创建图片或视频节点。
2. **节点内 AI 工具循环与人偶协议**：
   - 调用 `useNode().ai.generate({ ..., tools })`，向模型提供节点私有的 `readDocument` / `editDocument` 工具局部编辑草稿（最多 40 轮、10 分钟超时）；这些私有工具不注册到外部 `nodeTools`。
   - 内置人偶 `objType: "mannequin"` 支持 `hips`、`spine`、`neck`、`head`、`leftShoulder`、`leftElbow`、`leftWrist`、`rightShoulder`、`rightElbow`、`rightWrist`、`leftHip`、`leftKnee`、`leftAnkle`、`rightHip`、`rightKnee`、`rightAnkle` 共 16 个关节欧拉角姿态与 `hiddenParts` 隐藏部位。

## 配置规则

- `configRules: []`：本节点无独立插件配置表单。

## 运行环境与边界

- `environments` 声明为 `["desktop", "web"]`（`"web"` 仅为清单兼容保留；线上 Web 已移除工作台，当前只在桌面加载）：三维渲染基于宿主共享的 `three`（`window.codaNodeHost.three`），视频录制基于浏览器原生 `captureStream` 与 `MediaRecorder`（`src/renderMedia.ts`），文件读写经 `useNode().files` 完成。
- 导出关键帧或视频节点需要已启用 `imageNode` 或 `videoNode` 插件。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/nodes/director3dNode typecheck
bun run --cwd packages/nodes/director3dNode build
```

执行 `bun run --cwd packages/nodes/director3dNode dev` 或设置 `NODE_ENV=dev` 构建会自动同步至 `data/nodes/director3dNode.umd.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
