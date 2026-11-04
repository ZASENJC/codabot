# 轻量工作台前端 (`@coda/cloud-web`)

基于 Vue 3 的轻量工作台单页前端，提供在线文本对话、媒体与音乐生成、素材与任务管理、账号设置及本机离线音乐作品只读查看页面。

## 目录结构

`src/` 下无子目录，按面板与状态模块组织：

| 路径 | 用途 |
| --- | --- |
| `src/main.ts` | Vue 应用挂载入口与生产环境 `/cloudServiceWorker.js` 离线资源注册 |
| `src/app.vue` | 顶层布局、会话状态恢复、跨标签页切换提示与功能面板切换 |
| `src/api.ts` | `/api/cloud/*` 请求封装、Web Locks 会话锁（`runCookieChange`、`readIdentityAfterPendingChanges`）、`BroadcastChannel` 修订号广播与 `x-coda-user` 比对 |
| `src/authPanel.vue` | 登录与身份验证面板 |
| `src/projectPanel.vue` | 工程选择、创建、重命名与删除面板 |
| `src/chatPanel.vue` | 在线文本对话面板 |
| `src/mediaPanel.vue` | 图像、视频、音频媒体生成面板 |
| `src/musicComposer.vue` | 音乐生成与音源引用面板 |
| `src/musicLibrary.vue` | 音乐作品列表与离线只读浏览组件 |
| `src/assetsPanel.vue` | 工程素材上传、预览与管理面板 |
| `src/tasksPanel.vue` | 异步生成任务状态与恢复面板 |
| `src/pendingPanel.vue` | 未决提交恢复面板 |
| `src/settingsPanel.vue` | 账号偏好、主题与权益查看面板 |
| `src/musicStorage.ts` | 浏览器本地音乐作品分区存储读写 |
| `src/pendingRequests.ts` | 未决请求本地记录管理 |
| `src/useSubmission.ts` | 提交状态组合式工具 |
| `src/style.scss` | 基于 `--ui*` 语义 token 的全局与组件样式 |

## 与其他应用和包的边界

- **调用对象**：通过同源 `/api/cloud/*` 调用 `apps/lite/server`（开发模式下由 Vite 代理到 `127.0.0.1:${CODA_SERVER_PORT || 3000}`）。
- **依赖的 `@coda/*` 包**：`@coda/identity`、`@coda/media`、`@coda/music`、`@coda/node-shared`。
- **边界与不做事项**：与后端及其他前端应用源码互不导入，只经 HTTP 调用 `/api/cloud/*`；不在 localStorage 中保存令牌或身份凭据（仅存储单调递增的已完成会话 `revision` 水位）；不引入任何第三方 UI 组件库。此外，线上 Web 工作台容器（根 `Dockerfile`）默认托管 `apps/desktop/web` 构建的 `build/webWorkbench`，并对旧 `/cloudServiceWorker.js` 返回注销脚本。

## 开发与构建命令

仓库根目录 `package.json`：

- `bun run dev:cloudWeb`：启动 Vite 开发服务器（固定 `127.0.0.1:5174`）
- `bun run build:cloudWeb`：构建前端产物至 `build/cloudWeb`

本目录 `apps/lite/web/package.json`：

- `bun run dev`：运行 `vite --host 127.0.0.1 --port 5174 --strictPort`
- `bun run build`：运行 `vite build` 输出至 `../../../build/cloudWeb`
- `bun run typecheck`：运行 `vue-tsc` 类型检查

## 部署相关文件

- `vite.config.ts`：配置 Vue 插件、`cloudOffline` Service Worker 构建生成、`/api/cloud` 开发代理及输出目录 `../../../build/cloudWeb`。

## 关键约定

- 轻量工作台业务冻结，前端仅使用 Vue 3 与原生语义元素，共用 `--ui*` 语义 token，禁止引入 Element Plus、TDesign 等第三方 UI 库或硬编码色值、圆角与阴影（见 [`AGENTS.md` 三租户身份与 Cloud SSO](../../../AGENTS.md#三租户身份与-cloud-sso)）。
- 工作台会话继续使用 `src/api.ts` 的 `runCookieChange()`（Web Locks）、`revision` 广播、`readIdentityAfterPendingChanges()` 与 `x-coda-user` 请求头比对；普通 401 不清除 Cookie，仅显式退出才清除（见 [`AGENTS.md` 三租户身份与 Cloud SSO](../../../AGENTS.md#三租户身份与-cloud-sso)）。

## 相关文档

- [三租户身份与 Cloud SSO](../../../docs/cloudSso.md)
- [模块边界](../../../docs/moduleBoundaries.md)
- [开发指南](../../../docs/development.md)
