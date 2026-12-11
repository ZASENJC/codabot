# `coda-plugin-host`（`crates/codaPluginHost`）

桌面端基于 `rquickjs`（QuickJS）的受限 JavaScript 运行时宿主，承担两项职责：(1) 运行 v2 工具插件（`ToolPluginV2`）；(2) 在进程内沙箱执行 `@coda/bot` 纯策略逻辑。完整插件与内嵌规范见 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md)。

## 模块结构

| 路径 | 职责 |
| --- | --- |
| `src/lib.rs`、`src/worker.rs` | `PluginHost` 与 `PluginSession`：管理 QuickJS 实例池、虚拟模块 `@coda/host`（`call` / `events`）注入、异步宿主桥接与执行生命周期 |
| `src/module.rs` | 受限 v2 模块（`/*! codaModule:<JSON> */`）装载与调用适配 |
| `src/validate.rs`、`src/cancel.rs`、`src/error.rs` | 插件源码/清单前置校验、具名挂钟期限与取消信号联动、统一错误映射 |
| `src/policy/` | `PolicyWorker`：编译期通过 `packages/bot/buildPolicy.rs` 调用 `coda-bundler`（`oxc`）将 `@coda/bot` 白名单源码打包为 `botPolicy.js` 并 `include_str!` 内嵌，在独立 QuickJS 实例中只执行 `src/policy/op.rs` 的 `PolicyOp` 白名单操作（如 `prompt`、`senderTools`、`botToolPolicy`、`review`、记忆提取与链接审查的构建/解析） |

## 运行配额与边界

- **实例与内存配额**：上限 64 个活跃实例、8 路并发；单个运行时限制 `32 MiB` 堆内存、`512 KiB` 调用栈、单次同步求值 `1.5s` JS CPU 预算。
- **挂钟期限**：`ExecuteRequest.timeout` 缺省 `120s`；上限 `1800s`；`coda-runtime` 的执行器与服务桥对 `ffmpeg` / `asr` / `media` 放宽至 `660s`，对等待主人回答的 `question` 放宽至 `1800s`，超时或取消立即中断在途宿主请求。
- **跨语言更新提醒**：修改 [`packages/bot`](../../packages/bot/readme.md) 源码后，必须重编本 crate 以刷新内嵌的 `botPolicy.js`。

## 常用命令

```sh
cargo check -p coda-plugin-host --locked
cargo clippy -p coda-plugin-host --locked
```
