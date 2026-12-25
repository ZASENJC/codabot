# `coda-host`（`crates/codaHost`）

C1（wire 1）插件宿主侧能力门禁与请求分发核心。v2 工具插件与受限模块通过 `@coda/host` 发起的每一次有副作用操作都必须经过本 crate 的权限交集校验。完整安全边界唯一以 [`docs/developerWhitepaper.md` 第 3.1 节](../../docs/developerWhitepaper.md#31-c1-宿主能力门禁铁律cratescodahost面向-quickjs-v2-插件) 为准。

## 模块结构

| 文件 | 职责 |
| --- | --- |
| `src/lib.rs`、`src/request.rs` | 门禁入口 `Invocation::new(&declared, &granted)`、C1 请求解码与 `Dispatcher` 分发 |
| `src/fs.rs`、`src/lease.rs` | 具名根挂载 `FsMounts`（读写删分权、阻断越界与符号链接，接入 `coda_core::storage::WriteQueue`）与受限工程租约核对 |
| `src/fetch.rs`、`src/ws.rs` | 公网精确 HTTPS/WSS 出站校验（DNS 全结果核验、远端公网 IP 固定、禁重定向、TUN Fake-IP 过滤、内置插件单次只读例外与 `socket.authenticate` 凭据注入） |
| `src/secret.rs`、`src/kv.rs`、`src/session.rs` | 插件私有外部凭据句柄校验（对接 `coda_core::credentials::Vault`）、按实例哈希目录隔离的私有 KV（`kv.*`）、实例事件订阅与后台资源归属（`InstanceSession`、`InstanceRegistry`）；契约中的 `sqlite.transaction` 原生宿主尚未实现，一律 403 |
| `src/routes.rs` | 实例级回环路由 `routes.*`（`app`、`loopback`、`oauthCallback`、`mcp` 模式）的能力交集、条数与体积上限及头/状态校验；实际 `127.0.0.1` 绑定与每代令牌认证由宿主挂接的 `RouteBridge` 提供 |
| `src/service.rs`、`src/ffmpeg.rs`、`src/asr.rs`、`src/browser.rs` | 受信宿主业务桥（`ServiceBridge`、`FfmpegBridge`、`AsrBridge`、`BrowserBridge`）参数白名单校验与 trait 定义 |

`FfmpegContext.leaseClient` 仅由 Rust 宿主注入，在创建截图目录和启动转码前核对工作区租约。此字段不参与序列化，插件请求和白名单不变。

## 跨语言镜像同步约束

- 服务名枚举随 [`packages/contracts/src/hostApi.ts`](../../packages/contracts/src/hostApi.ts) 生成；各服务的动作白名单只在 `src/service.rs`（`isAllowedServiceAction`）维护，没有 TS 镜像。
- `src/ffmpeg.rs` 的参数与滤镜白名单与 [`packages/ffmpeg`](../../packages/ffmpeg/readme.md) 的 `src/browserTypes.ts`、`src/arguments.ts`、`src/filters.ts` **手工镜像对应**。
- 修改任一侧时必须同步修改另一侧，并更新相应文档。

## 常用命令

```sh
cargo check -p coda-host --locked
cargo clippy -p coda-host --locked
```
