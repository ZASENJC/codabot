# Skill 操作器（`@coda/tool-skill-operator`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"tool"` |
| `name` | `"skillOperator"` |
| 包名 | `@coda/tool-skill-operator` |
| `displayName` | `"Skill 操作器"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]`（工具插件不在 `build.ts` 声明，固定为桌面后端） |
| `components` / `configComponent` | `[]` / `false` |
| 构建产物与运行目录 | `build/tools/skillOperator.tool.js` / `data/tools/skillOperator.tool.js` |

## 功能职责

通过统一的 `skillOperator` 工具实时列出、读取、新建和修改工作区（`skill/`）及全局（`data/skills/`）技能与附带参考资料。

## 接口与能力

当存在 `context.skills` 时注册单个顺序执行工具 `skillOperator`：

| `action` | 启用条件 | 用途与参数 |
| --- | --- | --- |
| `list` | 始终可用 | 实时列出技能目录（含 `name`、`description`、`scope`、`filePath`、`disableModelInvocation`）；可选 `scope`（`"workspace" \| "global"`） |
| `read` | `allowRead: true` | 读取技能正文或参考资料；必填 `name`（`1`–`128` 字符），可选 `scope`、`path`（相对于技能目录，默认 `SKILL.md`） |
| `create` | `allowCreate: true` | 新建技能或附带资料文件且不覆盖已有文件；必填 `name`、`content`（最多 `200000` 字符），可选 `scope`（默认 `"workspace"`）、`path` |
| `update` | `allowUpdate: true` | 用完整内容更新已有技能或资料文件；必填 `name`、`content`（最多 `200000` 字符），可选 `scope`、`path` |

## 配置规则

| 字段 (`field`) | 控件类型 (`type`) | 标题 (`title`) | 默认值 (`value`) | 校验与说明 |
| --- | --- | --- | --- | --- |
| `allowRead` | `switch` | `允许读取` | `true` | 关闭后从 `action` 枚举移除 `read` 并拒绝读取正文 |
| `allowCreate` | `switch` | `允许新建` | `true` | 关闭后从 `action` 枚举移除 `create` 并拒绝新建 |
| `allowUpdate` | `switch` | `允许修改` | `true` | 关闭后从 `action` 枚举移除 `update` 并拒绝修改 |

## 运行环境与边界

- 仅在桌面后端运行，调用宿主注入的 `context.skills`；缺少 `context.skills` 时返回空数组 `[]`。
- 同名技能在读取与修改未指定 `scope` 时优先使用工作区版本；新建技能须先创建包含有效 `name` 与非空 `description` YAML frontmatter 的 `SKILL.md`，路径严禁越出对应技能目录。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/tools/skillOperator typecheck
bun run --cwd packages/tools/skillOperator build
```

开发模式下设置 `NODE_ENV=dev` 构建会自动复制同步至 `data/tools/skillOperator.tool.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
