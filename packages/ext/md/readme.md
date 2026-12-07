# Markdown 文档扩展（`@coda/ext-md`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"ext"` |
| `id` | `"ext-md"` |
| 包名 | `@coda/ext-md` |
| `displayName` | `"Markdown"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop", "web"]` |
| `resourceKind` / `text` / `extensions` | `"file"` / `true` / `["md", "markdown"]` |
| 全局导出与构建产物 | `window.codaExts["ext-md"]` / `build/ext/ext-md.umd.js`（开发同步至 `data/ext/`） |

## 功能职责

提供基于 Tiptap `3.31.3` 的 Markdown 富文本与原文双模式编辑器，支持格式化工具栏、查找替换、图片粘贴与拖入、工作区相对图片渲染与相对链接打开。

## 接口与能力

- `resourceKind: "file"`，`text: true`，关联后缀 `["md", "markdown"]`。
- 绑定 `context.text`，编辑变更实时调用 `context.updateText(text)` 交由宿主保存队列管理；监听 `context.location` 执行行号、列号与关键词定位，通过 `context.openFile` 与 `context.files` 处理相对链接和粘贴图片。

## 配置规则

- `configRules: []`（未声明配置项，无独立扩展设置表单）。

## 运行环境与边界

- `environments` 声明为 `["desktop", "web"]`（`"web"` 仅为清单兼容保留；线上 Web 已移除工作台，当前只在桌面加载）。
- Tiptap（`@tiptap/core`、`@tiptap/vue-3`、`@tiptap/starter-kit`、`@tiptap/markdown` 等）、`marked` `18.0.13` 与 `dompurify` `3.4.17` 通过脚手架 external 复用宿主 `window.codaTiptapHost`；自动保存、编码保留与外部修改冲突保护由文档宿主统一负责。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/ext/md typecheck
bun run --cwd packages/ext/md build
```

执行 `bun run --cwd packages/ext/md dev` 或设置 `NODE_ENV=dev` 构建会自动同步至 `data/ext/ext-md.umd.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
