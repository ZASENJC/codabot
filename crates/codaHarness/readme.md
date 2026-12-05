# `coda-harness`（`crates/codaHarness`）

Coda Harness 专属 Rust 后端模块 crate，隶属于客户端 workspace 成员（详见 [`docs/productFamily.md`](../../docs/productFamily.md) 第 3.2、4.4、5、7.6 节及 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md)）。由 `crates/codaRuntime` 的 `harness` Cargo feature 按构建档可选链接：Coda Bot 与独立 `Coda Harness` App 链接本 crate，不包含 Harness 的独立桌面 App（如 `Coda for Work`、`Coda for Science`）通过 `--no-default-features` 不链接本 crate。

## 公开模块与职责

- `src/lib.rs`：
  - `harnessSpec`：Harness 前端签名模块包规格（`ModuleSpec { kind: "harness", expectedHostVersion: 2 }`），供 `crates/codaRuntime/src/routes/workbench.rs` 下载与验签使用。
  - `validateCodingDirectory(path)` / `WorkspaceDirError`：先經 `coda_core::path::normalizeDirectoryInput` 去空白/外層引號與 URI，攔截 Windows 下誤填的 Linux POSIX 路徑（`WindowsPosixPath`），並透過 `coda_core::path::canonicalizePath` 支援 Windows 本機及 WSL UNC（`\\wsl.localhost\...` / `\\wsl$\...`）目錄校驗（`NotAbsolute`/`WindowsPosixPath`/`NotFound`/`NotDirectory`）。
  - `isHarnessRoutePath(path)`：判定请求路径是否属于 Harness 专属路由前缀（`/api/harness/`）；当前尚无调用方，按远程 VPS 设计在 H1a-1 接入路由挂载与裁剪判定。

- `src/remote/`（远程 VPS 中枢，H1a-1 实施中）：`RemoteHub` 为应用级常驻入口，供 `crates/codaRuntime` 的 `/api/harness/remote/*` 路由调用。
  - `api.rs`：路由与事件流序列化类型，与 `packages/contracts/src/harnessRemote.ts` 逐字段对应。
  - `pty.rs`：连接层与终端层之间唯一的 PTY 接口（`PtySpec`、`PtyEvent`、`PtyControl`、`PtyIo`）。
  - `hosts.rs` / `connection.rs` / `hubHosts.rs`：主机档案、指纹与 `~/.ssh` 只读导入，`russh` + `ring` 连接池与认证。
  - `terminal.rs` / `stream.rs` / `hubTerminals.rs`：`PtyHub`（`vt100` 屏幕、唯一终端应答者、输入排序）与单条多路复用事件流。
  - `SecretStore`：凭据存取接口，由宿主以系统钥匙串实现，明文不出 Rust。

## 规划演进（H0.3，尚未实施）

- 远程 VPS 侧边栏（`russh` + `ring` 多路复用、独立 `tmux -L coda-harness -f /dev/null` 确认式持久化、`PtyHub` 唯一终端应答者与 `vt100` 屏幕、参照 Magpie 的原生 TUI 适配器操控与人机同控、文件拖入与自动清理、零驱动工作树镜像同步、SFTP 文件栏拖进拖出、传输调优与前台优先、外传闸门与严格单向隔离）的立项与架构设计详见 [`docs/harnessRemoteDesign.md`](../../docs/harnessRemoteDesign.md)（H0.3 修订，尚未实施）。

## 常用命令

```sh
CARGO_NET_OFFLINE=true cargo check --locked -p coda-harness
CARGO_NET_OFFLINE=true cargo clippy --no-deps --locked -p coda-harness -- -D warnings
```
