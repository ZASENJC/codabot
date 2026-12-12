# 文件节点（`@coda/node-file`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"node"` |
| `name` | `"fileNode"` |
| 包名 | `@coda/node-file` |
| `displayName` | `"文件"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]` |
| 全局导出与构建产物 | `window.codaNodes.fileNode` / `build/nodes/fileNode.umd.js`（开发同步至 `data/nodes/`） |

## 功能职责

在工作台画布中承载 Word、Excel、PDF、PPT、OpenDocument、RTF、EPUB 与 CSV 等文档文件（非空且不超过 `100 MB`），展示格式图标、文件名、文件大小与修改时间，提供 `FILE` 参考输出供下游文本节点及支持文件参考的 AI 生成节点使用；缩略图仅持有原生文档只读预览引用。双击卡片或在顶部工具栏点击「打开」时，优先在 Work 文件面板打开，当前格式尚无已启用文件扩展查看器时回退使用系统默认应用打开。

## 接口与能力

1. **连接端口（`handles`）**：
   - `out`（`source`，`"FILE"`）：输出当前文档文件 `{ url, mimeType }`，相对路径位于 `assets/<nodeId>/<file>` 或工作区既有文件。
2. **注册的节点函数（`nodeTools.register`）**：
   - `setFile`：接收工作区相对路径 `path`（必填）、可选 `mimeType` 与 `fileName`，校验文件存在且非空、不超过 `100 MB` 后设为当前节点的 `FILE` 输出。

## 配置规则

- `configRules: []`：本节点无独立配置项。

## 运行环境与边界

- `environments` 声明为 `["desktop"]`，仅在桌面工作台加载，不进线上 Web。
- 卡片仅按需读取文件元数据（大小与修改时间），不将大文档正文预载入页面内存；下载操作按需流式读取。
- 文件读写经 `useNode().files` 固定在当前工作区；替换文件不删除可能被副本引用的旧资产文件，删除节点时按宿主撤销保留策略处理节点目录。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/nodes/fileNode typecheck
bun run --cwd packages/nodes/fileNode build
```

执行 `bun run --cwd packages/nodes/fileNode dev` 或设置 `NODE_ENV=dev` 构建会自动同步至 `data/nodes/fileNode.umd.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
