# 轻量线上后端 (`@coda/lite-server`)

线上 Web 的多用户后端与 OIDC 机密客户端（BFF），提供 Coda Cloud（`/api/cloud/{lite,chat,media,tasks,assets/read}`）、登录与权益（`/api/cloud/{status,auth,account}`）、跨端接力浏览器入口（`/api/cloud/relay/*`，接力本身由 `apps/relay` 承担）、线上 Web 用户设置（`/api/settings/*`）、R2 24 小时生成产物存储，以及桌面保留的音乐伙伴/B 站来源接口。Work 工作台已退出线上 Web，旧工作台节点、扩展、本地文件夹工程登记与浏览器上传接口已移除。

## 目录结构

`src/` 下的一级目录与入口文件：

| 路径 | 用途 |
| --- | --- |
| `src/lib/` | 响应格式化（`responseFormat.ts`）、校验中间件（`middleware.ts`）与多语言请求处理（`i18n.ts`） |
| `src/routes/` | 路由文件目录，包含 `/api/cloud/*`（`status.ts`、`auth/`、`account/`、`lite/`、`chat/`、`media/`、`tasks/`、`assets/read.ts`、`relay/`、`music/{connection,bilibili}/`）与线上 Web 用户设置 `/api/settings/{get,save}` |
| `src/types/` | WebSocket 等补充类型声明（`ws.d.ts`） |
| `src/utils/` | `src/utils/cloud/`（OIDC 会话、SQLite 数据库、S3/R2 对象存储 `objectStorage.ts`、素材存储 `assets.ts`、任务、对话、用户设置 `workbenchSettings.ts`、浏览器接力入口 `relay.ts` 等）与 `src/utils/music/`（Bilibili 音源与来源记录） |
| `src/app.ts` | `createApp()` 装配 Express 应用、鉴权中间件与 `build/webWorkbench` 静态资源托管 |
| `src/core.ts` | 调用 `@coda/server-kit/routes` 生成 `src/router.ts` |
| `src/index.ts` | 进程启动入口（默认端口 `3000`） |
| `src/router.ts` | 自动生成的路由注册表 |
| `src/utils.ts` | 聚合导出 `cloud` |

## 与其他应用和包的边界

- **调用方**：线上 Web 前端（`apps/desktop/web` 的 web 构建产物 `build/webWorkbench`）、接力中继服务 `apps/relay` 的浏览器票据续签请求，以及桌面 Rust 宿主对音乐伙伴连接与 B 站音频提取的调用。跨端接力本身不经本服务：浏览器入口的设备列表、开关与进入都由本服务代表当前会话调用中继服务。
- **依赖的 `@coda/*` 包**：`@coda/contracts`、`@coda/ffmpeg`、`@coda/file`、`@coda/i18n`、`@coda/identity`、`@coda/media`、`@coda/music`、`@coda/music-server`、`@coda/providers`、`@coda/server-kit`。
- **边界与不做事项**：与独立部署的 Cloud SSO、模型网关及客户端源码互不导入，只经 HTTP 交互；只作为 OIDC 机密客户端接入 SSO，只读请求可本地验签（`aud="codaWorkbench"`），写请求调用 SSO `/oidc/introspect` 实时核验；在线模型调用走 `/v1` 网关，不持有上游站点 Key；不加载工作台画布、本机文件系统、插件安装与 Agent 本机工具。

## 开发与构建命令

仓库根目录 `package.json`：

- `bun run dev:liteServer`：开发模式启动线上轻量后端
- `bun run build:liteServer`：构建服务端至 `build/liteServer`

本目录 `apps/lite/server/package.json`：

- `bun run routes`：根据 `src/routes/` 生成 `src/router.ts`
- `bun run dev`：以 `NODE_ENV=dev` 监听运行 `src/index.ts`
- `bun run build`：执行 `scripts/build.ts` 打包到 `../../../build/liteServer`
- `bun run start`：运行 `../../../build/liteServer/index.js`
- `bun run typecheck`：运行 `tsc` 类型检查

## 部署相关文件

- `../Dockerfile`（`apps/lite/Dockerfile`，编排见 `apps/lite/compose.yaml`）：安装依赖并构建 `build:webWorkbench` 与 `build:liteServer`，生成暴露 `3000` 端口的容器镜像。Compose 显式使用项目名 `coda`；已有部署曾用 `-p` 指定项目名的，迁移后继续传原项目名，以挂载原有 `codaData` 卷。

## 关键约定

- 线上 Web 业务只保留 Coda Cloud、用户设置与浏览器接力入口，作为 OIDC 机密客户端（BFF）接入 SSO，线上域名为 `https://web.codabot.app`（见 [`AGENTS.md` 在线身份与模型网关接入边界](../../../AGENTS.md#在线身份与模型网关接入边界)、[`AGENTS.md` 本地测试与桌面落地](../../../AGENTS.md#本地测试与桌面落地)）。
- 素材字节只经 `src/utils/cloud/objectStorage.ts` 的 `createCloudObjects()` 读写，预览与下载经 `/api/cloud/assets/read`（预览返回 600 秒签名地址），缺少 `CODA_S3_*` 配置时直接启动失败（见 [`AGENTS.md` 云端对象存储](../../../AGENTS.md#云端对象存储详见-docscloudruntimemd)）。
- Rust 网关 MVP 阶段只开放文本：`/api/cloud/media/models` 返回空列表、`/api/cloud/tasks/generate` 返回 501、音乐伙伴连接返回 503；文本对话按模型声明协议选路（OpenAI 系列、`anthropic-messages`、`google-generative-ai`），旧 `<模型 ID>@<UUID>` 只在内存回退到主条目，网关错误统一经 `identity.ts` 的 `mapGatewayErrorMessage` 映射（详见 [多用户后端](../../../docs/cloudRuntime.md#文本会话与轻量网页)）。
- 浏览器接力入口在 `src/utils/cloud/relay.ts`（`/api/cloud/relay/devices`、`toggle`、`open`、`renew`，按 SSO `GET /api/meta` 的 `relay.mode` 支持 `worker` 与 `server`）：设备列表与开关转调中继服务，进入与续签签发浏览器票据；本服务不保存接力状态，也不转发接力请求（见 [`AGENTS.md` 工程清单与工程位置](../../../AGENTS.md#工程清单与工程位置详见-docscrossdevicehandoffmd)）。

## 相关文档

- [多用户后端](../../../docs/cloudRuntime.md)
- [跨端接力](../../../docs/crossDeviceHandoff.md)
- [模块边界](../../../docs/moduleBoundaries.md)
- [开发指南](../../../docs/development.md)
