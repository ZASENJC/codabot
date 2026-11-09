# 提问器（`@coda/tool-ask-user`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"tool"` |
| `name` | `"askUser"` |
| 包名 | `@coda/tool-ask-user` |
| `displayName` | `"提问器"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]`（工具插件不在 `build.ts` 声明，由公共清单固定为桌面后端） |
| `components` | `{ askUser: "src/questionCard.vue" }`（`configComponent: false`） |
| 构建产物与运行目录 | `build/tools/askUser.tool.js` / `data/tools/askUser.tool.js` |

## 功能职责

一次向用户提出一个或多个问题，在对话流中渲染可交互的提问卡片（`src/questionCard.vue`），等待用户提交回答或明确跳过后将结果返回给 Agent。跳过、取消或未回答不代表用户同意或通过阶段确认。

- 单个问题支持文字回答、选项选择（单选或 `multiple: true` 多选，支持 `defaultValue` 默认勾选）和补充说明，最多提供 20 个选项。
- 多问题表单最多包含 12 项，支持文本、长文本、单选、多选、下拉选择、数字和开关，并支持通过 `defaultValue` 设置字段默认值。
- 表单可按问题设置必填项；提交后，Agent 获取回答并继续处理任务。
- 跳过整组提问会明确记录为“已跳过”，不代表同意或通过阶段确认。

## 接口与能力

`createTools({ question })` 在存在 `context.question` 时注册单个顺序执行（`executionMode: "sequential"`）工具 `askUser`：

- **顶层参数（`questionSchema`）**：
  - `title`：必填字符串（`1`–`100` 字符），提问卡片标题。
  - `question`：必填字符串（`1`–`4000` 字符），问题或整组问题的说明。
  - `options`：可选去重字符串数组（最多 `20` 项，单项 `1`–`300` 字符），用于单个选择题（默认单选，配合 `multiple: true` 支持多选勾选），不可与非空 `fields` 同时提供。
  - `multiple`：可选布尔值，控制顶层 `options` 是否允许多选（默认 `false` 单选）；当未显式传入 `multiple` 且选项包含至少 2 项预设插件或提示语涉及多选/插件选择时，会自动启用 `multiple: true`。不可与非空 `fields` 同时提供。
  - `defaultValue`：可选去重字符串数组（最多 `20` 项，单项 `1`–`300` 字符），当 `multiple: true` 时默认预先勾选的选项列表（仅保留存在于 `options` 中的有效项）。不可与非空 `fields` 同时提供。
  - `fields`：可选多问题动态表单数组（最多 `12` 项，`field` 唯一），每项包含：
    - `field`：匹配 `/^[a-zA-Z][a-zA-Z0-9]{0,63}$/` 且非保留字（`constructor`、`prototype`、`__proto__`）。
    - `title`：字段标题（`1`–`200` 字符）。
    - `type`：`"input" | "textarea" | "radio" | "checkbox" | "select" | "inputNumber" | "switch"`。
    - `required`：可选布尔值。
    - `options`：`radio`、`checkbox`、`select` 必填的非空去重选项数组（最多 `20` 项，单项 `1`–`300` 字符）。
    - `placeholder`：可选占位提示（最多 `300` 字符）。
    - `defaultValue`：可选初始默认值，支持字符串（最长 `8000` 字符）、数字、布尔值，或 `checkbox` 默认勾选的字符串数组（最多 `20` 项，单项 `1`–`300` 字符）。
- **返回结构（`QuestionAnswer`）**：包含 `answer`、可选多字段键值 `values`，以及用户点击跳过时的 `skipped: true`。

## 配置规则

- `configRules: []`：本插件无配置项，`validateConfig` 校验配置对象必须为空对象 `{}`。

## 运行环境与边界

- 仅在桌面后端运行，依赖宿主注入的 `context.question.ask(toolCallId, request, signal)`；无提问通道（如后台无人值守轮次）时 `createTools` 返回空数组 `[]`。
- 客户端卡片组件通过 `codaToolClient` 内联构建，复用宿主 `codaToolHost` 的 Vue、Element Plus、Axios 与 `@form-create/element-ui`。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/tools/askUser typecheck
bun run --cwd packages/tools/askUser build
```

开发模式下设置 `NODE_ENV=dev` 构建会自动复制同步至 `data/tools/askUser.tool.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
