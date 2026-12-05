# `coda-harness`（`crates/codaHarness`）

Coda Harness 专属 Rust 后端模块 crate，隶属于客户端 workspace 成员（详见 [`docs/productFamily.md`](../../docs/productFamily.md) 第 3.2、4.4、5、7.6 节及 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md)）。由 `crates/codaRuntime` 的 `harness` Cargo feature 按构建档可选链接：Coda Bot 与独立 `Coda Harness` App 链接本 crate，不包含 Harness 的独立桌面 App（如 `Coda for Work`、`Coda for Science`）通过 `--no-default-features` 不链接本 crate。

## 公开模块与职责

- `src/lib.rs`：
  - `harnessSpec`：Harness 前端签名模块包规格（`ModuleSpec { kind: "harness", expectedHostVersion: 2 }`），供 `crates/codaRuntime/src/routes/workbench.rs` 下载与验签使用。
  - `validateCodingDirectory(path)` / `WorkspaceDirError`：先經 `coda_core::path::normalizeDirectoryInput` 去空白/外層引號與 URI，攔截 Windows 下誤填的 Linux POSIX 路徑（`WindowsPosixPath`），並透過 `coda_core::path::canonicalizePath` 支援 Windows 本機及 WSL UNC（`\\wsl.localhost\...` / `\\wsl$\...`）目錄校驗（`NotAbsolute`/`WindowsPosixPath`/`NotFound`/`NotDirectory`）。
  - `isHarnessRoutePath(path)`：判定请求路径是否属于 Harness 专属路由前缀（`/api/harness/`）。

## 规划演进（H0，尚未实施）

- 远程 VPS 侧边栏（纯 Rust `russh` 多路复用、独立 `tmux` 确认式持久化、`vt100` 真实 TUI 双消费操控、零驱动双向本地镜像同步、SFTP 拖拽与严格单向隔离）的立项与架构设计详见 [`docs/harnessRemoteDesign.md`](../../docs/harnessRemoteDesign.md)。

## 常用命令

```sh
CARGO_NET_OFFLINE=true cargo check --locked -p coda-harness
CARGO_NET_OFFLINE=true cargo clippy --no-deps --locked -p coda-harness -- -D warnings
```
