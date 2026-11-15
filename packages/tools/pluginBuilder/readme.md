# 插件构建器（`@coda/tool-plugin-builder`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"tool"` |
| `name` | `"pluginBuilder"` |
| 包名 | `@coda/tool-plugin-builder` |
| `displayName` | `"插件构建器"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]`（工具插件不在 `build.ts` 声明，固定为桌面后端） |
| `components` / `configComponent` | `[]` / `false` |
| 构建产物与运行目录 | `build/tools/pluginBuilder.tool.js` / `data/tools/pluginBuilder.tool.js` |

## 功能职责

支持在对话中当用户表达创建插件、封装专属工具能力或将某套操作步骤流程化（SOP）的意图时，严格按照 Coda 插件规范构建、静态与干跑核验、打包并可选安装工具插件（`.tool.js`）或技能包（`SKILL.md` + `.skill.zip`），同时在当前工作区 `plugins/<name>/` 保留完整规范源码与可分享产物。

## 接口与能力

`createTools(context)` 注册单个工具 `pluginBuilder`：

- **`action: "inspect"`**：只读查看当前工作区 `plugins/` 下已构建插件源码摘要，以及本机已安装工具插件、技能与系统保留工具名，避免命名冲突并辅助升级版本号。传入 `name`（可选 `kind`）时返回该工作区插件的完整文件列表与内容。
- **`action: "build"`**：
  - `kind: "tool"`：校验小驼峰标识、严格 SemVer `version`、无凭据 `https://` `repository`、敏感 `configRules` 脱敏标记及完整 7 章节 `readme.md`（省略时按定义自动生成）；在隔离暂存目录通过 `Bun.build` 零外部依赖编译打包为带 `/*! codaTool:... */` 首行的 `.tool.js`（共享宿主 `coda:tool-zod`，拦截越界相对导入、`fs` 与 `child_process`），校验语法与默认导出后写入工作区 `plugins/<name>/`（含 `package.json`、`tsconfig.json`、`build.ts`、`readme.md`、`src/*` 与 `<name>.tool.js`）。
  - `kind: "skill"`：校验小驼峰名称（最长 64 字符）、`description`（1–1024 字符）与严格 SemVer `metadata.version`，生成标准 YAML frontmatter 的 `SKILL.md` 及可选 `references/*`，打包并通过 `skillZip` 核验输出 `plugins/<name>/<name>.skill.zip`。
  - 传入 `install: true` 时一并执行下方安装与启用流程。
- **`action: "install"`**：读取工作区 `plugins/<name>/` 已构建的 `.tool.js` 或 `.skill.zip`，对工具插件先在独立暂存目录干跑核验 `validateConfig`、`createTools` 与工具名无冲突后再装入 `data/tools/` 并启用；对技能按 `skillScope` 装入全局 `data/skills/` 或工作区 `skill/`，自动同步当前 Coda 插件绑定并通知已连接页面刷新。

## 配置规则

| 字段 (`field`) | 控件类型 (`type`) | 标题 (`title`) | 默认值 (`value`) | 校验与说明 |
| --- | --- | --- | --- | --- |
| `allowInstall` | `switch` | `允许直接安装构建产物` | `true` | 布尔值；关闭后拒绝 `action="install"` 与 `install=true`，仅允许在当前工作区输出源码与安装包 |

## 运行环境与边界

- 仅在桌面后端运行；与内置 Agent、Coda 对话及对外 MCP 共用同一套 `createAgentTools()` 注册实现。
- 未核验账号身份的本地配对受限连接（`restricted`）不注册本插件；非本机请求（`localClient === false`）允许在工作区生成产物但拒绝安装全局插件（返回 `403`）。
- 权限审查（`reviewToolCall`）：`inspect`、仅写入当前工作区的 `build`（`install !== true`）及工作区技能安装直接放行；安装全局工具插件或全局技能须经主人授权（自动模式下主人本轮原话明确要求时经意图复核放行，否则弹出授权卡）。
- 禁止覆盖系统内置工具与内置技能名称；工具干跑核验不通过时不写入 `data/tools/`，防止损坏插件阻塞后续会话启动。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/tools/pluginBuilder typecheck
bun run --cwd packages/tools/pluginBuilder build
```

开发模式下设置 `NODE_ENV=dev` 构建会自动复制同步至 `data/tools/pluginBuilder.tool.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
