# 图片节点（`@coda/node-image`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"node"` |
| `name` | `"imageNode"` |
| 包名 | `@coda/node-image` |
| `displayName` | `"图片"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop", "web"]` |
| 全局导出与构建产物 | `window.codaNodes.imageNode` / `build/nodes/imageNode.umd.js`（开发同步至 `data/nodes/`） |

## 功能职责

在工作台中导入、展示本地图片素材（非空且不超过 `100 MB`），提供画笔涂鸦与局部重绘、宫格切分、三维球面/柱面全景取景、光影重打光、多角度镜头派生，并将当前图片作为 `IMAGE` 输出提供给下游节点。

## 接口与能力

1. **连接端口（`handles`）**：
   - `in`（`target`，`"IMAGE"`）：可选来源图片连接端口。
   - `image`（`source`，`"IMAGE"`）：输出当前图片素材 `{ url, mimeType }`。
2. **注册的节点函数（`nodeTools.register`）**：
   - `setImage`：接收工作区相对路径 `path` 与 `mimeType`（`/^image\/[a-zA-Z0-9.+-]+$/`），校验文件存在且不超过 `100 MB` 后设为当前节点的 `IMAGE` 输出。
3. **公开子路径导出（供 `imageGenerationNode` 等复用）**：
   - `./imageInpaint`、`./imagePanorama`、`./imageLighting`、`./imageMultiAngle`、`./imageEditor`、`./imageGridSplit`、`./imageInpaintPrompt`。

## 配置规则

- `configRules: []`：本节点无独立配置项。

## 运行环境与边界

- `environments` 声明为 `["desktop", "web"]`（`"web"` 仅为清单兼容保留；线上 Web 已移除工作台，当前只在桌面加载）。
- 全景取景与多角度视图复用宿主共享的 `three`（`window.codaNodeHost.three`）；局部重绘、打光与多角度生成会创建或联动工作台中的 `imageGenerationNode` 节点。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/nodes/imageNode typecheck
bun run --cwd packages/nodes/imageNode build
```

执行 `bun run --cwd packages/nodes/imageNode dev` 或设置 `NODE_ENV=dev` 构建会自动同步至 `data/nodes/imageNode.umd.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
