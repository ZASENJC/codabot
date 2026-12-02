# `coda-harness`（`crates/codaHarness`）

Coda Harness 专属 Rust 后端模块 crate，隶属于客户端 workspace 成员（详见 [`docs/productFamily.md`](../../docs/productFamily.md) 第 3.2、4.4、5、7.6 节及 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md)）。由 `crates/codaRuntime` 的 `harness` Cargo feature 按构建档可选链接：Coda Bot 与独立 `Coda Harness` App 链接本 crate，不包含 Harness 的独立桌面 App（如 `Coda for Work`、`Coda for Science`）通过 `--no-default-features` 不链接本 crate。

## 公开模块与职责

- `src/lib.rs`：
  - `harnessSpec`：Harness 前端签名模块包规格（`ModuleSpec { kind: "harness", expectedHostVersion: 1 }`），供 `crates/codaRuntime/src/routes/workbench.rs` 下载与验签使用。
  - `validateCodingDirectory(dir, workspaceDir, dataDir, botsDir)` / `WorkspaceDirError`：编程工作区目录边界校验，拒绝空路径、系统根目录以及位于客户端数据目录或 Bot 工作区内部的路径。
  - `isHarnessRoutePath(path)`：判定请求路径是否属于 Harness 专属路由前缀（`/api/harness/`）。

## 常用命令

```sh
CARGO_NET_OFFLINE=true cargo check --locked -p coda-harness
CARGO_NET_OFFLINE=true cargo clippy --no-deps --locked -p coda-harness -- -D warnings
```
