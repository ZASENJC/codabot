# 文本节点（`@coda/node-text`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"node"` |
| `name` | `"textNode"` |
| 包名 | `@coda/node-text` |
| `displayName` | `"文本"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop", "web"]` |
| 全局导出与构建产物 | `window.codaNodes.textNode` / `build/nodes/textNode.umd.js`（开发同步至 `data/nodes/`） |

## 功能职责

使用 Markdown 编写、自动保存（工作区节点目录下的 `content.md`）和调用语言模型流式生成正文，支持连接文本、图片、视频与文件参考，可用于剧本、分镜说明或素材分析。同时公开导出 `./markdownPreview`。

## 接口与能力

1. **连接端口（`handles`）**：
   - `in`（`target`，`["VIDEO", "IMAGE", "STRING", "FILE"]`）：接收上游视频、图片、文本与文件参考输入。
   - `text`（`source`，`"STRING"`）：输出节点当前的完整 Markdown 字符串。
2. **注册的节点函数（`nodeTools.register`）**：
   - `setText`：接收 `{ text: string }`，直接更新当前节点的 Markdown 正文输出并持久化到 `content.md`。

## 配置规则

- `configRules: []`：本节点无独立配置项。

## 运行环境与边界

- `environments` 声明为 `["desktop", "web"]`（`"web"` 仅为清单兼容保留；线上 Web 已移除工作台，当前只在桌面加载）。
- 富文本与 Markdown 预览通过脚手架 external 复用宿主 `window.codaTiptapHost` 中的 Tiptap `3.31.3`、`marked` `18.0.13` 与 `dompurify` `3.4.17`；磁盘内容发生外部冲突时提示用户比对并选择保留或重新载入。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/nodes/textNode typecheck
bun run --cwd packages/nodes/textNode build
```

执行 `bun run --cwd packages/nodes/textNode dev` 或设置 `NODE_ENV=dev` 构建会自动同步至 `data/nodes/textNode.umd.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
