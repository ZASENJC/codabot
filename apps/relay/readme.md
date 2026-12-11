# 跨端接力中继服务 (`apps/relay`)

基于 Cloudflare Workers 与 Durable Objects 的跨端接力中继，部署为 Worker `coda-relay`（`https://relay.codabot.app`）。只依赖 SSO，不依赖线上 Web（`apps/lite/server`）：Web 下线时桌面注册、设备列表、开关、App 接力与内网直连的首次信任都照常可用，只有浏览器接力入口不可用。

## 目录结构

| 路径 | 用途 |
| --- | --- |
| `src/index.ts` | Worker 入口：按路径分发到电脑连接、设备接口、App 数据通道与浏览器入口；浏览器票据解密与回 Web 续签 |
| `src/token.ts` | SSO 工作台访问令牌核验：取 `${SSO_ORIGIN}/oidc/jwks` 本地验 ES256，需要时调 `${SSO_ORIGIN}/api/auth/me` 实时核验 |
| `src/relayAccount.ts` | `RelayAccount` Durable Object：每个账号一个实例，保管该账号所有电脑的休眠 WebSocket、设备与客户端元数据，并按帧转发接力请求 |
| `src/shared.ts` | 环境变量类型、统一响应与公共常量 |

## 接口

| 路径 | 调用方 | 鉴权 |
| --- | --- | --- |
| `GET /__relay/agent`（WebSocket） | Tauri 桌面（Rust `RelayAgent`（`crates/codaCore/src/desktopAccount/relayAgent.rs`）持有出站连接并交本机原生路由处理） | 升级请求 `Authorization: Bearer <工作台令牌>`，只接受 `azp=codaDesktop`，本地验签 + 实时核验；之后每 4 分钟发 `{"t":"auth","token"}` 续验 |
| `GET /__relay/devices` | 桌面、安卓、线上 Web | Bearer，`azp` 为 `codaDesktop` 或 `codaWorkbench`，本地验签 |
| `POST /__relay/toggle` `{deviceId, enabled}` | 桌面、安卓、线上 Web | Bearer，同上，实时核验；`Origin` 必须是本服务 |
| `POST /__relay/client` | 作为客户端的桌面或安卓（`crates/codaRuntime/src/routes/connection/`） | Bearer，`azp=codaDesktop`，实时核验；`Origin` 必须是本服务 |
| 任意路径 + `x-coda-relay-device` | App 数据通道（`crates/codaRuntime/src/routes/connection/`） | Bearer，`azp=codaDesktop`；读请求本地验签，写请求实时核验且 `Origin` 必须是本服务；不带 Cookie |
| `GET /__relay/enter?t=` 与其余路径 | 浏览器接力（线上 Web 签发的进入票据） | `__Host-codaRelay` Cookie 票据；写请求每次、读请求过期后回 Web 续签，比对 `x-coda-user` |
| `GET /api/cloud/relay/exit` | 浏览器接力页面 | 清除接力 Cookie 并回到线上 Web |

令牌一律校验 `alg=ES256`、已知 `kid`、`typ=at+jwt`、`iss=${SSO_ORIGIN}/oidc`、`aud=codaWorkbench`、`scope` 含 `coda.workbench` 与有效期。账号实例只按令牌（或 Web 签发的票据）里的 SSO 用户 ID 选定，实例再核对自己的归属；客户端传入的任何内部头在入口被清除。

## 与其他应用和包的边界

- **调用方**：桌面与安卓客户端共用的 Rust 宿主（`crates/codaCore/src/desktopAccount/`、`crates/codaRuntime/src/routes/connection/`），以及线上 Web 的浏览器入口（`apps/lite/server/src/utils/cloud/relay.ts`）。客户端经在线身份服务公开 `GET /api/meta` 的 `relay`（`mode` 与 `workerOrigin`）读取本服务地址：`mode = worker` 时连本 Worker；`mode = server` 时改连服务端提供的同一套 `/__relay/*` 接口（桌面与线上 Web 用工作台同源地址，iOS 用 `relay.origin`，缺省为 SSO 同源），不经本 Worker。
- **出站**：只访问配置的 `SSO_ORIGIN`（公钥与实时核验）和 `WORKBENCH_ORIGIN`（浏览器票据续签），都是固定 HTTPS 根地址，不跟随重定向。
- **依赖**：无 `@coda/*` 包，本目录不设 `package.json`，只用 Cloudflare Workers 运行时与 Web Crypto。与仓库内其他应用源码互不导入，只经 HTTP / WebSocket 交互。
- **不做的事**：不保存任何工程内容，请求与响应只在内存中按帧转发；不签发令牌或浏览器票据。

## 开发与部署

- `bunx tsc -p apps/relay/tsconfig.json`：类型检查（根 `typecheck` 不覆盖本目录）。
- `bunx wrangler@4 types`：改 `wrangler.jsonc` 后在本目录重新生成 `worker-configuration.d.ts`（已被 Git 忽略）。
- `bunx wrangler@4 secret put RELAY_TICKET_SECRET`：写入与线上 Web `CODA_RELAY_TICKET_SECRET` 相同的 64 位十六进制密钥（只用于浏览器入口）。
- `bunx wrangler@4 deploy`：在本目录部署 Worker 与 `RelayAccount`。`SSO_ORIGIN`、`WORKBENCH_ORIGIN` 写在 `wrangler.jsonc`。

## 关键约定

- 帧协议参照 yetone/alma-relay（MIT）的 protocol 2，与桌面 `crates/codaCore/src/desktopAccount/relayAgent.rs` 一致；每个请求最多 4 MiB 未确认，每台电脑最多 256 个并发请求，单次请求体上限 100 MB。
- 转发流生命周期护栏：上传空闲上限 60 秒、响应头等待上限 120 秒、响应流无数据空闲上限 180 秒；SSE（`text/event-stream`）最长存活 10 分钟后平滑关闭（存活客户端由 `EventSource` 自动重连），非 SSE 流最长 15 分钟，避免半开或空闲长流阻止 Durable Object 进入 WebSocket 休眠。
- Worker 配置显式启用 Observability（Logs + Traces）、`limits.cpu_ms: 10000` 并关闭 `workers_dev` 与 `preview_urls`。
- 每个账号最多 10 台电脑；离线电脑的元数据（含内网地址与证书）保留 7 天，客户端记录最多 16 条。
- 跨端接力工程文件夹始终留在桌面本机（见 [`AGENTS.md` 工程清单与工程位置](../../AGENTS.md#工程清单与工程位置详见-docscrossdevicehandoffmd)）。

## 相关文档

- [跨端接力](../../docs/crossDeviceHandoff.md)
- [模块边界](../../docs/moduleBoundaries.md)
- [宿主机桌面远程控制立项设计](../../docs/remoteDesktopDesign.md)（远控信令作为宿主机 `/api/remoteDesktop/*` 路由经现有请求转发，转发协议不改、不承载视频流；RD2c 规划新增官方中转凭据签发 `POST /__relay/turn`，尚未实现）
