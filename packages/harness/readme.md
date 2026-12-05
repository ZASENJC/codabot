# Coda Harness（`@coda/harness`）

`@coda/harness` 是产品系列中 **Coda Harness** 的前端模块包，提供基于 `codacli` 内核的独立编程 Agent 界面（`/harness`）及嵌入 Coda for Work 工作区顶栏切换的 Harness 覆盖层。本包不导入任何 `apps/*` 或 `@coda/workbench` 源码；共享能力统一经宿主在加载前注入的 `HarnessHost` 取用。内置 Agent 的后端回合能力（`/api/agent/*`）常驻客户端 Rust 宿主（`crates/codaRuntime`），不随本包下载或删除。

## 公开入口

| 入口 | 源文件 | 职责 |
| --- | --- | --- |
| `@coda/harness` | `src/index.ts` | `installHarness(host)` 安装宿主；`loadHarnessPage()` 与 `harnessPage` 导出页面组件；导出 `HarnessHost` 等契约类型 |

内部文件只经公开入口取用，`package.json` 的 `exports` 不开放深层路径。

## 宿主契约

`src/host.ts` 的 `HarnessHost` 列出 Coda Harness 对宿主的全部依赖：

- 工程与作用域：`workspace`（当前工程与最近工程列表，打开或新增本地项目文件夹）、`agentScopeKey`。
- 环境与菜单：`hostCapabilities`（`agent`）、`hasInsetTitlebar`、`appMode`、`useMenuCommand`、`exitHarness`。
- 远程 VPS 桥（v3 新增）：`remote`，包含 `request(method, path, body?, signal?)`（路径相对 `/api/harness/remote`，解开 `{code,data,message}` 信封，失败抛带 `status`、`code` 的错误）、`stream(path, onEvent, signal)`（NDJSON 事件流，忽略空心跳行）、`revealInFileManager(path)`、`openExternal(url)`（仅 http / https），以及预留给 H2a 的可选 `onFileDrop`、`startFileDrag`。`harnessHostVersion` 因此升至 `3`（与 `crates/codaHarness` 的 `expectedHostVersion` 同步）。
- 提示与宿主界面组件：`toast`、`components`（`agent`、`settings`、`workspacePicker`、`actionButton`、`modalDialog`、`selectBox`、`selectOption`、`memoryPanel`、可选 `harnessMark`）。打开工程后顶栏支持切换右侧无底板工程记忆竖栏（窄屏回落弹窗），维护工作区 `.memory/MEMORY.md`（Git 仓库默认写入 `$GIT_DIR/info/exclude` 不追踪）并与 Coda Bot 双向跨会话/跨工作区共享检索。

宿主实现在 `apps/desktop/web/src/lib/harness.ts`：`loadHarness()` 动态导入本包并安装宿主；Work 工作区内的 Harness 覆盖层由宿主通过 `WorkbenchHost.embeddedHarness` 转接渲染本包页面（`embedded: true`），两个模块包互不导入。

## 右侧栏与远程终端

`src/remote/` 提供页面右侧的统一侧边栏，路由与协议见 [`docs/harnessRemoteDesign.md`](../../docs/harnessRemoteDesign.md)，类型来自 `@coda/contracts/harnessRemote`：

- `rightSidebar.vue`：分段标签「工程记忆 / 远程终端」，左缘拖动调宽（宽度存 `localStorage`），窄屏回落为弹窗；顶栏与首页「连接远程 VPS」入口在 `harnessPage.vue`。
- `remoteSession.ts`：每页一个远程会话，持有主机、终端状态与唯一事件流（`GET /events` 后以 `POST /events/:streamId/subscribe` 订阅可见终端，断线指数退避重连并重新订阅取快照）；终端与连接由服务端保持，侧边栏隐藏或切换工作区不影响。
- `remotePanel.vue`：主机选择与连接状态、终端标签页、新建终端（Shell / Claude Code / Codex）；`hostDialog.vue`（主机档案，凭据只写不读）、`importDialog.vue`（`~/.ssh/config` 导入预览）、`connectDialog.vue` 与 `connectFlow.ts`（指纹确认、keyboard-interactive 作答、`HOST_KEY_CHANGED` 阻断与忘记指纹）。
- `terminalView.vue`、`terminalGuards.ts`、`terminalInput.ts`：xterm.js 终端（Unicode 11、WebGL 可回退），按 `term.snapshot` / `term.output` 的 `seq` 还原画面并在缺口时重订阅；吞掉光标位置、设备属性等回读查询与 OSC 52，由后端 `PtyHub` 作为唯一应答者；输入按终端单飞队列合并发送，附单调 `inputSeq` 与来源（`key` / `paste` / `mouse` / `focus`）；链接只允许 http(s) 并经宿主 `openExternal` 打开。

- 预览开关：远程入口在 H1a-1 实机验收（macOS arm64 / Windows x64）完成前默认隐藏，开发者可在开发者工具执行 `localStorage.setItem("codaHarnessRemotePreview", "1")` 后重新打开 Harness 页面启用（见 `remoteSession.ts`）；验收通过后将删除该开关，入口随之正式开放。
- 宿主契约版本为 `harnessHostVersion = 3`（通用 `remote` 桥）；H1a-2 的历史、文件上传、探针、痕迹与转发请求以及 H1b 的收回请求、H2a 的文件栏与镜像同步请求复用同一 `request` / `stream` 桥，不再升版本；H2a 给 `AgentHandle` 增加可选成员 `send(text)`（向左侧当前对话代发消息，对话正忙或输入框有未发送草稿时拒绝），供「同步并在本地构建」与「发到 Harness 对话」使用，同样不升版本。

## 构建与签名包

- **打包（开发模式）**：桌面开发模式直接以源码打包本包，宿主 `lib/harnessSource.ts` 动态导入 `@coda/harness`；线上 Web（`--mode web`）绝不打包或提供本包（`lib/harnessUnavailable.ts`）。
- **按需下载（桌面正式构建）**：设置 `CODA_WEB_HARNESS=installed` 时，宿主不打包本包，`lib/harnessSource.ts` 替换为 `lib/harnessInstalled.ts`，从本机 `/api/harness/files` 加载已验签的 `harness.js` 与 `harness.css`，并复用 `window.codaWorkbenchHost` 共享运行时依赖。
- **发布与验签**：`apps/desktop/shell/scripts/publishRelease.ts` 调用 `packHarness.ts` 构建并签名 `harness-<版本>.{js,css,sig.json}`（`kind: "harness"`、`hostVersion: harnessHostVersion`），与桌面更新共用同一把 Ed25519 密钥；服务端在 `crates/codaRuntime/src/routes/workbench.rs`（基于 `coda_core::update::verifyModule`）验签并托管至 `<数据目录>/harness/`。

## 常用命令

- `bun run --cwd packages/harness typecheck`：独立类型检查。
- `bun run --cwd packages/harness build`：构建 IIFE 产物到 `build/harness/`。

## 相关规范

- [产品系列与模块架构](../../docs/productFamily.md)
- [Harness 远程 VPS 侧边栏、原生 TUI 操控、人机同控与工作树镜像立项设计（H0.3；H1a-1、H1a-2、H1b 已合入）](../../docs/harnessRemoteDesign.md)
- [仓库模块边界](../../AGENTS.md#模块边界)
- [Work 工作台说明](../workbench/readme.md)
