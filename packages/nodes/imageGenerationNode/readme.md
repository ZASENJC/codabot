# 图片生成节点（`@coda/node-image-generation`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"node"` |
| `name` | `"imageGenerationNode"` |
| 包名 | `@coda/node-image-generation` |
| `displayName` | `"图片生成"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop", "web"]` |
| 全局导出与构建产物 | `window.codaNodes.imageGenerationNode` / `build/nodes/imageGenerationNode.umd.js`（开发同步至 `data/nodes/`） |

## 功能职责

根据提示词及可选的图片、文本参考调用图像模型生成图片，支持按模型能力选择分辨率（`size`）与画幅比例（`ratio`），并支持局部重绘（`inpaint`）、宫格切分、打光、多角度与全景预览等衍生操作。

## 接口与能力

1. **连接端口（`handles`）**：
   - `in`（`target`，`["IMAGE", "STRING"]`）：接收上游图片与文本参考输入。
   - `image`（`source`，`"IMAGE"`）：输出生成的图片 `{ url, mimeType }`。
2. **注册的节点函数（`nodeTools.register`）**：
   - `getConfig`：读取当前节点的模型、分辨率、比例及可选图片模型能力目录。
   - `setConfig`：修改节点的 `modelId`、`size` 或 `ratio`（须来自当前模型目录）。
   - `setPrompt`：修改普通图片生成提示词（支持 `{{ref 1}}` 等参考标记）。
   - `generateImage`：启动后台普通图片生成。
   - `getGenerationStatus`、`cancelGeneration`：由 `@coda/node-shared` 的 `useNodeGeneration` 统一注册，用于查询生成状态或请求停止。

## 配置规则

- `configRules: []`：本节点无独立插件配置表单，图像模型由宿主媒体服务提供。

## 运行环境与边界

- `environments` 声明为 `["desktop", "web"]`（`"web"` 仅为清单兼容保留；线上 Web 已移除工作台，当前只在桌面加载）。
- 生成结果保存至当前工作区 `assets/generated/<assetId>.<ext>`；局部重绘、宫格切分、打光、多角度与全景组件复用 `@coda/node-image` 的公开子路径导出。
- 线上账号的模型网关当前只开放文本模型，模型列表为空时节点提示在「设置 → 模型供应商」添加离线自定义供应商（见 [媒体兼容层规范](../../../docs/mediaCompatibilityLayer.md)）。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/nodes/imageGenerationNode typecheck
bun run --cwd packages/nodes/imageGenerationNode build
```

执行 `bun run --cwd packages/nodes/imageGenerationNode dev` 或设置 `NODE_ENV=dev` 构建会自动同步至 `data/nodes/imageGenerationNode.umd.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
