# 轻量工作台服务端 (`@coda/lite-server`)

线上 Web 工作台的多用户后端与 OIDC 机密客户端（BFF），提供 `/api/cloud/*` 接口、线上 Web 工作台沿用的桌面接口子集、R2 素材生成中继以及跨端接力的浏览器入口（接力本身由 `apps/relay` 承担）。

## 目录结构

`src/` 下的一级目录与入口文件：

| 路径 | 用途 |
| --- | --- |
| `src/lib/` | 响应格式化（`responseFormat.ts`）、校验中间件（`middleware.ts`）与多语言请求处理（`i18n.ts`） |
| `src/routes/` | 路由文件目录，包含 `/api/cloud/*`（`auth/`、`account/`、`projects/`、`assets/`、`tasks/`、`chat/`、`ai/`、`media/`、`music/`、`relay/`、`settings/`、`status.ts`）与线上 Web 工作台复用的 `/api/settings`、`/api/nodes`、`/api/ext`、`/api/ai` |
| `src/types/` | WebSocket 等补充类型声明（`ws.d.ts`） |
| `src/utils/` | `src/utils/cloud/`（OIDC 会话、SQLite 数据库、S3/R2 对象存储 `objectStorage.ts`、素材上传、任务、对话、浏览器接力入口 `relay.ts` 等）、`src/utils/music/`（音源上传、Bilibili 与网易云音源）与只读插件目录加载（`plugins.ts`） |
| `src/app.ts` | `createApp()` 装配 Express 应用、鉴权中间件与 `build/webWorkbench` 静态资源托管 |
| `src/core.ts` | 调用 `@coda/server-kit/routes` 生成 `src/router.ts` |
| `src/index.ts` | 进程启动入口（默认端口 `3000`） |
| `src/router.ts` | 自动生成的路由注册表 |
| `src/utils.ts` | 聚合导出 `cloud`、`netease`、`lyricsAssets` 与 `plugins` |

## 与其他应用和包的边界

- **调用方**：线上 Web 工作台前端（`apps/desktop/web` 的 web 构建产物 `build/webWorkbench`），以及接力中继服务 `apps/relay` 的浏览器票据续签请求。跨端接力本身不经本服务：浏览器入口的设备列表、开关与进入都由本服务代表当前会话调用中继服务。
- **依赖的 `@coda/*` 包**：`@coda/contracts`、`@coda/ffmpeg`、`@coda/file`、`@coda/i18n`、`@coda/identity`、`@coda/media`、`@coda/music`、`@coda/music-server`、`@coda/providers`、`@coda/server-kit`。
- **边界与不做事项**：与 `apps/sso/server`、`apps/gateway`、`apps/desktop/server` 源码互不导入，只经 HTTP 交互；只作为 OIDC 机密客户端接入 SSO，只读请求可本地验签（`aud="codaWorkbench"`），写请求调用 SSO `/oidc/introspect` 实时核验；在线模型调用走 SSO `/v1` 网关，不持有上游站点 Key；不加载本机文件系统、插件安装与 Agent 本机工具。

## 开发与构建命令

仓库根目录 `package.json`：

- `bun run dev:liteServer`：开发模式启动轻量工作台服务端
- `bun run build:liteServer`：构建服务端至 `build/liteServer` 并复制歌词资源

本目录 `apps/lite/server/package.json`：

- `bun run routes`：根据 `src/routes/` 生成 `src/router.ts`
- `bun run dev`：以 `NODE_ENV=dev` 监听运行 `src/index.ts`
- `bun run build`：执行 `scripts/build.ts` 打包到 `../../../build/liteServer`
- `bun run start`：运行 `../../../build/liteServer/index.js`
- `bun run typecheck`：运行 `tsc` 类型检查

## 部署相关文件

- `../Dockerfile`（`apps/lite/Dockerfile`，编排见 `apps/lite/compose.yaml`）：安装依赖并构建内置节点、扩展、`build:webWorkbench` 与 `build:liteServer`，生成暴露 `3000` 端口的 Web 工作台容器镜像。Compose 显式使用项目名 `coda`；已有部署曾用 `-p` 指定项目名的，迁移后继续传原项目名，以挂载原有 `codaData` 卷。

## 关键约定

- 轻量工作台业务冻结，只作为 OIDC 机密客户端（BFF）接入 SSO，线上域名为 `https://web.codabot.app`（见 [`AGENTS.md` 三租户身份与 Cloud SSO](../../../AGENTS.md#三租户身份与-cloud-sso)、[`AGENTS.md` 本地测试与桌面落地](../../../AGENTS.md#本地测试与桌面落地)）。
- 素材字节只经 `src/utils/cloud/objectStorage.ts` 的 `createCloudObjects()` 读写，上传只经 `/api/cloud/assets/upload`，预览返回 600 秒签名地址，缺少 `CODA_S3_*` 配置时直接启动失败（见 [`AGENTS.md` 云端对象存储](../../../AGENTS.md#云端对象存储详见-docscloudruntimemd)）。
- 浏览器接力入口在 `src/utils/cloud/relay.ts`（`/api/cloud/relay/devices`、`toggle`、`open`、`renew`）：设备列表与开关转调中继服务，进入与续签签发浏览器票据；本服务不保存接力状态，也不转发接力请求（见 [`AGENTS.md` 工程清单与工程位置](../../../AGENTS.md#工程清单与工程位置详见-docscrossdevicehandoffmd)）。

## 相关文档

- [三租户身份与 Cloud SSO](../../../docs/cloudSso.md)
- [跨端接力](../../../docs/crossDeviceHandoff.md)
- [模块边界](../../../docs/moduleBoundaries.md)
- [开发指南](../../../docs/development.md)
