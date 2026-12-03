# 工作台节点文档扩展（`@coda/ext-canvas-node`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"ext"` |
| `id` | `"ext-canvasNode"` |
| 包名 | `@coda/ext-canvas-node` |
| `displayName` | `"工作台节点"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop", "web"]` |
| `resourceKind` / `extensions` | `"canvasNode"` / `[]` |
| 全局导出与构建产物 | `window.codaExts["ext-canvasNode"]` / `build/ext/ext-canvasNode.umd.js`（开发同步至 `data/ext/`） |

## 功能职责

在文档页（Dockview）标签中展示原工作台节点的上槽位、内容和下槽位，复用该工作台节点的唯一运行实例与生成状态。

## 接口与能力

- `resourceKind: "canvasNode"`，`extensions: []`（不关联普通文件后缀，专门承载 `context.resource.kind === "canvasNode"` 的工作台节点资源）。
- 组件接收 `context: ExtContext`，当 `context.active` 激活且存在 `context.mountNode` 时将工作台节点挂载到容器元素，在标签失活或组件卸载时调用返回的释放函数归还节点视图。

## 配置规则

- `configRules: []`（未声明配置项，无扩展设置表单）。

## 运行环境与边界

- `environments` 声明为 `["desktop", "web"]`（`"web"` 仅为清单兼容保留；线上 Web 已移除工作台，当前只在桌面加载）。
- 复用宿主 `window.codaExtHost` 的 Vue 实例，不复制节点状态或新建独立节点实例。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/ext/canvasNode typecheck
bun run --cwd packages/ext/canvasNode build
```

执行 `bun run --cwd packages/ext/canvasNode dev` 或设置 `NODE_ENV=dev` 构建会自动同步至 `data/ext/ext-canvasNode.umd.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
