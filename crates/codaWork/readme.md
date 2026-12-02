# `coda-work`（`crates/codaWork`）

Coda for Work 专属 Rust 后端模块 crate，隶属于客户端 workspace 成员（详见 [`docs/productFamily.md`](../../docs/productFamily.md) 第 3.2、5、7.6 节及 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md)）。由 `crates/codaRuntime` 的 `work` Cargo feature 按构建档可选链接：Coda Bot 与独立 `Coda for Work` App 链接本 crate，不包含 Work 的独立桌面 App（如 `Coda Harness`、`Coda for Science`）通过 `--no-default-features` 不链接本 crate。

## 公开模块与职责

- `src/lib.rs`：
  - `workbenchSpec`：Work 前端签名模块包规格（`ModuleSpec { kind: "workbench", expectedHostVersion: 5 }`），供 `crates/codaRuntime/src/routes/workbench.rs` 下载与验签使用。
  - `isWorkRoutePath(path)`：判定请求路径是否属于 Work 专属原生路由前缀（`/api/workbench/`、`/api/nodes/`、`/api/ext/`、`/api/agents/`、`/a2a/`、`/api/workspaces/projects/`）。
- `src/projects.rs`：
  - 最近工程列表（`recentProjects.json`）的规范化排序、入参校验与原子持久化原语：`orderProjects`、`parseProjectsInput`、`normalizeSavedProjects`、`readRecentProjects`、`writeRecentProjects`（供 `routes/files/directories.rs` 的 `/api/workspaces/projects/{list,save}` 与 `routes/agent/convertHistories.rs` 等宿主能力调用）。

## 常用命令

```sh
CARGO_NET_OFFLINE=true cargo check --locked -p coda-work
CARGO_NET_OFFLINE=true cargo clippy --no-deps --locked -p coda-work -- -D warnings
```
