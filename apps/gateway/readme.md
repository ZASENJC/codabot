# 模型网关 (`@coda/gateway`)

独立进程与容器运行的 `/v1` OpenAI 兼容模型与计费网关，负责在线文本、图像、音视频与音乐生成请求的实时鉴权、积分预扣与上游转发。

## 目录结构

`src/` 下的一级目录与入口文件：

| 路径 | 用途 |
| --- | --- |
| `src/routes/` | 接口定义，每个文件注册一个路由（共 40 个）。除 `v1beta/` 外都挂在 `/v1` 下：根目录的 `models.ts`、`completions.ts`、`embeddings.ts`、`moderations.ts`、`rerank.ts`、`responses.ts`，以及 `responses/`（`compact`）、`chat/`、`messages/`（Anthropic 协议）、`images/`、`video/`、`videos/`、`audio/`、`tts/`、`music/`（含 `sources/` 与 `sourceRequests/` 直连来源）、`tasks/`、`requests/`；`v1beta/models/` 是 Gemini 协议入口，原样挂在 `/v1beta/models` |
| `src/utils/` | `src/utils/gateway/` 下的网关鉴权（`auth.ts`）、计费对账（`reconcile.ts`）、上游转发（`upstream.ts`）、协议适配声明（`protocols/`：`registry.ts` 及 anthropic、gemini、openaiExtra、relay）、音乐直连来源（`musicSources.ts`、`musicSourceStorage.ts`）及文本、图像、音频、异步媒体、音乐等处理逻辑 |
| `src/app.ts` | Express 应用装配、最小权限数据库角色校验、Host/Origin 校验、限流与统一错误处理 |
| `src/core.ts` | 调用 `@coda/server-kit/routes` 将 `src/routes/` 生成 `src/router.ts`（`v1beta/` 原样挂载，其余加 `/v1` 前缀） |
| `src/index.ts` | 进程监听入口（默认端口 `3020`）与每分钟计费对账定时器 |
| `src/router.ts` | 自动生成的路由注册表 |
| `src/utils.ts` | 聚合导出 `src/utils/gateway` |

## 与其他应用和包的边界

- **调用方**：桌面端（Rust 宿主，令牌由 `crates/codaCore` 的 `desktopAccount` 注入）、Android（`apps/desktop/server`）与轻量工作台（`apps/lite/server`）携带 SSO 签发的 Access Token（`aud="codaGateway"` 且含 `coda.gateway` scope）通过 HTTP 调用 `/v1/*` 与 `/v1beta/*`；令牌可放在 Bearer、Anthropic `x-api-key`、Gemini `x-goog-api-key` 或 `?key=`，由 `protocols/registry.ts` 按协议决定。
- **依赖的 `@coda/*` 包**：`@coda/billing`、`@coda/identity`、`@coda/media`、`@coda/music`、`@coda/providers`、`@coda/server-kit`、`@coda/sso-data`。
- **边界与不做事项**：与 `apps/sso/server`、`apps/desktop/server`、`apps/lite/server` 源码互不导入，只经 HTTP 交互；通过 `@coda/sso-data` 以最小权限角色 `codaGateway` 直连 SSO 已初始化的 PostgreSQL，**不建表、不执行数据库迁移、不生成密钥**，且若连接角色可读签名私钥、密码哈希、TOTP 密钥、客户端密钥或 `ssoConfig` 表则拒绝启动。

## 开发与构建命令

仓库根目录 `package.json`：

- `bun run dev:gateway`：开发模式启动网关（监听源码变更并自动生成路由）
- `bun run build:gateway`：构建生产包至 `build/gateway/index.js`

本目录 `apps/gateway/package.json`：

- `bun run routes`：根据 `src/routes/` 生成 `src/router.ts`
- `bun run dev`：以 `NODE_ENV=dev` 监听运行 `src/index.ts`
- `bun run build`：执行 `scripts/build.ts` 打包到 `../../build/gateway`
- `bun run start`：运行 `../../build/gateway/index.js`
- `bun run typecheck`：运行 `tsc` 类型检查

## 部署相关文件

- `dockerfile`：构建 `@coda/gateway` 并生成暴露 `3020` 端口的独立运行镜像。
- `../sso/server/compose.yaml`：定义 `database`、`sso` 与 `gateway` 三个容器服务，`gateway` 依赖 `sso` 健康检查通过后启动。
- `../sso/server/caddyfile` 保存了 Linux 构建机 退役前的入口配置。现行生产入口由 生产机 的 Nginx 提供，见[生产部署说明](../../docs/productionDeployment.md)。旧配置中，网关主机的全部路径都转发到同一进程，不按代理解码后的 `/v1` 前缀分流。仅信任 Cloudflare 官方网段提供的客户端 IP，未知 Host 返回 421。

## 关键约定

- 所有在线模型调用必须经 `/v1` 网关实时查库核验 `sid`、用户状态与模型权益并预扣积分，不使用缓存放行计费请求（见 [`AGENTS.md` 三租户身份与 Cloud SSO](../../AGENTS.md#三租户身份与-cloud-sso详见-docscloudssomd)）。
- 网关须在 SSO 完成初始化后启动，Host/Origin 校验直接比对配置中的 `CODA_GATEWAY_ORIGIN`（未设置时与 `CODA_SSO_ORIGIN` 同源，不得与站点 Origin 相同），不信任未经验证的转发头（见 [`AGENTS.md` 三租户身份与 Cloud SSO](../../AGENTS.md#三租户身份与-cloud-sso详见-docscloudssomd)）。
- 所有路径（包括编码斜杠、重复斜杠和不存在的接口）都先经过安全响应头、Host/Origin、IP 限流与 Bearer 认证，再解析请求体（常规接口为 JSON，`/v1/images/edits` 为受控大小与魔数校验的 `multipart/form-data`）并匹配业务路由；不把非规范路径解码后重写成业务请求。认证后的未匹配请求统一返回 OpenAI 格式的 `404 not_found`，不使用 Express 默认 HTML 错误页。
- HTTPS 网关设置一年 HSTS（不含 `includeSubDomains` / `preload`）、默认拒绝资源的 CSP、`no-referrer` 和 Permissions Policy，错误响应同样 `no-store`。
- 线上网关域名为 `https://gateway.codabot.app`（见 [`AGENTS.md` 本地测试与桌面落地](../../AGENTS.md#本地测试与桌面落地)）。

## 相关文档

- [三租户身份与 Cloud SSO](../../docs/cloudSso.md)
- [模块边界](../../docs/moduleBoundaries.md)
- [NewAPI 接入说明](../../docs/newApiIntegration.md)
- [媒体兼容层](../../docs/mediaCompatibilityLayer.md)
