# `coda-contracts`（`crates/codaContracts`）

`src/clientRoutes.rs` 与 `generated.rs` 同步生成。它提供原生调用通道、产品登记和操作权限级别，实际设备及会话鉴权由运行时负责。生成入口见[共享契约](../../packages/contracts/readme.md)。

客户端 C1–C4 跨语言契约的 Rust 生成类型库，位于客户端 crate 依赖图的最底层（只依赖 `serde`、`serde_json` 及生成代码所需的 `chrono`、`regress`）。完整契约规则与重新生成流程唯一以 [`docs/developerWhitepaper.md` 第 3 章](../../docs/developerWhitepaper.md#3-跨语言契约体系c1c4与原生内置工具规范) 为准。

## 文件与导出

| 文件 | 说明 |
| --- | --- |
| `src/generated.rs` | 由 [`packages/contracts/scripts/exportContracts.ts`](../../packages/contracts/scripts/exportContracts.ts) 导出 Draft-07 JSON Schema 后经 `cargo typify --no-builder` 生成，**严禁手改** |
| `src/lib.rs` | `pub use generated::*` 重新导出全部生成类型（如 `HostCall`、`HostReply`、`KernelEvent`、`KernelContent`、`SessionHeader`、`SessionEntry`、`ToolDescriptor`、`PluginManifestV2`、`ApiInventory`），另含可选 `metadata` 的反序列化辅助 |

## 使用与同步边界

- **严禁手改生成文件**：需要增改字段或消息类型时，先修改 `packages/contracts/src/` 中的 Zod 定义，再按白皮书第 3.4 节执行导出命令，将 TS、JSON Schema 与本 crate 改动一并提交。
- **反序列化不等于授权**：`serde` 反序列化不会完整校验 `const`、Zod `refine`、规范化 URL、严格 SemVer、相对路径边界与资源归属；上层 `coda-host`、`coda-kernel` 与 `coda-runtime` 必须显式完成语义与权限核验。

## 常用命令

```sh
cargo check -p coda-contracts --locked
```
