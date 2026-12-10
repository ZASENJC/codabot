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

- 依赖 `@coda/file` 和 `@coda/i18n`；Express 声明为同伴依赖。
- [轻量工作台服务](../../apps/lite/server)使用本包提供路由挂载、输入校验与统一响应。
- 路由生成默认挂载在 `/api` 下，宿主可覆盖；字段校验默认读取请求体，不将解析结果写回请求。
- 本包提供工具而不单独启动 HTTP 服务；具体路由装配、请求授权和业务规则由宿主负责。

## `ai` 入口的流式请求边界

`ai` 入口目前只有 `apps/lite/server` 使用（客户端已收敛为单 Rust 宿主）。

- **Windows Bun `>= 1.4.0`**：原生 `fetch` 在部分模型服务返回 200 后读取 SSE 会报 `ECONNRESET`，因此改用按需加载的 npm Undici `request`（经 `undici/index.js` 引入，避免被 Bun 映射回原生实现）并以 `Readable.toWeb` 转为标准 `Response`；代理禁用 HTTP/2（`allowH2: false`），响应头超时 10 分钟、块间空闲超时 5 分钟，代理沿用 HTTP(S) 代理环境变量、`ALL_PROXY` 与 `NO_PROXY`。其他运行环境继续用原生 `fetch`。
- **所有平台**：请求统一经 `trackedFetch` 保留鉴权、幂等键与错误摘要（最多 8 KiB）；流式请求声明 `Accept-Encoding: identity`；模型接口不跟随重定向，也不关闭 TLS 校验。生成请求默认不重试；宿主传入 `createModelRetry()` 时，流式请求只在网关以 `X-Coda-Retry-Safe`、`X-Coda-No-Charge` 或 `X-Partner-No-Charge`（头值 `1` 或 `true`，大小写不敏感）声明未计费且状态为 429 / 502 / 503 / 504 时，按 `Retry-After` 换新请求号重试，或在建连失败（请求未送达）时沿用原请求号重试，每个模型步骤共计最多 3 次（等待超过 60 秒即放弃）；同一组头值也用于识别错误的 `noCharge` 标记。

## 常用命令

在本包目录执行：

| 命令 | 用途 |
| --- | --- |
| `bun run typecheck` | 执行本包 TypeScript 类型检查。 |

## 相关规范

- [仓库模块边界](../../AGENTS.md#模块边界)
- [多用户后端](../../docs/cloudRuntime.md)
