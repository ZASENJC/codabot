# 全局资产管理（`@coda/tool-asset-operator`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"tool"` |
| `name` | `"assetOperator"` |
| 包名 | `@coda/tool-asset-operator` |
| `displayName` | `"全局资产管理"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]`（工具插件不在 `build.ts` 声明，固定为桌面后端） |
| `components` / `configComponent` | `[]` / `false` |
| 构建产物与运行目录 | `build/tools/assetOperator.tool.js` / `data/tools/assetOperator.tool.js` |

## 功能职责

提供 `assetOperator` 工具统一查询、读取和维护全局素材库，支持将全局素材导入当前工作区副本，或将工作区内的生成结果归档入库。

## 接口与能力

注册单个顺序执行工具 `assetOperator`（请求参数 Schema 定义于 `./src/runtime.ts` 并经 `@coda/tool-asset-operator/runtime` 导出）：

| `action` | 用途 | 参数与约束 |
| --- | --- | --- |
| `list` | 分页查询素材和文件夹 | 可选 `path`、`query`、`cursor`、`limit`（每页最多 `50` 项）；存在 `nextCursor` 时保持相同 `path` 与 `query` 续读 |
| `read` | 读取文本、支持的图片和文档（Office、OpenDocument、RTF、EPUB、CSV、PDF 转为 Markdown），其他格式返回元信息，均带 SHA-256 `revision` | `path`；文本/文档可用 `offset`（从 `1` 开始）与 `limit`（每次最多 `2000` 行）分段读取 |
| `create` | 新建全局素材文件，不覆盖已有文件 | `path`，`content`（文本，最多 `200000` 字符）或 `sourcePath`（工作区相对路径）二选一 |
| `update` | 替换已有全局素材，校验 `revision` 防冲突覆盖 | `path`、最近一次 `read` 返回的 `revision`，以及 `content` 或 `sourcePath` 二选一 |
| `mkdir` | 在全局素材库新建文件夹 | `path` |
| `move` | 在全局素材库内移动或重命名素材、文件夹，不覆盖已有目标 | `path`、`target`（全局素材库相对路径） |
| `delete` | 删除全局素材库中的文件或空文件夹 | `path` |
| `import` | 将全局素材复制到当前工作区，不修改全局原件 | `path`，可选工作区相对路径 `target`（省略时生成唯一新文件） |

## 配置规则

| 字段 (`field`) | 控件类型 (`type`) | 标题 (`title`) | 默认值 (`value`) | 校验与说明 |
| --- | --- | --- | --- | --- |
| `readOnly` | `switch` | `只读模式` | `false` | 开启后仅允许 `list`、`read`、`import`（`import` 只写当前工作区副本），拒绝 `create`、`update`、`mkdir`、`move`、`delete` |

## 运行环境与边界

- 仅在桌面后端运行，调用宿主注入的 `context.assets.execute`；单个素材文件上限 `100 MB`。
- `path` 始终为全局素材库相对路径，`sourcePath` 与 `import.target` 始终为当前工作区相对路径，禁止跨目录越界。全局素材用于工作台节点或生成参考前须先 `import` 到工作区。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/tools/assetOperator typecheck
bun run --cwd packages/tools/assetOperator build
```

开发模式下设置 `NODE_ENV=dev` 构建会自动复制同步至 `data/tools/assetOperator.tool.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
