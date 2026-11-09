# 工作台操作（`@coda/tool-canvas`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"tool"` |
| `name` | `"canvas"` |
| 包名 | `@coda/tool-canvas` |
| `displayName` | `"工作台操作"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]`（工具插件不在 `build.ts` 声明，固定为桌面后端） |
| `components` | `addNode`、`moveNodes`、`renameNodes`、`nodeTools`、`connectNodes`、`deleteEdges`、`selectNodes`、`arrangeCanvas`、`fitCanvas` 均映射至 `src/nodeFocusCard.vue`（`configComponent: false`） |
| 构建产物与运行目录 | `build/tools/canvas.tool.js` / `data/tools/canvas.tool.js` |

## 功能职责

通过 `context.canvas` 操作当前对话绑定的激活工作台，提供工作台分页读取、新增/切换/重命名工作台、批量增删改节点与连线、自动排列布局、视口定位，以及调用节点注册的 `node:<functionName>` 业务函数。

## 接口与能力

当本轮存在 `context.canvas` 时，按 `./src/runtime.ts`（公开导出为 `@coda/tool-canvas/runtime`）的 `canvasOperations` 注册 17 个顺序执行工具：

- **五个分页读取工具（单次响应上限 `64 KiB`，支持 `hasMore` / `nextCursor`）**：
  - `getCanvas`：读取激活工作台概览，可选 `include: ["canvases", "nodeTypes"]`。
  - `findCanvasNodes`：按 `query`、`types`、`selectedOnly` 筛选节点（每页默认 `30`、最多 `100`，每次最多扫描 `2000` 个节点）。
  - `getCanvasNodes`：按最多 `20` 个去重 `nodeIds` 读取投影字段（`label`、`type`、`position`、`ports`、`data`、`outputs`），支持 `dataKeys` 及沿 `path` 以 `textOffset`/`textLimit` 或 `valueOffset`/`valueLimit` 分段读取大值。
  - `getCanvasEdges`：分页读取 `nodeIds` 关联或全图的连线（`direction: "incoming" | "outgoing" | "both"`）。
  - `getNodeTools`：按最多 `20` 个去重 `nodeIds` 查询节点实际注册的函数完整 JSON Schema。
- **十二个工作台变更与执行工具**：
  - 工作台管理：`addCanvas`、`switchCanvas`、`renameCanvas`。
  - 节点与连线批量操作：`addNode`、`deleteNodes`（最多 64 个）、`moveNodes`（最多 64 个）、`renameNodes`（最多 64 个）、`connectNodes`（最多 64 条）、`deleteEdges`（最多 64 条）、`selectNodes`。
  - 布局与视口：`arrangeCanvas`（按尺寸与连线自动排列顶层节点）、`fitCanvas`。
  - 节点函数执行：`nodeTools`（传入 `{ nodeId, name: "node:...", args }`，不受 64 KiB 读取限制）。

## 配置规则

- `configRules: []`：本插件无配置项，`validateConfig` 校验配置对象必须为空对象 `{}`。

## 运行环境与边界

- 仅在桌面后端运行；当前轮次没有激活工作台上下文（`!context.canvas`）时 `createTools` 返回空数组 `[]`。
- 所有工作台修改均通过前端活动 Vue Flow 实例执行并等待工作台保存完成，禁止直接读写工作台 JSON 文件绕过校验。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/tools/canvas typecheck
bun run --cwd packages/tools/canvas build
```

开发模式下设置 `NODE_ENV=dev` 构建会自动复制同步至 `data/tools/canvas.tool.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
