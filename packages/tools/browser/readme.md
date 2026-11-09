# 网页浏览器（`@coda/tool-browser`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"tool"` |
| `name` | `"browser"` |
| 包名 | `@coda/tool-browser` |
| `displayName` | `"网页浏览器"` |
| `version` | `"1.0.0"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]`（工具插件不在 `build.ts` 声明，固定为桌面后端） |
| `components` / `configComponent` | `[]` / `false`（面板经包公开导出 `./panel`、`./client` 供宿主复用） |
| 构建产物与运行目录 | `build/tools/browser.tool.js` / `data/tools/browser.tool.js` |

## 功能职责

让 Agent 基于 `puppeteer-core` 操作本机独立的 Chrome 或 Edge 浏览器，并在对话消息下方的实时预览面板中展示正在操作的网页画面，支持人工随时悬停、点击、输入、滚动或放大接管。

## 接口与能力

1. **Agent 工具 `browser`**：
   - 支持动作（`action`）：打开/导航 `HTTP(S)` 地址、获取交互元素快照（`snapshot`）、分页读取页面正文（`read`）、按快照元素引用 `ref` 点击（`click`）/悬停（`hover`）/填入文本（`type`）、按键（`pressKey`）、滚动（`scroll`）、标签页列表/新建/切换/关闭（`tabs`/`newTab`/`selectTab`/`closeTab`）、截图与关闭会话。
   - 参数包含：`action`、可选 `browserSessionId`、`url`、`ref`、`text`、`key`、`direction`（`up`/`down`/`left`/`right`）、`amount`（`1`–`10000`，默认 `600`）、`tabId`、`offset`（分页起点）。
2. **公开子路径导出**：
   - `@coda/tool-browser/host`：宿主侧浏览器会话运行时管理。
   - `@coda/tool-browser/protocol`：动作与配置 Zod Schema（`browserActionSchema`、`browserConfigSchema`）。
   - `@coda/tool-browser/panel`：前端实时画面预览组件 `browserPanel.vue`。
   - `@coda/tool-browser/client`：`isBrowserTool` 筛选辅助函数。

## 配置规则

| 字段 (`field`) | 控件类型 (`type`) | 标题 (`title`) | 默认值 (`value`) | 校验与说明 |
| --- | --- | --- | --- | --- |
| `executablePath` | `input` | `浏览器程序路径` | `""` | 可选字符串，留空自动查找本机安装的 Chrome 或 Edge 可执行文件 |

## 运行环境与边界

- 仅在桌面后端运行，调用宿主注入的 `context.browser.execute`；需本机安装 Chrome 或 Edge。
- 每个对话使用独立临时浏览器配置目录，不读取个人浏览器的登录资料；在操作执行期间停止对话会关闭当前浏览器会话，应用退出时清理启动的浏览器进程。
- 启动时移除常见自动化开关并清理主文档 User-Agent 中的 `HeadlessChrome`，但不等同完全隐身或操作系统沙箱；SharedWorker、ServiceWorker 或新弹窗首段请求仍可能暴露无头特征，遇到登录或验证码可在预览画面中手动接管。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/tools/browser typecheck
bun run --cwd packages/tools/browser build
```

开发模式下设置 `NODE_ENV=dev` 构建会自动复制同步至 `data/tools/browser.tool.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
