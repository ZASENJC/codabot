# 工作区文件（`@coda/tool-workspace`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"tool"` |
| `name` | `"workspace"` |
| 包名 | `@coda/tool-workspace` |
| `displayName` | `"工作区文件"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]`（工具插件不在 `build.ts` 声明，固定为桌面后端） |
| `components` / `configComponent` | `[]` / `false` |
| 构建产物与运行目录 | `build/tools/workspace.tool.js` / `data/tools/workspace.tool.js` |

## 功能职责

提供当前工作区内的文件读取、目录列表、文件写入、局部编辑以及公开远程图片下载能力，并支持只读访问全局技能目录。

## 接口与能力

`createTools({ cwd, config, files, sdk })` 基于 `context.sdk` 与 `context.files` 注册工具：

- **始终注册的只读工具（`readOnly` 参数为 `true`，允许额外读取全局技能目录）**：
  - `read`：通过 `sdk.createReadToolDefinition` 读取文本或受支持图片文件。
  - `ls`：通过 `sdk.createLsToolDefinition` 列出目录内容。
  - `glob` 与 `grep` 在遍历时跳过符号链接；显式指定符号链接为起点会报错。`grep` 在独立线程里运行 JavaScript 正则，单文件匹配预算为 3 秒，主人可中止等待。
- **非只读模式（`readOnly: false`）额外注册的写入工具**：
  - `write`：通过 `sdk.createWriteToolDefinition` 在当前工作区新建或覆盖写入文件（自动创建父目录）。
  - `edit`：通过 `sdk.createEditToolDefinition` 编辑当前工作区已有文件。
  - `downloadImage`（顺序执行 `executionMode: "sequential"`）：接收 `url`（公开 `HTTP(S)` 图片直链，最长 `8192` 字符），调用 `files.importImage(url)` 下载 PNG、JPEG、WebP、GIF、AVIF、BMP 图片（单张不超过 `20 MB`，不支持 SVG、本机或内网地址）到工作区并返回相对路径与 MIME 类型。

## 配置规则

| 字段 (`field`) | 控件类型 (`type`) | 标题 (`title`) | 默认值 (`value`) | 校验与说明 |
| --- | --- | --- | --- | --- |
| `readOnly` | `switch` | `只读模式` | `false` | 开启后仅注册 `read` 与 `ls`，不注册 `write`、`edit` 与 `downloadImage` |

## 运行环境与边界

- 仅在桌面后端运行；所有写入操作均通过 `context.files` 严格限制在当前工作区 `cwd` 内，全局技能目录仅允许读取。
- 本插件不提供删除文件、移动重命名文件或执行终端命令的工具。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/tools/workspace typecheck
bun run --cwd packages/tools/workspace build
```

开发模式下设置 `NODE_ENV=dev` 构建会自动复制同步至 `data/tools/workspace.tool.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
