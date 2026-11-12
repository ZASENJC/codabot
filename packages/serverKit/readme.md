# 服务端共享工具

`@coda/server-kit` 提供服务端路由生成、响应、校验和其他跨宿主工具。

## 公开入口

| 入口 | 源码 | 职责 |
| --- | --- | --- |
| `@coda/server-kit/routes` | [src/routes.ts](./src/routes.ts) | 从路由文件生成挂载代码，可由宿主指定挂载路径 |
| `@coda/server-kit/i18n` | [src/i18n.ts](./src/i18n.ts) | 请求语言上下文、翻译和校验文案 |
| `@coda/server-kit/response` | [src/response.ts](./src/response.ts) | 响应结构、错误转换和安全错误摘要 |
| `@coda/server-kit/middleware` | [src/middleware.ts](./src/middleware.ts) | 基于 Zod 的请求字段校验中间件 |
| `@coda/server-kit/net` | [src/net.ts](./src/net.ts) | Origin、受信代理与客户端 IP 工具 |
| `@coda/server-kit/rateLimit` | [src/rateLimit.ts](./src/rateLimit.ts) | 进程内固定窗口计数与限流 |
| `@coda/server-kit/platform` | [src/platform.ts](./src/platform.ts) | 宿主类型和运行平台能力信息 |
| `@coda/server-kit/files` | [src/files.ts](./src/files.ts) | 文件响应及工作区路径规范化、边界检查 |
| `@coda/server-kit/textSnapshot` | [src/textSnapshot.ts](./src/textSnapshot.ts) | 文本编码、解码与内容版本摘要 |
| `@coda/server-kit/plugins` | [src/plugins.ts](./src/plugins.ts) | 节点和文件扩展的元数据解析与校验 |
| `@coda/server-kit/ai` | [src/ai/index.ts](./src/ai/index.ts) | 模型上下文与引用校验、`openai-completions` / `openai-responses` / `anthropic-messages` 流式调用、协议探测缓存与零输出前置安全回退及请求文件处理 |

## 职责与边界

- 依赖 `@coda/file`、`@coda/identity` 和 `@coda/i18n`；Express 声明为同伴依赖。
- [桌面服务](../../apps/desktop/server)、[桌面外壳](../../apps/desktop/shell)、[移动宿主](../../apps/desktop/mobile)、[SSO 服务](../../apps/sso/server)、[模型网关](../../apps/gateway)、[轻量工作台服务](../../apps/lite/server)和 [`@coda/sso-data`](../ssoData) 使用本包。
- 路由生成默认挂载在 `/api` 下，宿主可覆盖；字段校验默认读取请求体，不将解析结果写回请求。
- 本包提供工具而不单独启动 HTTP 服务；具体路由装配、请求授权和业务规则由宿主负责。

## Windows 流式模型请求

开发、构建及 Windows 客户端统一使用 Bun 1.4.0+。Windows Bun 原生 `fetch` 在部分模型服务返回 HTTP 200 后读取 SSE 时会报 `ECONNRESET`。`ai` 入口在 Windows Bun `>= 1.4.0` 下使用项目已有的 Undici 8.12.3 npm `request`，通过 `Readable.toWeb` 转为标准 `Response`（排除 Linux 容器等 Bun 1.3.x 环境，避免模块求值触发 `CacheStorage` 报错）；不能直接用 Undici `fetch`，其响应流在该运行时下可能吞掉取消或断连通知，导致 Agent 会话一直占用。Undici 代理显式禁用 HTTP/2（`allowH2: false`，覆盖直连与代理 TLS 隧道，避免 Bun `node:http2` 流定时器收到数据帧不续期导致流式长回复在 `bodyTimeout` 截断及探针阻塞后续同源请求），开启双栈连接回退，并将响应头超时对齐模型 SDK 的 10 分钟、块间空闲超时设为 5 分钟。取消和连接错误由 Node 响应流传给模型 SDK，并释放当前运行。

请求仍经同一个 `trackedFetch` 保留鉴权、幂等键、错误摘要（最多 8 KiB，带 5 秒非阻塞保护）和流式读取。流式模型请求默认声明 `Accept-Encoding: identity`，避免反向代理对 SSE 事件流做块缓冲压缩；非流式请求与上游错误响应仍由 Undici 解压拦截器流式解压；HEAD、204、205、304 不创建响应正文。模型接口不跟随重定向，`manual` 保留原始响应，否则报错；不自动重试生成请求，也不关闭 TLS 校验。使用 `undici/index.js` 避免 Bun 将裸模块名映射到内置实现。代理沿用 HTTP(S) 代理环境变量及 `ALL_PROXY` 回退，`NO_PROXY` 由 Undici 处理；不修改 Windows 系统代理。其他运行环境继续使用原生 `fetch`。

## 常用命令

在本包目录执行：

| 命令 | 用途 |
| --- | --- |
| `bun run typecheck` | 执行本包 TypeScript 类型检查。 |

## 相关规范

- [仓库模块边界](../../AGENTS.md#模块边界)
- [Cloud SSO：模块与目录](../../docs/cloudSso.md#2-模块与目录)
