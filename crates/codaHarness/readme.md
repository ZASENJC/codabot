# `coda-harness`（`crates/codaHarness`）

Coda Harness 专属 Rust 后端模块 crate，隶属于客户端 workspace 成员（详见 [`docs/productFamily.md`](../../docs/productFamily.md) 第 3.2、4.4、5、7.6 节及 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md)）。由 `crates/codaRuntime` 的 `harness` Cargo feature 按构建档可选链接：Coda Bot 与独立 `Coda Harness` App 链接本 crate，不包含 Harness 的独立桌面 App（如 `Coda for Work`、`Coda for Science`）通过 `--no-default-features` 不链接本 crate。

## 公开模块与职责

- `src/lib.rs`：
  - `harnessSpec`：Harness 前端签名模块包规格（`ModuleSpec { kind: "harness", expectedHostVersion: 3 }`），供 `crates/codaRuntime/src/routes/workbench.rs` 下载与验签使用。
  - `validateCodingDirectory(path)` / `WorkspaceDirError`：先經 `coda_core::path::normalizeDirectoryInput` 去空白/外層引號與 URI，攔截 Windows 下誤填的 Linux POSIX 路徑（`WindowsPosixPath`），並透過 `coda_core::path::canonicalizePath` 支援 Windows 本機及 WSL UNC（`\\wsl.localhost\...` / `\\wsl$\...`）目錄校驗（`NotAbsolute`/`WindowsPosixPath`/`NotFound`/`NotDirectory`）。
  - `isHarnessRoutePath(path)`：判定请求路径是否属于 Harness 专属路由前缀（`/api/harness/`），由 `crates/codaRuntime` 的 `harnessRemote` 路由匹配调用。

- `src/remote/`（远程 VPS 中枢，H1a-1、H1a-2 与 H1b 已合入 `dev`，H2a 实施中）：`RemoteHub` 为应用级常驻入口，供 `crates/codaRuntime` 的 `/api/harness/remote/*` 路由（共 49 条，均经严格本机守卫）与 `harnessRemote` 原生工具调用。依赖 `russh`（仅 `ring`，不含 `aws-lc`）、`russh-sftp`、`vt100`、`sha2`、`regex`、`zeroize`。
  - `mod.rs`：`RemoteHub`、`SecretStore`（凭据存取接口，由宿主以系统钥匙串 `harnessSsh` 作用域实现，明文不出 Rust）与 `RemoteError`。
  - `api.rs`：路由与事件流序列化类型，与 `packages/contracts/src/harnessRemote.ts` 逐字段对应。
  - `hosts.rs`：主机档案 `sshHosts.json` 与指纹 `knownHosts.json` 的原子读写，凭据只存不透明句柄。
  - `sshConfig.rs`：`~/.ssh/config` 只读解析与导入预览，绝不回写。
  - `knownHosts.rs`：本机 `~/.ssh/known_hosts` 指纹只读参考，绝不写入。
  - `transport.rs`：TCP 与握手，强制校验服务器公钥，显式拒绝一切服务端发起的通道（转发、agent、X11）。
  - `auth.rs`：认证（ssh-agent、密钥文件、导入私钥、密码、keyboard-interactive），错误信息不含凭据。
  - `connection.rs`：每主机一条连接的连接池，`nodelay`、keepalive、断线指数退避重连与会话通道配额；提供 PTY 通道、短命令 `exec()`（每主机最多 2 条并发）、辅助通道 `openAux()`（如 SFTP，最多 2 条）、`openDirectTcpip()`、`events()` 与 `epoch()`。
  - `pty.rs`：连接层与终端层之间唯一的 PTY 接口（`PtySpec`、`PtyEvent`、`PtyControl`、`PtyIo`）。
  - `ptyChannel.rs`：在已认证连接上打开 PTY 会话通道并包装为 `PtyIo`，读循环始终及时读空通道。
  - `screen.rs`：`vt100` 屏幕模型、查询应答器与「自清屏以来绘制文字」扫描器。
  - `terminal.rs`：`PtyHub`（唯一终端应答者、now / plain / seen 视图、2000 行回滚、按 `inputSeq` 去重排序写入）；控制权持有方（我控制 / Harness 接管中，绑定对话回合）、`ControlLease` 与接管期间真人按键收回；tmux 终端断线后的 `reconnecting` 与接回。
  - `stream.rs`：单条多路复用 NDJSON 事件流，约 16 ms 合批，单终端积压超 1 MiB 时改发快照。
  - `hubHosts.rs` / `hubTerminals.rs`：`RemoteHub` 的主机与连接方法、终端与事件流方法。
  - `remoteExec.rs`：结构化短命令通道（`ExecOptions` / `ExecOutput`），供探针、tmux 管理与痕迹统计使用，不干扰 TUI 画面。
  - `remoteShell.rs`：远端 shell 约定（`shellQuote`、受管 `tmux -L coda-harness -f /dev/null`、唯一可写缓存目录 `${XDG_CACHE_HOME:-~/.cache}/coda-harness/` 与上传目录表达式）。
  - `tmux.rs` / `persist.rs` / `probe.rs`：受管 tmux 会话（独立 socket、空配置、受管选项与 `session-closed` 清理钩子）、断线接回监督与只读探针。
  - `uploads.rs` / `sftp.rs`：文件与截图上传（每主机一条 SFTP 会话、流水线写入与前台优先降档、按键 1 GiB 配额）；`hubFiles.rs` / `sweep.rs` / `housekeeping.rs`：远端痕迹统计与清理、连接后与每小时清扫。
  - `forwards.rs` / `hubForwards.rs` / `portHints.rs`：本机 `127.0.0.1` 正向端口转发与终端输出中的端口提示。
  - `agentApi.rs` / `hubAgent.rs`：本地 Harness 原生工具（`vps*`）所用的中枢接口与类型：会话总览、Harness 开新会话、接管 / 交还 / 收回、借用许可。
  - `adapter.rs` / `claudeTui.rs` / `codexTui.rs`：`claudeCode` / `codex` / `generic` 适配器，按屏幕特征识别输入框、空闲 / 工作中 / 等待主人、对话框种类与稳定指纹。
  - `agentCtx.rs` / `tracker.rs` / `procTree.rs`：每终端的适配器状态与跟踪任务（画面去抖判定、进程快照识别手动启动的 CLI、定位会话记录）。
  - `transcript.rs`：Claude Code / Codex 会话记录（JSONL）规范化与增量读取，偏移只前进到完整行末尾。
  - `keys.rs` / `sendPipeline.rs`：消息清洗、语义按键表与发送流水线（分段 bracketed paste、回显与会话记录核对、对话框代批防护，每步经控制权凭据写入）。
  - `agentRead.rs`：读屏（含变化行与历史）、零轮询等待、会话记录分页与非交互执行。
  - `syncApi.rs` / `hubBrowse.rs` / `hubSync.rs`（H2a 实施中）：远端文件栏与工作树镜像同步的路由类型与 `RemoteHub` 方法，尚未实现的接口返回 501。

## 后续演进

- 已实现（H1a-1）：`russh` + `ring` 多路复用连接、`PtyHub` 唯一终端应答者与 `vt100` 屏幕、单条多路复用事件流、路由与钥匙串凭据。已实现（H1a-2）：独立 `tmux -L coda-harness -f /dev/null` 确认式持久化与断线接回、单跳 `ProxyJump`、`-L` 转发与端口提示、文件与截图上传及三级自动清理、远端痕迹管理。已实现（H1b）：原生 TUI 适配器操控、发送流水线与人机同控（接管、借用、真人收回），供 `coda-runtime` 的 `harnessRemote` 内置插件 8 个 `vps*` 工具调用。尚未实施：零驱动工作树镜像同步与 SFTP 文件栏（H2a）。完整立项与架构设计详见 [`docs/harnessRemoteDesign.md`](../../docs/harnessRemoteDesign.md)。
- 远程入口目前由前端本机预览开关隐藏，待 macOS arm64 与 Windows x64 实机验收后开放。

## 常用命令

```sh
CARGO_NET_OFFLINE=true cargo check --locked -p coda-harness
CARGO_NET_OFFLINE=true cargo clippy --no-deps --locked -p coda-harness -- -D warnings
```
