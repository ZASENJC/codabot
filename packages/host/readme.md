# `@coda/host`（C1，线路版本 1）

这是 v2 工具插件（`ToolPluginV2`）与受限模块后端**唯一允许有副作用的宿主调用入口**。`src/index.d.ts` 在常规 Bun/Node 环境中只暴露类型声明（无默认可执行入口是刻意设计）：

- **桌面宿主执行**：由 `crates/codaPluginHost`（`rquickjs`）注入虚拟模块 `@coda/host`（导出 `call` 与 `events`），底层经进程内 `crates/codaHost`（`Invocation` / `Dispatcher`）执行权限交集校验。
- **静态源码检查入口**：脚手架与构建器使用 `@coda/host/source`（`./src/source.ts`）扫描并校验插件导入图，确保打包产物仅保留 `@coda/host` 唯一外部导入。

完整 C1–C4 契约、权限交集算法与安全红线唯一以 [`docs/developerWhitepaper.md` 第 3 章](../../docs/developerWhitepaper.md#3-跨语言契约体系c1c4与原生内置工具规范) 为准。

```ts
import { call } from "@coda/host";

const items = await call("fs.list", { path: { root: "workspace", relative: "" } }, signal);
```

## 协议与调用模型

- `@coda/contracts/hostApi` 的 `hostOperations` 是所有方法名、输入参数、成功返回结构与受信 `service` 子动作的唯一权威定义，必须与 [`crates/codaHost/src/service.rs`](../../crates/codaHost/src/service.rs) 保持同步。
- `HostCall`（`version: 1, id, method, input`）与 `HostReply`（同 `id`、`state: "ok" | "error"`）按 `id` 关联；错误保留 `status`、`code`、`message`。
- `HostCancel` 由传入 `call(..., signal)` 的 `AbortSignal` 触发，仅取消当前插件实例该 `id` 的在途请求并释放关联资源。
- `events(signal)` 仅推送归属当前插件实例的事件；插件卸载或 `signal` 中止即关闭订阅。
- 文件字节、HTTP 二进制响应体与 WebSocket 二进制帧以标准 Base64 传输，WebSocket 文本帧保持 UTF-8 字符串；大响应通过 `fetch.stream` / `fetch.read` / `fetch.close` 分块读取。

## 宿主强制边界摘要

1. **实时权限取交集**：每次调用由 Rust 宿主按 `清单声明 (declared) ∩ 主人已授权 (granted) ∩ 本次调用上下文 ∩ 设备限制` 计算有效能力，绝不信任插件自报身份、路径或字符串句柄。
2. **文件与租约（`fs.*` / `lease.*`）**：仅限具名根 + 相对路径，阻断越界、符号链接与重解析点，接入宿主唯一 `WriteQueue`；`lease.*` 不开放强制接管。
3. **网络与凭据（`fetch.*` / `socket.*` / `secretStore`）**：仅限精确列名的公网 `https://` origin，核验全部 DNS 结果并绑定实际公网 IP，禁止重定向、私网、回环及纯 TUN Fake-IP（`198.18.0.0/15`）；内置插件单次只读例外须满足白皮书第 3.1 节全部四项条件；插件外部账号凭据存入系统钥匙串，WebSocket 鉴权帧统一经 `socket.authenticate` 在 Rust 内构造，明文令牌绝不进插件或日志。
4. **私有存储与业务桥（`kv` / `sqlite` / `ffmpeg` / `asr` / `browser` / `routes` / `service`）**：KV 仅限按实例隔离的私有空间，`sqlite.transaction` 已在契约中定义但原生宿主尚未实现（一律 403）；子进程与浏览器不暴露原生 shell 或任意 CDP socket；私有路由由宿主另起 `127.0.0.1:0` 监听并按每次注册的随机令牌核验，不挂在主服务路由上；`service` 仅转发已登记动作并继续受 `toolsForSender()` 与 `reviewToolCall()` 约束。
