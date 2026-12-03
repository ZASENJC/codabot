# 文本编辑器扩展（`@coda/ext-txt`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"ext"` |
| `id` | `"ext-txt"` |
| 包名 | `@coda/ext-txt` |
| `displayName` | `"文本编辑器"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop", "web"]` |
| `resourceKind` / `text` / `extensions` | `"file"` / `true` / `["txt", "log", "json", "jsonc", "csv", "tsv", "yaml", "yml", "xml", "toml", "ini"]` |
| 全局导出与构建产物 | `window.codaExts["ext-txt"]` / `build/ext/ext-txt.umd.js`（开发同步至 `data/ext/`） |

## 功能职责

在文档页中提供纯文本与常见配置/数据文件（`txt`、`log`、`json`、`jsonc`、`csv`、`tsv`、`yaml`、`yml`、`xml`、`toml`、`ini`）编辑，支持查找替换、字号调整、自动换行设置与搜索定位。

## 接口与能力

- `resourceKind: "file"`，`text: true`。
- 绑定 `context.text`，输入时调用 `context.updateText(text)` 交由宿主保存队列持久化；监听 `context.location` 跳转到指定行、列或选中查询词；从 `context.config` 响应式读取 `fontSize` 与 `wordWrap`。

## 配置规则

| 字段 (`field`) | 控件类型 (`type`) | 标题 (`title`) | 默认值 (`value`) | 校验与说明 |
| --- | --- | --- | --- | --- |
| `fontSize` | `inputNumber` | `字号` | `14` | 数字 `10`–`32`，步长 `1` |
| `wordWrap` | `switch` | `自动换行` | `true` | 控制编辑器是否自动折行 |

## 运行环境与边界

- `environments` 声明为 `["desktop", "web"]`（`"web"` 仅为清单兼容保留；线上 Web 已移除工作台，当前只在桌面加载）。
- 文本编码识别（UTF-8 与带 BOM 的 UTF-16 LE/BE）、自动保存队列及外部文件冲突保护由文档宿主统一负责，扩展不直接调用 `context.files.write` 绕过保存队列。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/ext/txt typecheck
bun run --cwd packages/ext/txt build
```

执行 `bun run --cwd packages/ext/txt dev` 或设置 `NODE_ENV=dev` 构建会自动同步至 `data/ext/ext-txt.umd.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
