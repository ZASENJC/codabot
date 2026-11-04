# 跨端接力 Worker (`apps/lite/relayWorker`)

基于 Cloudflare Workers 与 Durable Objects 的跨端接力数据链路中继，按“用户 + 电脑”多路复用转发浏览器与桌面客户端之间的页面和接口流量。

## 目录结构

`src/` 下无子目录，包含单文件入口：

| 路径 | 用途 |
| --- | --- |
| `src/index.ts` | Worker 入口与 `RelayTunnel` Durable Object 实现：AES-256-GCM 票据解密、向 Web 工作台续签/核验票据、桌面端 `/__relay/agent` WebSocket 接入、浏览器 `/__relay/enter` 进入与请求流控转发 |

## 与其他应用和包的边界

- **调用方**：当管理员在 SSO 后台将跨端接力链路切到 Worker 时，桌面端（`apps/desktop/server/src/utils/mobileLink/cloudRelay.ts`）连接 `/__relay/agent` 建立长连接，用户浏览器访问 `relay.toneagent.app` 经该 Worker 将页面与接口请求转发给所选桌面。
- **依赖的 `@coda/*` 包**：无（本目录不设 `package.json`，仅依赖 Cloudflare Workers 运行时 `cloudflare:workers`）。
- **边界与不做事项**：与仓库内其他应用源码互不导入，只经 HTTP / WebSocket 交互；**不签发票据、不保存任何工程内容或状态副本**，只在内存中转发字节流；浏览器进入票据换取、续签及所有非只读（写）请求的每次实时核验均通过 `POST ${WORKBENCH_ORIGIN}/api/cloud/relay/renew` 回调 Web 工作台（`apps/lite/server`）完成。

## 开发与构建命令

本目录未设 `package.json`，仓库根 `package.json` 亦无对应脚本。按 `wrangler.jsonc` 注释说明，在本目录使用 Wrangler CLI 操作：

- `bunx wrangler@4 secret put RELAY_TICKET_SECRET`：写入与 Web 工作台 `CODA_RELAY_TICKET_SECRET` 一致的 64 位十六进制密钥
- `bunx wrangler@4 deploy`：部署 Worker 与 `RelayTunnel` Durable Object

## 部署相关文件

- `wrangler.jsonc`：Cloudflare Workers 配置文件，声明自定义域名 `relay.toneagent.app`、`RelayTunnel` Durable Object 绑定与 SQLite 迁移，以及默认环境变量 `WORKBENCH_ORIGIN`（`https://web.toneagent.app`）。
- `worker-configuration.d.ts`：Cloudflare Workers 运行时类型声明文件。
- `tsconfig.json`：Worker 独立 TypeScript 编译检查配置。

## 关键约定

- 跨端接力工程文件夹始终留在桌面本机，中继只在内存中按帧协议多路复用转发，不落盘、不恢复云端工程副本（见 [`AGENTS.md` 工程清单与工程位置](../../../AGENTS.md#工程清单与工程位置详见-docscrossdevicehandoffmd)）。
- 接力票据仍由 Web 工作台签发，写请求必须每次回 Web 工作台实时核验登录会话（见 [`AGENTS.md` 工程清单与工程位置](../../../AGENTS.md#工程清单与工程位置详见-docscrossdevicehandoffmd)）。

## 相关文档

- [跨端接力](../../../docs/crossDeviceHandoff.md)
- [三租户身份与 Cloud SSO](../../../docs/cloudSso.md)
- [模块边界](../../../docs/moduleBoundaries.md)
