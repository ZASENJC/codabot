# Coda 开发者规则与架构白皮书

本文档是 Coda 客户端 **Rust 宿主模块（`apps/desktop/shell` 与 `crates/*`）**、**跨语言契约（C1–C4）** 以及 **内置原生工具与全类型插件扩展体系（内置原生工具、自定义 v2 `tool`、`node`、`ext`、`team`、`skill`）** 的唯一现行技术规范白皮书。原《插件清单与运行规范》与《客户端重构 P0 契约》已合并升级至本文并归档；内置工具全量原生 Rust 化与客户端构建链去 Bun 的分批路线（R1–R5）见 [`docs/nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md)；全仓通用硬性约束以 [`AGENTS.md`](../AGENTS.md) 为最高权威。

---

## 1. 总则与权威层级

1. **规则唯一性**：
   - 全仓硬性红线（命名、模块边界、三租户身份、本地测试与桌面落地、审查轮次）以 [`AGENTS.md`](../AGENTS.md) 为唯一总纲。
   - 客户端 Rust 模块边界、C1–C4 跨语言契约、内置原生工具规范、自定义插件清单与沙箱门禁、宿主登记以**本白皮书**为唯一权威规范。
   - 各主文件夹（`apps/`、`crates/`、`packages/`、`compat/`、`brand/`）及各子包/crate 的 `readme.md` 只说明本目录职责、公开入口与常用命令，并链接至本文，不再重复维护独立规则。
2. **变更闭环铁律**：进行任何功能新增、重构或契约/路由修改前，必须先按 [`docs/docMap.md`](./docMap.md) 阅读本白皮书与目标目录 `readme.md`；修改完成后必须在同一次改动中实时同步对应文档并清理过期描述。
3. **当前多端运行形态**：
   - **Tauri 2 桌面端（Windows / macOS / Linux）**：单 Rust 宿主架构（`apps/desktop/shell` + `crates/*`，安装包不含 Bun），对话内核进程内链接 `codacli`（`crates/codaKernel`），全部业务路由、MCP、回合与 19 个**原生内置插件**（18 个工具组与一个界面插件）（含工作区文件工具 `"files"`、权限连接器 `"permissionConnector"`、Coda for Work 协作空间 35 工具组 `"workspace"`（唯一目录 `crates/codaWork/src/toolCatalog.rs`，另经作用域授权 `coda_wst_` 与 ACP 注入开放，见 [`workWorkspaceToolkitDesign.md`](./workWorkspaceToolkitDesign.md)）、Coda for Work 协作空间可自由开关的纯界面内置插件 `"notionImport"`（0 大模型工具）及仅 `harness` feature 编入的远程 VPS 工具组 `harnessRemote`（24 个 `vps*` 工具），组 ID 以 `packages/bot/src/index.ts` 的 `builtinToolPlugins` 为准）由 `crates/codaRuntime/src/builtinTools/` 原生承载，专属 `.vue` 卡片、浮窗与配置面板在 `apps/desktop/web/src/components/builtinTools/` 按需懒加载（路线见 [`nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md)，**新内置工具严禁再建 TS 子包**）；用户导入或经 `pluginBuilder` 生成的**自定义/第三方 v2 工具插件**（`.tool.js`）运行于 `crates/codaPluginHost` 的 QuickJS 沙箱。**旧版 v1 工具插件、受限模块运行时（`ModuleRuntime`）、DSH 兼容与客户端 Bun 后端已全面退役，不得恢复**。
   - **Android 客户端**：同样采用进程内单 Rust 宿主架构（`apps/desktop/mobile` Kotlin 前台服务 + `apps/desktop/shell/src/mobile.rs` + `crates/codaMobile` + `crates/codaRuntime/src/mobile/`，APK 不含 `libbun.so` 或 `server.js`），卡牌舞台 MVP 未连接电脑时运行本机 `Platform::Phone` 纯聊天回合，凭据经 `AndroidKeyStore` AES-256-GCM 硬件密封；连接电脑时代理至桌面 Rust 宿主。原生 iOS 由 `apps/ios` 直接调用 `MobileHost::startNative`，不启动 WebView 网关。手机本机不加载插件或对外 MCP。
   - **原生 iOS / iPadOS** 使用 [Swift / UIKit](../apps/ios/app/application.swift) 和 [coda-ios 静态库](../apps/ios/Cargo.toml)。本机仅启用 Runtime 的 `bot` 特性。四模块经电脑接力，执行位置由[原生请求入口](../crates/codaRuntime/src/mobile/native.rs)确定。
   - **线上 Web 工作台（`apps/lite/server`）**：多用户 OIDC BFF，仅提供 Coda Cloud 与跨端接力入口，不运行桌面工具或团队插件。

---

## 2. 客户端 Rust 宿主模块开发规范

### 2.1 Cargo Workspace 与命名约定

- **统一锁文件**：所有客户端 Rust 包（当前共 17 个成员：`apps/ios`、`apps/desktop/shell`、`crates/` 下 14 个顶层 crate 与远端助手 `crates/codaHarness/agent`（`coda-harness-agent`，刻意不依赖 `coda-harness`，根 `Cargo.toml` 另有仅供它使用的 `[profile.agent]` 体积优先构建档）；R4 规划的 `codaTask` 尚未创建）必须在根目录 `Cargo.toml` 的 `[workspace]` 显式登记，共用根 `Cargo.lock`；编译与检查统一带 `--locked`。
- **命名规则**：
  - 目录名使用**小驼峰**（如 `crates/codaCore`、`crates/codaPluginHost`）。
  - Cargo 包名使用 Cargo 惯例短横线小写（如 `coda-core`、`coda-plugin-host`）。
  - Rust 源文件名优先用**单个小写单词**（如 `window.rs`、`policy.rs`）；确需多词时使用**小驼峰**（如 `macChrome.rs`、`mcpSource.rs`），禁止蛇形或短横线文件名（`Cargo.toml`、`build.rs` 等工具固定名除外）。
  - 自有函数、局部变量与 JSON 字段优先遵循仓库小驼峰约定；自动生成文件（`crates/codaContracts/src/generated.rs`）严禁手改。

### 2.2 模块划分与单向依赖边界

客户端 Rust 按职责拆分为 13 个顶层业务/基础 crate、1 个编译期辅助 crate（`coda-bundler`）、1 个远端助手（`coda-harness-agent`）与桌面、原生 iOS 两个外壳（共 17 个 workspace 成员；R4 规划的任务编排 crate `coda-task` 尚未创建，见 [`nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md) §4），依赖方向严格单向（下层不得反向依赖上层）：

| Crate（目录） | 依赖下层 | 核心职责与边界 |
| --- | --- | --- |
| [`coda-bundler`](../crates/codaBundler/readme.md)（`crates/codaBundler`） | `oxc`、`serde_json` | 编译期纯 Rust 构建辅助库（仅作 `build-dependencies`）：TS 去类型转译、浏览器预检函数提取与 `@coda/bot` 白名单受限 ESM 打包 |
| [`coda-contracts`](../crates/codaContracts/readme.md)（`crates/codaContracts`） | `serde`、`serde_json` | C1–C4 跨语言线上传输与存档生成类型（`HostCall`、`KernelEvent`、`SessionEntry`、`PluginManifestV2`、`ApiInventory` 等） |
| [`coda-core`](../crates/codaCore/readme.md)（`crates/codaCore`） | `coda-contracts`（可选 `model`） | 基础权威原语：`path`（跨平台规范化与 WSL UNC 回退）、`DataRoots`、`ScopedFiles`、`WriteQueue`、`Leases`、OS 钥匙串 `Vault`、`DesktopAccountAuthority`、`RelayAgent`、`OfflineProviderStore`、`LanTlsManager`、`Gateway`/`GatewayHost`、`processGroup`、Ed25519 更新验签与 `updateLayout` |
| [`coda-docs`](../crates/codaDocs/readme.md)（`crates/codaDocs`） | `coda-core` | 通用原生文档引擎基础能力层（`read` / `ooxml` / `session` / `render` / `pdf` / `word` / `excel` / `desktopWorker` / `full`：24 种文档格式识别与抽取/光栅化子进程 `--coda-doc-extract-worker`、ZIP/CFBF 安全容器与原样拷贝写回、文字整形与 2D 光栅化、原生 PDF 查看、原生 Word DocIR 局部写回与修订批注、原生 Excel 紧凑网格与 100 函数增量公式引擎、常驻会话子进程 `--coda-doc-session-worker`、单会话管理、操作日志、安全写回与原件备份；不依赖任何产品 crate） |
| [`coda-host`](../crates/codaHost/readme.md)（`crates/codaHost`） | `coda-contracts`、`coda-core` | C1 插件宿主能力门禁：`Invocation::new(&declared, &granted)`、`Dispatcher`、`FsMounts`、`kv`、`lease`、`secret`、`ws`、`fetch`、`routes` 及 `BrowserBridge`/`FfmpegBridge`/`AsrBridge`/`ServiceBridge` trait |
| [`coda-kernel`](../crates/codaKernel/readme.md)（`crates/codaKernel`） | `coda-contracts`、`coda-core`、`codacli` | 进程内链接 `codacli` 的 `EmbeddedEngine`，适配 C3 v2 会话树（`SessionFile`、`SessionStore` SHA-256 CAS）、`codaKernel/1.1` 媒体引用块与 `DesktopModelTransport` |
| [`coda-plugin-host`](../crates/codaPluginHost/readme.md)（`crates/codaPluginHost`） | `coda-contracts`、`coda-host` | 基于 `rquickjs` 的自定义 v2 ESM 工具插件沙箱（`PluginHost`、`PluginSession`），以及编译期内嵌执行 `@coda/bot` 纯策略的 `PolicyWorker` |
| [`coda-work`](../crates/codaWork/readme.md)（`crates/codaWork`） | `coda-contracts`、`coda-core`、`coda-docs`（构建期 `coda-bundler`） | Coda for Work 专属后端（`workbench` 模块规格、最近工程列表、离线协作空间 SQLite FTS5、CF 一键部署器、Secret Scanner 与 35 个协作空间工具的唯一目录与执行器，由 `coda-runtime` `work` feature 可选链接） |
| [`coda-harness`](../crates/codaHarness/readme.md)（`crates/codaHarness`） | `coda-core` | Coda Harness 后端，本机 ACP 和 Codex 适配也供 [Bot 单聊](../crates/codaRuntime/src/desktop/execution/localKernel.rs)复用（`harness` 模块规格、编程工作区目录校验与路由判定；`remote/` 远程 VPS 中枢，依赖 `russh`（仅 `ring`，`cargo tree -i aws-lc-sys` 须为空）、`russh-sftp`、`vt100`；同步引擎依赖 `ignore`、`notify`、`rusqlite`（bundled）、`tar`、`flate2`、`zstd`、`filetime`、`unicode-normalization` 与 `similar`（三方合并），跨 App 同步绑定锁在 `coda_core::lease`（`acquireSyncBindingLock` / `probeSyncBindingLock`，锁文件位于用户级共享状态目录的 `coda-shared/syncBindingLocks/`，不在各产品数据目录与项目目录内）；可选远端助手由 `coda-harness-agent` 构建、经 `coda_core::update::verifyHarnessAgent` 验签；`/api/harness/remote/*` 路由在 `coda-runtime` `routes/harnessRemote/`（清单见 [`harnessRemoteDesign.md`](./harnessRemoteDesign.md)）；`acp/` 外部 ACP 内核中枢（`agy` 与 `dsh` 各一个，按工程目录隔离 `ConnPool`），`codex/` 对接本机 Codex app-server，`/api/harness/acp/*` 路由见 [`routes/harnessAcp/`](../crates/codaRuntime/src/routes/harnessAcp/mod.rs)；均仅 `harness` feature 编入并经 `strictLocal` 守卫），由 `coda-runtime` `harness` feature 可选链接 |
| `coda-harness-agent`（`crates/codaHarness/agent`） | — | Harness 可选远端助手：`[profile.agent]` 静态 musl 二进制，经 `packHarnessAgent.ts` 签名发布，只在主人按主机同意后经 SSH `exec` 运行 |
| [`coda-science`](../crates/codaScience/readme.md)（`crates/codaScience`） | `coda-contracts`、`coda-core`、`coda-docs` | Coda for Science 原生科研后端（强制论文独立工作区、BibTeX 同步、`rusqlite` FTS5+向量 RRF 索引、四大公开信源、Zotero 只读桥接、分页多模态 OCR、异构圆桌与绘图留痕） |
| [`coda-news`](../crates/codaNews/readme.md)（`crates/codaNews`） | `coda-core` | Coda News 原生本地资讯与伴读引擎（`<data>/news/news.db` SQLite 离线镜像、RSS/Atom/JSON Feed 与 OPML、`NewsOutbound` SSRF 校验、HTML 转 Clean Markdown 及三口吻/双语缓存，由 `coda-runtime` `news` feature 可选链接） |
| [`coda-mobile`](../crates/codaMobile/readme.md)（`crates/codaMobile`） | — | Android 移动端协议校验与 Kotlin 前台服务桥（`MobileHandle`） |
| [`coda-remote-desktop`](../crates/codaRemoteDesktop/readme.md)（`crates/codaRemoteDesktop`） | — | 宿主机桌面远程控制独立媒体工作进程（Windows、macOS、Linux X11 / Wayland 采集与 H.264 与可选 HEVC / AV1 编码、`str0m` WebRTC 推流及 `control` 数据通道，仅桌面 `product-bot` 档链接，Android/iOS 与独立 App 档零链接） |
| [`coda-device-screen`](../crates/codaDeviceScreen/readme.md)（`crates/codaDeviceScreen`） | — | 设备屏幕工作进程，为 UU 远程的控制设备建虚拟屏、铺满窗口并翻译触摸手势，含 Windows 虚拟显示驱动的安装。仅桌面 `product-bot` 档链接 |
| [`coda-runtime`](../crates/codaRuntime/readme.md)（`crates/codaRuntime`） | `contracts`、`core`、`docs`、`host`、`kernel`、`plugin-host` 及可选产品 crate | 桌面、Android 与 iOS 全部业务实现：对话回合与历史、审查与授权卡、模型上下文投影与 `rusqlite` 记忆库、原生内置工具（`builtinTools`）与 CDP/FFmpeg/ASR 执行器、自定义 v2 插件编译安装（`oxc`）、内外部 MCP、媒体任务引擎及全部原生 HTTP 路由 |
| [`coda-desktop`](../apps/desktop/shell/readme.md)（`apps/desktop/shell`） | 桌面连 `coda-runtime`/`coda-core`/`coda-docs`/`coda-contracts`；Android 另连 `coda-mobile` | Tauri 2 外壳与**桌面组合根**（`src/native.rs`）：装配全部权威实例、注入静态页与原生路由启动回环网关，管理窗口、菜单、剪贴板、更新交接与幂等停机排空 |
| [`coda-ios`](../apps/ios/readme.md)（`apps/ios`） | `coda-runtime` 的 `bot` 组合与 `coda-core` | Swift / UIKit 的本机 Rust 静态库，数据目录、任务和签名接力由 Rust 控制 |

### 2.3 凭据隔离与钥匙串硬错误准则

1. **明文凭据绝不出 Rust**：桌面 SSO 令牌（`DesktopAccountAuthority`）、离线自定义供应商 API Key（`OfflineProviderStore`）、局域网自签 TLS 私钥（`LanTlsManager`）、插件外部账号凭据（`Vault::plugin`）及远端 A2A 凭据统一存入系统钥匙串（macOS Keychain / Windows Credential Manager / Linux Secret Service，支持 4096 B 透明分片）。
2. **磁盘只存非机密元数据**：`data/` 下对应 JSON（如 `vaultState*.json`、`lanTlsVault.json`）仅保存非机密元数据与 43 字符随机 opaque handle。严禁新增任何形式的 `getToken` 接口，严禁将明文密钥传入 WebView、QuickJS、事件流、会话历史或日志。客户端诊断日志（`coda_core::diagnostics`，数据目录 `logs/`）写盘前统一脱敏，且只记状态与错误、不记对话与文件内容，规则见 `docs/diagnosticLogDesign.md` §5。
3. **故障直接报错、禁止降级**：钥匙串不可用、未解锁或权限被拒时，必须直接返回明确错误码（`503`/`401`/`403`/`409`），**严禁静默回退到内存明文或旧版加密文件**。

### 2.4 存储根、工程租约与 `WriteQueue` 锁规范

1. **数据根唯一解析**：必须经 `coda_core::storage::DataRoots::resolve` 解析 `data` 与 `bots` 根目录，严禁依赖 `std::env::current_dir()` 或未校验的页面入参拼接宿主数据路径。
2. **工作区租约唯一权威**：桌面由 `coda_core::lease::Leases` 唯一维护 90 秒工程占用租约——对含常规非软链 `.coda.json` 的工程目录额外经 `.coda/lease.{lock,json}` 系统文件锁与原子状态文件实现同机跨进程／跨独立桌面 App 互斥（含 PID 存活核验与接管撤销记录），普通外部文件夹仅在进程内维护、不创建 `.coda/`。写工作区前须经 `Leases::assertWrite(&workspace, clientId)` 核对；他端持有活跃租约时返回 HTTP `409`（`leaseLost`）；强制接管（`takeOver` / `claimDetailed(true)`）仅限可信宿主在主人明确确认后调用，绝不暴露给插件 C1 接口。
3. **文件写入队列与三态锁（`WriteQueue`）**：桌面所有受管文件操作（`ScopedFiles`、原生业务路由、历史落盘、v2 插件 `fs.*`）共用同一个 `coda_core::storage::WriteQueue`，锁粒度遵循以下并发规则：
   - `LockKind::Read`：共享读锁，排队等待（上限 30s），与 `Read` 及 `Owner` 兼容。
   - `LockKind::Write`：排他写锁，覆盖写、改名、删除、复制必须持锁；业务路由对冲突写立即返回 `409 EBUSY`（或按原语排队），完整快照使用同目录临时文件 + 原子重命名（`WriteMode::Atomic`；大文档写回与原件备份使用 `ScopedFiles::writeStreamingAtomic` 在锁内校验旧哈希、边写边算新 SHA-256、`sync_all` 刷盘并原子替换），只允许新建时使用 `WriteMode::Exclusive`。
   - `LockKind::Owner` 在会话写入期间占有主件及同名 `.pending`、`.resend`，排斥其他作用域在重叠路径及祖先目录上的 `Write` / `Owner`，允许并发 `Read`。同一作用域发布快照时仍须短时获取 `Write`，等待其他作用域的活跃读者退出，跳过被自身 `Owner` 阻塞的排队写者。已有 `Write` 可重入，只有 `Read` 时禁止升级。
   - 历史读取在同一组 `Read` 锁内取得主件和两份日志，释放锁后按主件、pending、resend 顺序投影。增量发布在同一组 `Write` 锁内复核租约、物理主件 SHA-256 和已发布的日志版本。日志首写独占，后续替换按旧日志 SHA-256 做原子 CAS。合并按主件旧摘要做原子 CAS，复核主件和日志后才删除已合并日志。

### 2.5 新增或修改桌面原生路由规范

1. **路由登记**：在 `crates/codaRuntime/src/routes/mod.rs`（`Route::lookup`）或 `dispatch.rs` 登记方法与路径，并在变更对外 HTTP 契约时同步更新 `packages/contracts/frontendApi.json`。
2. **统一守卫**：设备限权、来源校验与工作区解析必须复用 `crates/codaRuntime/src/routes/guard.rs`（`guard::devicePolicy`、`guard::localClient`、`guard::appRequest`）与 `routes/workspace.rs`（`resolveWorkspace`）及配对设备保护 `routes/files/pairedGuard.rs`（保护 `~/.coda` 下 `.agent`、`.coda.json`、`bots.json`、`skill` 与头像目录），严禁在单个路由内手写绕过或放宽守卫。
3. **响应信封与状态码**：保持与 `@coda/server-kit` 一致的 `{ code, data, message }` 信封及状态码语义（401 会话失效、402 积分不足、403 权限不足、404 资源不存在或跨租户隔离、409 状态/版本/租约冲突、429 限流、502 上游响应异常、503 服务不可达；5xx 对外文案统一为「服务暂时不可用，请稍后再试」）。
4. **移动端白名单同步**：若某接口在未连接电脑的 Android 手机本机同样开放，须核对 `crates/codaRuntime/src/mobile/gateway.rs` 的 `mobileLocalApiAllowlist` 与权限边界。
5. **本机模型桥不是 WebView 入口**：`crates/codaRuntime/src/modelBridge/` 在 `127.0.0.1:0` 另起回环 HTTP，只服务 Coda 自己启动的本机内核子进程（首期 DeepSeek Harness `dsh` 的「Coda 模型路由」插件，见 [`harnessDshDesign.md`](./harnessDshDesign.md) §5）。它不挂任何 `/api` 路由、不进 `frontendApi.json`，只认每进程随机签发、随进程吊销的令牌，校验 `Host` 并拒绝带 `Origin` 的请求；上游凭据与模型协议转换留在宿主模型路由（`ModelAuthority` / `DesktopModelTransport`），插件与覆盖层文件里没有任何凭据。将来本机 Claude Code 内核如需模型接入，在同一公共核心上加入口，不另起监听。

### 2.6 构建期跨语言内嵌同步清单（必查项）

> **构建期去 Bun 红线**：客户端 crate 的 `build.rs` 已全面清除 `Command::new("bun")` 与外调 JS 运行时依赖——脚本转译打包统一由纯 Rust [`coda-bundler`](../crates/codaBundler/readme.md)（`oxc` 进程内处理）承担，静态元数据与 Schema 真相源改读静态 `.json`（`canvasOperations.json`、`mediaSchemas.json` 位于 `crates/codaRuntime/data/`），纯 Rust 离线 `cargo check --workspace --locked` 可直接通过。**修改左侧任一源定义时，必须同步对应静态 `.json`（如适用）并重新编译对应 Rust crate 验证双端一致性**：

| 源位置 | Rust 消费位置与构建方式 | 维护约束 |
| --- | --- | --- |
| `packages/bot`（`policyAdapter.js` + 7 个白名单 `src/*.ts`） | `crates/codaPluginHost`（`buildPolicy.rs` → `coda-bundler` 内存打包 `botPolicy.js`） | 纯函数、零外部依赖，QuickJS 内运行 `reviewToolCall`、`linkReview` 等策略 |
| `packages/bot/data/botCards.json`（同步自 `packages/bot/src/index.ts`） | `crates/codaRuntime/build.rs` → `OUT_DIR/botCards.json` | 预设角色卡、开场白与连接器标识 |
| `packages/bot/data/builtinNames.json` | `crates/codaRuntime/build.rs` → `OUT_DIR/builtinNames.json` | 源为 `packages/bot/src/index.ts` 的 `reservedPluginNames`。更新名称后，从根目录显式运行 `node packages/bot/exportBuiltinNames.ts` 并提交结果。包括退役保留名，仅用于保护名称，不能推导执行能力 |
| `crates/codaRuntime/data/canvasOperations.json`（与 `@coda/contracts/canvas` 对齐） | `crates/codaRuntime/build.rs` → `OUT_DIR/canvasOperations.json` | 工作台画布工具 Schema 与操作定义 |
| `crates/codaRuntime/data/mediaSchemas.json`（供原生 `mediaGeneration` 消费） | `crates/codaRuntime/build.rs` → `OUT_DIR/mediaSchemas.json` | 媒体与音乐工具参数 Schema |
| `packages/contracts/data/models.json`（`modelData.ts` 共读）、`packages/bot/data/workPrompt.json`（`workPrompt.ts` 共读） | `crates/codaRuntime/build.rs` → `OUT_DIR/{models,workPrompt}.json` | 内置模型元数据与 Work 系统提示词 |
| `packages/bot/data/appOperations.json`（对应 `packages/bot/src/operationSpecs.ts`） | `crates/codaRuntime/build.rs` → `OUT_DIR/appOperations.json` | `appOperation` 管理动作定义 |
| `apps/desktop/web/src/lib/browserCapabilities.ts` | `crates/codaRuntime/build.rs`（`coda-bundler` 提取 `browserProbe.js`） | 移动端系统 WebView 浏览器能力预检脚本 |
| `packages/contracts/src/{projectManifest,nodeMenu}.ts` | `crates/codaRuntime/build.rs`（`coda-bundler` 转译 `manifest.js`、`nodeMenu.js`） | 工程清单与节点菜单内嵌校验脚本 |
| `packages/contracts`（Zod Schemas） | `exportContracts` + `cargo-typify` → `crates/codaContracts/src/generated.rs` | 改契约必须重跑导出命令并一并提交 TS、JSON Schema 与 Rust |
| `packages/i18n` 语言词条 | `crates/codaRuntime/src/request/locale.rs`（`include_str!`） | 遵循 `AGENTS.md` 多语言规则 |
| `crates/codaRuntime/assets/petSprites.json` | `crates/codaRuntime/src/plugins/services/companion.rs`（`include_str!`） | 巨型单行资源，勿在终端直接整文件输出 |
| `packages/contracts/src/hostApi.ts`、`packages/ffmpeg` 白名单 | `crates/codaHost/src/{service,ffmpeg}.rs`（**手工镜像**） | **改一侧必须手工同步另一侧**，未列名动作一律拒绝 |

---

## 3. 跨语言契约体系（C1–C4）与原生内置工具规范

| 契约 | 当前版本 | TS 权威定义 | Rust 对应模块 | 用途 |
| --- | --- | --- | --- | --- |
| **C1** | `wire: 1` | `@coda/contracts/hostApi`、`@coda/host` | `crates/codaHost` | 自定义/第三方 v2 工具插件访问宿主的唯一受控能力通道（`call` / `events`） |
| **C2** | v2 为 `2/2`；v1 为 `1/1` | `@coda/contracts/pluginManifest` | `crates/codaContracts`、`codaRuntime::plugins` | 自定义 v2 工具插件与 v1 节点/扩展/团队清单校验、能力声明与文件头解析 |
| **C3** | `kernel: 2`、`codaSession: 2`（含 `codaKernel/1.1` 媒体块） | `@coda/contracts/kernelEvent`、`sessionFile`、`@coda/agent-kernel` | `crates/codaKernel` | 对话回合事件流、JSONL 会话树存档与媒体引用块 |
| **C4** | `inventory: 1` | `@coda/contracts/apiInventory`、`frontendApi.json` | `crates/codaRuntime/src/routes` | 客户端 HTTP 路由清单、状态码候选与 SSE/NDJSON 流式帧约定 |

### 3.1 C1 宿主能力门禁铁律（`crates/codaHost`，面向 QuickJS v2 插件）

1. **实时权限取交集**：每次插件调用都由可信宿主按 `清单声明 (declared) ∩ 主人已授权 (granted) ∩ 本次调用上下文 ∩ 设备限制` 计算有效权限（`coda_host::Invocation::new(&declared, &granted)`）。缺字段或 `false` 一律不授权；严禁信任插件自报的身份、工作区路径或字符串句柄。
2. **受限文件（`fs.*`）与租约（`lease.*`）**：路径只能使用具名根（`workspace`、`pluginData` 等）加相对路径，封堵 `..`、反斜线、符号链接、Windows 重解析点与跨根 glob；`read/stat/list/glob` 需 `read` 权限，`write/mkdir` 需 `write` 权限，`remove` 需 `remove` 权限，`move` 源需额外 `remove` 权限。
3. **受限出站网络（`fetch.*` / `socket.*`）**：
   - 仅允许精确列名的规范化公网 `https://` origin（无用户名密码、无通配符、禁止自动跟随重定向）；每次连接核验全部 DNS 解析结果并固定实际远端公网 IP，拒绝回环、私网、链路本地、云元数据及纯 TUN Fake-IP（`198.18.0.0/15`；若同时解析出 Fake-IP 与真实公网 IP，仅连接真实公网 IP，混入其他保留地址则整笔拒绝）。
   - `requestOrigin: true` 仅代表允许向主人弹出单次精确 origin 授权卡（不跨调用、无提问通道即拒绝、不附带任何凭据）；内置工具已全量原生化，自定义 v2 插件严格遵循显式 `origins` 或主人单次授权卡。
   - **凭据注入与 WebSocket 鉴权**：插件自填的 `Authorization`、`Cookie`、`Host` 等敏感头一律丢弃，上游响应中的令牌/Cookie 一律剥离。连接后鉴权统一走 `socket.authenticate`，由 Rust 核对绑定的 `pluginAccount` 与预注册协议策略，严禁把含令牌的帧回传插件或写入日志。
4. **私有存储（`kv.*` / `sqlite.transaction`）与受控桥（`ffmpeg` / `asr` / `browser` / `routes` / `service`）**：SQLite 仅限插件私有库参数化事务，禁止 `ATTACH`、扩展加载与文件/网络函数；`ffmpeg`/`asr`/`browser` 独立授权且不暴露原生 shell 或任意 CDP socket；`routes.*` 仅限插件自有命名空间，不得遮蔽 `/api`、`/v1`、`/oidc`、`/mcp`，不得把配对/接力请求当作 loopback；`service` 仅转发 `codaHost/src/service.rs` 明确登记的动作并再次经过 `toolsForSender()` 与 `reviewToolCall()`。

### 3.2 原生内置工具安全与管理契约对齐铁律（`codaRuntime::builtinTools`）

内置工具在 `crates/codaRuntime` 以原生 Rust 实现，不再经过 QuickJS 跨界序列化，但**必须 100% 遵守与插件一致的安全、权限与管理面契约，严禁因原生化而放宽边界**：

1. **同一审查与单次许可链**：所有内置工具调用必须先通过 `toolsForSender()` 与 `packages/bot` 的 `reviewToolCall()`（`PolicyWorker`）审查并消费一次性 `ApprovedCall`，未经审查不得直接执行。
2. **共享宿主安全原语**：
   - 文件读写必须走 `ScopedFiles`、`Leases` 与 `WriteQueue`，严格遵守工作区边界与受保护路径写守卫（保护 `.agent`、`.coda.json`、`bots.json`、全局 `skill/` 与其他 `cd-<uuid>/`）。
   - 出站网络（如 `webFetch`、`webSearch`、`biliEyes`、`files`（原 `workspace`）图片下载）必须复用宿主禁重定向、DNS 全结果核验与固定公网 IP（阻断私网/回环/链路本地/云元数据 SSRF）的受信客户端。
   - 子进程与浏览器统一复用 `NativeFfmpegBridge`（参数与滤镜白名单）、`NativeAsrBridge` 与 `NativeBrowserBridge`；外部凭据统一密封于系统钥匙串 `Vault`（输出经 `redactSecrets` 脱敏）。
   - 执行器必须响应 `CancellationToken` 取消与具名挂钟超时上限。
3. **管理面与磁盘状态兼容契约**：内置工具在 `/api/tools/{get,save,setEnabled,uninstall,action}` 中与自定义 v2 插件合并呈现，沿用相同的磁盘状态路径——启停标记 `<data>/tools/<id>.disabled`、卸载标记 `<data>/tools/<id>.removed`、非机密配置 `<data>/toolData/<id>/config.json`、私有键值 `<data>/toolData/<id>/kv.json` 及原有钥匙串键名，确保老用户升级零配置丢失；Agent 发起的 `pluginBuilder` 与 `appOperation` 硬性禁止修改、覆盖或卸载任何内置工具。
4. **共享画布契约**：前端工作台（`packages/workbench`）与宿主共用的画布上下文类型及操作 Schema（`CanvasContext`、`CanvasToolCall`、`canvasOperations`、`canvasSchemas`）统一收口至 `@coda/contracts/canvas`，不再从工具子包跨导。

### 3.3 C3 会话存档与媒体引用块规范

- 所有字符串与自由 JSON 键必须为合法 Unicode 纯量；线路、存档与旧会话迁移严格拒绝孤立代理码（仅可信生产端在构造新正文前可用 `prepareKernelWriteText` / `prepareKernelToolResult` 替换为 `U+FFFD`，结构 ID/leaf 字段禁止替换）。
- `codaKernel/1.1` 的 `audio`、`video`、`resource` 块仅保存工作区内相对路径与元数据，宿主必须在用户输入、插话追加、工具结果、助手回复、历史加载及单次请求投影覆盖全部入口校验路径边界与符号链接，越界一律报 `INVALID_MEDIA_PATH`。

### 3.4 重新生成跨端契约类型与校验要求

共享接口一次登记。C4 清单 `frontendApi.json` 用 `client.id` 给跨端入口命名，用 `client.channel` 约束调用去向。`local` 只在手机本机，`bot` 在手机或所选电脑执行，`relay` 要求同账号接力，`trusted` 还需设备签名，`desktop` 只供电脑本机。未登记项不进入 UIKit 业务通道。具体业务仍经权威路由的权限、租约、目录和模型检查。

跨端数据结构及 Harness 操作分级在 `packages/contracts/src/clientPolicy.ts` 定义，产品顺序沿用 `productModules.ts`。导出时同步生成 `clientSchema.json`、Rust 的 `generated.rs` 与 `clientRoutes.rs`、Vue 端 `clientApi.ts` 与 UIKit 端 `clientApi.swift`。变更时须更新所有适用端消费点。已有的 `validate:inventory` 从同一份输入核对三端调用入口、操作权限和原生像素帧，不写回文件。原生 UI 只保存界面状态，模块安装、启停和当前控制权以执行宿主为准。新增设备不能传入自己的权限判定或绕开设备证明。

修改 `packages/contracts/src/` 下的契约 Schema 或桌面路由后，在仓库根目录显式执行（不隐式绑入日常 `build` 或 CI；R4 合入后校验统一收归 `cargo xtask contracts`）：

```sh
cargo install cargo-typify --version 0.10.1 --locked
bun packages/contracts/scripts/exportContracts.ts
bun run --cwd packages/contracts validate:inventory
cargo build --locked -p coda-contracts
bun run typecheck
```

> **安全铁律**：Rust `serde` 反序列化成功不保证覆盖全部 JSON Schema 关键字（如 `const`、细粒度数值范围、Zod `refine`）。宿主在接收端必须显式校验协议版本、枚举范围、规范化 URL、严格 SemVer、相对路径与上下文归属，**严禁仅凭反序列化通过就放行**。

---

## 4. 内置工具与插件扩展清单及运行规范

### 4.1 能力与扩展类型全景

| 类型 | 源码 / 脚手架目录 | 清单版本 | 标识规则 | 构建产物路径 | 运行时目录 | 运行位置 |
| --- | --- | --- | --- | --- | --- | --- |
| **内置工具**（原生） | `crates/codaRuntime/src/builtinTools/*` + `apps/desktop/web/src/components/builtinTools/*` | 宿主原生 `BuiltinToolPlugin` | `id`: `/^[a-z][a-zA-Z0-9]*$/` | 后端随 Rust 宿主编译；`.vue` 卡片/面板随 Vite 异步分块 | 配置与启停：`data/toolData/<id>/`、`data/tools/<id>.*` | 桌面 `codaRuntime` 原生执行；前端按需懒加载 |
| `tool`（自定义 v2 插件） | `pluginBuilder` / `@coda/tools-scaffold` | `schemaVersion: 2`<br>`apiVersion: 2` | `name`: `/^[a-z][a-zA-Z0-9]*$/`（禁遮蔽内置名） | 单文件 `.tool.js` | `data/toolsV2/<name>.tool.js` | 桌面 `codaPluginHost` QuickJS（经 C1 门禁） |
| `module`（v2，已停用） | 受限模块历史格式（M2 已随 `/api/modules/*` 与 `ModuleRuntime` 移除） | `schemaVersion: 2`<br>`apiVersion: 2` | `name`: `/^[a-z][a-zA-Z0-9]*$/` | 首行 `/*! codaModule:<JSON> */` ESM | — | 仅保留清单 schema，桌面端不再加载 |
| `node` | `@coda/nodes-scaffold` · `packages/nodes/*` | `schemaVersion: 1`<br>`apiVersion: 1` | `name`: `/^[a-z][a-zA-Z0-9]*$/` | `build/nodes/<name>.umd.js` | `data/nodes/<name>.umd.js` | Work 画布页面（WebView / 浏览器） |
| `ext` | `@coda/ext-scaffold` · `packages/ext/*` | `schemaVersion: 1`<br>`apiVersion: 1` | `id`: `/^ext-[a-z][a-zA-Z0-9]*$/` | `build/ext/<id>.umd.js` | `data/ext/<id>.umd.js` | Work 文档页（Dockview） |
| `team` | `@coda/teams-scaffold` · `packages/teams/*` | `schemaVersion: 1`<br>`apiVersion: 1` | `name`: `/^[a-z][a-zA-Z0-9]*$/`（禁保留字） | `build/agents/<name>/` 与 `.agent.zip` | `data/agents/<name>/` | 桌面 `codaRuntime::delegation` |
| `skill` | `packages/skills/*` | `SKILL.md` frontmatter | 小驼峰目录与 `name` | 安装包资源 `app/skills/<name>/`（由 `stage.ts` 复制，开发态直读源码） | `data/skills/<name>/` 或工作区 `skill/` | 流程说明注入，不承载工具代码 |

- 文件名或目录名必须与清单中的 `name`（扩展为 `id`）逐字一致，不一致时拒绝构建或返回 HTTP `400`；自定义 v2 工具插件不得使用与任何内置原生工具相同的 `name` 或导出的工具名。
- 单文件插件（`.tool.js`、`.umd.js`）最大 `20 MiB`；团队包（`.agent.zip`）与技能包单文件、压缩包及解压总大小均不超过 `20 MiB`，条目数不超过 `2000`。

### 4.2 公共清单字段与专属字段规则

所有插件清单均无旧格式兼容层，旧 `github` 字段（含技能 `metadata.github`）已彻底移除、出现即判校验失败。

#### 公共字段（`pluginCommonKeys`）

| 字段 | 类型 | 必填 | 上限 | 校验规则 |
| --- | --- | --- | --- | --- |
| `schemaVersion` / `apiVersion` | `number` | 是 | 正整数 | v1 插件固定 `1 / 1`；桌面 v2 工具与受限模块固定 `2 / 2`；高于宿主上限抛 `unsupported` |
| `type` | `"tool" \| "module" \| "node" \| "ext" \| "team"` | 是 | 枚举 | 必须与解析器目标类型严格一致 |
| `name` / `id` | `string` | 是 | `96` 字符 | `ext` 用 `id`（`ext-<小驼峰>`），其余用 `name`（小驼峰） |
| `displayName` | `string` | 是 | `100` 字符 | 去首尾空白后非空 |
| `description` | `string` | `tool`/`team` 必填，`node`/`ext` 可选 | `4000` 字符 | 简短职责说明，缺省 `""` |
| `version` | `string` | 是 | `100` 字符 | 严格 SemVer 2.0.0（构建时取自子包 `package.json.version`） |
| `author` | `string` | 可选 | `100` 字符 | 缺省 `""` |
| `repository` | `string` | 可选 | `2048` 字符 | 不含用户名与密码的 `https://` URL（解析后归一化为 `URL.href`） |
| `license` | `string` | 可选 | `64` 字符 | 取自子包 `package.json.license`（`ext` 可在 `metadata.ts` 覆盖） |
| `readme` | `string` | 可选 | `200000` 字符 | 构建时自动内联子包 `readme.md` |
| `environments` | `("desktop" \| "web")[]` | 可选 | 枚举去重数组 | **仅 `node` 与 `ext` 可声明**（缺省 `["desktop"]`）；**`tool`、`module`、`team` 严禁声明 `environments`**（传入即抛 `corrupt`，解析结果固定为 `["desktop"]`） |

#### 类型专属字段

- **自定义 v2 工具插件附加字段（`pluginManifestV2Schema`）**：
  - `backend`：固定 `"esm"`；打包产物为单一内联 ESM，**唯一允许保留的外部导入为 `@coda/host`**，严禁包含 Node/Bun 内置模块、原生模块、动态任意 `import()` 或 `eval`。
  - `capabilities`：必填权限声明对象（申请所需的 `fs`、`network`、`kv`、`sqlite`、`secretStore`、`ffmpeg`、`asr`、`browser`、`routes`、`service`、`companionWindow` 等最小集合；清单只是申请，实际运行仍受宿主授权记录 `grants.json` 与当次上下文交集约束）。
- **工具专属字段（`toolSpecificSchema`）**：`prompt`（可选静态提示词，上限 `20000` 字符）、`components`（聊天卡片组件名数组，最多 `100` 项，禁保留名 `config`）、`configComponent`（布尔值，是否含自定义配置面板）、`configRules`（`@form-create/element-ui` 纯 JSON 规则数组，最多 `100` 项）。
- **节点专属字段（`nodeSpecificSchema`）**：`configRules`（最多 `100` 项纯 JSON 对象）。
- **文件扩展专属字段（`extSpecificSchema`）**：`id`、`extensions`（不带点的小写字母数字后缀，最多 `64` 项；`resourceKind === "file"` 时至少 1 项）、`resourceKind`（`"file" | "canvasNode"`）、可选 `text`、可选 `icon`（上限 `64 KiB`，仅限 `http:`/`https:` 或安全 `data:image/*`）、`configRules`。
- **团队专属字段（`teamSpecificSchema`）**：`name`（禁 Windows 设备保留名及原型污染键）、`entry`（必须在 `members` 中）、`members`（`1`–`64` 位成员，成员名不可仅大小写不同，委派图 `delegates` 禁止成环）、可选私有 `tools`。

### 4.3 单行文件头与前端视图加载规范

- **内置工具前端视图（按需懒加载）**：内置工具专属的对话消息卡片与设置配置面板统一置于 `apps/desktop/web/src/components/builtinTools/`，经 `builtinTools/registry.ts` 使用动态 `import()` 按需拆包懒加载（首屏零额外体积，无需 UMD 注释头或 `/api/tools/client` 请求）。
- **单文件插件头与自定义插件客户端包**：构建器在单文件插件（自定义 `.tool.js`、`.umd.js`）第 1 行写入 `/*! codaTool:<JSON> */`（或 `codaNode`、`codaExt`），JSON 字符串中的 `/` 统一转义为 `\u002f` 防止提前闭合注释；宿主静态列表扫描只读取首行，不执行插件代码。声明了 `components` 或 `configComponent` 的自定义第三方 v2 工具插件，第 2 行紧跟 `/*! codaToolClient:{"code":"...","css":"..."} */`（前端未命中内置懒加载表时，经 `/api/tools/renderers` 与 `/api/tools/client` 通过 `<script>` 直接注入宿主页面 DOM 并以宿主同源页面权限执行，不经过 QuickJS 沙箱；接口绝不暴露后端代码、配置或凭据）。
- **注意**：`.tool.js`、`build/{nodes,ext}/*.umd.js` 首行与次行内联了完整 `readme.md`、组件与样式，单行可达数十万字符；排查时严禁直接 `cat` 整文件，应只截取首行或解析指定字段。

### 4.4 错误码、版本保护、内置管理与脱敏规则

1. **HTTP `400` vs `409`**：
   - `400`（`PluginManifestError`）：`kind: "corrupt"`（缺文件头、JSON 非法、非严格 SemVer、含废弃字段、`tool`/`team` 误写 `environments`、文件名与标识不符）或 `kind: "unsupported"`（`schemaVersion` / `apiVersion` 高于当前宿主上限，提示更新应用）；已安装列表捕获后写入 `loadError`。
   - `409`（覆盖与冲突保护）：非强制安装（`force !== true`）时，若同名已安装插件版本损坏、待安装版本不高于现有版本（`compareSemver(next, installed) <= 0`），或团队目录存在本地修改 / 缺失 `.codaInstall.json` SHA-256 指纹，一律拒绝并返回 `409`；开发者选项开启 `force: true` 时跳过版本顺序与指纹比较并清除 `.removed` 标记。
   - **桌面能力授权门槛**：通过 HTTP 直接安装声明了非空宿主 `capabilities` 的第三方 v2 插件会返回 `403`，引导经 `pluginBuilder` 弹出主人能力授权卡确认后写入 `<data>/toolsV2/grants.json`。
2. **内置管理、卸载保留与随包同步（`.disabled`、`.removed`、`.invalid`）**：
   - 内置原生工具常驻 `codaRuntime` 编译产物（不随包同步任何内置 `.tool.js`，启动时由 `reconcileStartup` 自动清理 `<data>/toolsV2/` 中未改动的历史内置同名文件），`<data>/toolsV2/` 专供用户安装的自定义第三方 v2 工具插件；节点与扩展同步至 `<data>/{nodes,ext}/`；技能与团队在首次启动未见 `initialized` 标记时初始化，后续保留用户增删改。
   - 首次安装默认禁用策略（如 `fishPet.disabled` `disabledOnFirstInstall`）与用户主动卸载标记（`<data>/tools/<name>.removed`）对内置原生工具同样生效，重启与升级均不自动恢复已卸载项；用户在设置页点击恢复/重装内置工具时删除 `.removed`。
   - 列表接口的 `builtin` 字段只按宿主编译内置工具表（及内置节点/扩展发行集合）判定，严禁按 `author === "Coda Bot"` 判定。
3. **非主人限权与敏感字段脱敏（`redactSecrets`）**：
   - 工具与插件的安装、启停、卸载与配置保存仅接受满足 `caller.localOwner` 的主人工作区请求（即本机桌面工作区页面与已认证的同账号跨端接力工作区页面；其中邮箱管理动作额外限定仅本机桌面端可调用）；本地扫码/配对直连的受限设备等非主人调用方写操作返回 `403`，读取列表时 `canManage`/`canConfigure` 为 `false` 且 `config` 固定返回 `{}`。
   - 外部真实凭据须经 C1 `secretStore.bind` 存入系统钥匙串并仅持有不透明 `handle`；若配置表单仍有涉及密钥、Token、Cookie、密码的字段，必须在 `configRules` 中标记 `sensitive: true` 或 `props: { type: "password", showPassword: true }`。宿主在管理操作输出、对外 MCP 返回、审批预览及受限只读视图中对敏感字段及键名匹配 `/(?:api.?key|access.?token|refresh.?token|password|secret|authorization|cookie)$|^token$/i` 的非空值统一替换为 `"[REDACTED]"`（本机桌面工作区页与已认证的同账号跨端接力工作区页调用 `GET /api/tools/get` 回填设置表单时会返回合并配置，仅本地配对受限设备等非主人调用方 `config` 固定返回 `{}`）；保存接口收到 `"[REDACTED]"` 时直接报错拒绝，防止覆盖真实密钥。

---

## 5. 内置原生工具与插件开发规范

### 5.1 工具开发双轨分工（原生内置工具 vs 自定义 v2 插件）

1. **新增或修改客户端内置工具（强制原生 Rust + 前端按需懒加载）**：
   - **严禁在 `packages/tools/*` 新建任何 TS 工具子包**（路线见 [`nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md)）。
   - **注册与状态**　[插件宿主](../crates/codaRuntime/src/plugins/builtin.rs) 定义调用契约，产品在 [builtinTools/mod.rs](../crates/codaRuntime/src/builtinTools/mod.rs) 注册并按 feature 裁剪。装配时显式传入 `PluginRuntimeConfig.builtins`。安装、管理、后台和回合执行共用这一份目录。发行名、保留名与用户启停标记各有用途，保留名不能作为已安装或已授权的证明。
   - **后端实现**：在 `crates/codaRuntime/src/builtinTools/<name>.rs`（单文件用小写单词、多词用小驼峰）实现 `BuiltinToolPlugin`（元数据 `id`/`displayName`/`description`/`version`、`prompt`、`configRules`、`validateConfig`、工具描述符与 `ApprovedExecutor` 执行器、可选设置面板 `handleAction`），遵守第 3.2 节全部安全与锁原语约束。
   - **前端组件（可选）**：若工具带专属对话卡片或设置配置面板，在 `apps/desktop/web/src/components/builtinTools/<name>/` 下创建小驼峰 `.vue` 组件（区块顺序 `<template>` → `<script>` → `<style>`），并在 `builtinTools/registry.ts` 以动态 `import()` 注册按需懒加载。对话组件接收 `{ tool: ToolCall, directory?: string }`（须兼容仅有 `args/result` 的历史回放消息）；配置组件接收 `modelValue`、`disabled`、`callAction(action, input?)`（调用 `/api/tools/action` 按工具名互斥串行执行）。
2. **自定义 / 第三方 v2 工具插件（`pluginBuilder` 生成或外部安装）**：
   - 源码入口默认导出 `ToolPluginV2`（`{ validateConfig(config), createTools({ config }) }`），不依赖 `zod`/`node:*`/`bun:*`，所有宿主 I/O 仅经 `import { call, events } from "@coda/host"` 调用，由宿主内置 `codaRuntime::plugins::compiler`（`oxc` 隔离子进程）编译校验并产出带 `schemaVersion: 2, apiVersion: 2, backend: "esm"` 首行头的单文件 `.tool.js` 安装至 `<data>/toolsV2/`。
   - **QuickJS 运行配额**：最多 64 个实例、8 并发，单运行时堆上限 `32 MiB`、栈 `512 KiB`、单次 JS CPU 求值预算 `1.5s`；外层挂钟超时默认 `120s`（`ffmpeg`/`asr`/`media` 服务调用放宽至 `660s`，`question` 等待主人回答放宽至 `1800s`，超时或取消自动触发子 `CancellationToken`）。

### 5.2 节点、文件扩展、团队与技能规范

- **工作台节点（`packages/nodes/<name>`）**：基于 `@coda/nodes-scaffold`（`createNodeConfig`）与跨节点共享包 `@coda/node-shared` 构建；文本生成统一经宿主接口 v4 `useNode().ai.generate()` 调用，FFmpeg 经 `await useNode().ffmpeg(signal?)` 流式调用。节点对外能力一律声明为**节点函数**，由 Agent 经原生 `canvas` 工具的 `nodeTools` / `workbench` 调用，**禁止为单个节点另建工具**。
- **文件扩展（`packages/ext/<name>`）**：在 `src/metadata.ts` 声明 `ExtMetadata`，经 `@coda/ext-scaffold` 构建为 `ext-<小驼峰>.umd.js`，只接收宿主注入的 `context`，不导入 `apps/desktop/web` 源码。
- **团队（`packages/teams/<name>`）**：维护 `team.json`、`members/*.md`、可选 `skills/` 与 `knowledge/`，校验打包为 `.agent.zip`（R4 起由 `cargo xtask build-assets` 原生打包），统一经宿主 `runTeam`（及 Work `subAgent` / `/a2a/:name`）调用。
- **技能（`packages/skills/<name>`）**：仅在 `SKILL.md`（frontmatter 含 `name`、`description` 与 `metadata.{version,displayName,author,repository,license}`）与 `references/` 中编写多步流程与领域规范，**不承载工具执行逻辑**。

### 5.3 独立插件子包 7 章节 `readme.md` 硬性模板

所有独立插件子包（`packages/nodes/*`、`packages/ext/*`、`packages/teams/*`），其 `readme.md` 必须完整包含以下 7 个一级或二级标准章节：
1. `清单与标识`
2. `功能职责`
3. `接口与能力`
4. `配置规则`
5. `运行环境与边界`
6. `构建与开发`
7. `仓库与许可`

---

## 6. 宿主登记清单与交付验证流程

### 6.1 新增或修改客户端内置工具宿主登记表

| 登记位置 | 要求 | 作用与遗漏后果 |
| --- | --- | --- |
| `crates/codaRuntime/src/builtinTools/` 与 `crates/codaRuntime/src/registry/tools.rs` | **必须** | 注册原生内置工具规格、配置校验与执行器，确保同时向 Coda、Work/Harness/Science 与对外 `/mcp` 暴露 |
| `packages/bot/src/index.ts` 的 `reviewToolCall()`（`autoTools`、`autoModeTools`、`costTools` 及 `reviewStrict`/`reviewAuto` 分支） | **必须** | 按风险类别（只读、改工作区、改全局、消耗算力、对外发送/上传、删除覆盖）登记每个工具名；漏登会被判为“未登记工具”触发拦截或弹卡，且同步内嵌进桌面 Rust `PolicyWorker` |
| `packages/bot/src/index.ts` 的 `builtinToolPlugins` | **必须** | 内置工具组 ID → 导出的全部工具 `name` 权威表；漏登会导致按工具绑定展开与目录装配缺失 |
| `apps/desktop/web/src/components/bot/botToolLabels.ts` 的 `toolActions` | **必须** | 工具名 → `[动词, 宾语]`，用于对话进度行展示（含宿主工具与子动作标签） |
| `apps/desktop/web/src/components/builtinTools/registry.ts` | 按需（带对话卡片或设置配置面板时） | 以动态 `import()` 登记 `.vue` 组件按需懒加载映射 |
| `crates/codaHost/src/service.rs`、`packages/contracts/src/hostApi.ts` 与 `crates/codaRuntime/src/plugins/services/` | 按需（仅当需向自定义第三方 v2 插件开放新 C1 `service` 能力时） | 双边镜像登记服务动作 Schema 并实现受信处理器，未登记动作一律拒绝 |
| `packages/bot/src/index.ts` 的 `botToolGroups` / `modelChoiceTools` / `coreBotToolPlugins` / `botPresets` / `connectorBotToolPlugins` | 按需 | 低频工具折叠组（如 `"science"`）、媒体模型选择卡、常驻基础工具、预设推荐（可声明 `requiresModule`）、对所有 Coda 开放且不进插件绑定的连接器插件（后台连接器另接 `codaRuntime/src/plugins/background/`，收到的消息交给插件设置里的接收 Coda） |
| `crates/codaRuntime/src/plugins/builtinState.rs` 和各工具的 `disabledOnFirstInstall` | 按需 | 启动对账只在首次安装时写入默认禁用状态，保留已有用户选择 |
| `crates/codaRuntime/readme.md` | **必须** | 同步更新原生内置工具目录与边界说明 |

### 6.2 新增内置节点、扩展、团队与技能登记表

| 登记位置 | 要求 | 说明 |
| --- | --- | --- |
| `packages/contracts/src/nodeMenu.ts` | 按需 | 节点在画布添加菜单中的默认排序 |
| `apps/desktop/web/src/components/settings/panels/general/nodeMenuSettings.vue` | 按需 | 设置页节点图标映射 |
| `apps/desktop/web/src/lib/anonymousData.ts` 与 `apps/telemetry/src/worker.ts`（`nodeTypes`） | 按需 | 匿名统计识别的节点类型（两端同时登记） |
| `packages/{nodes,ext,teams,skills}/readme.md` | **必须** | 更新对应集合目录索引 |

### 6.3 交付验证清单

根据本次修改涉及的范围，按顺序显式执行对应检查（不新增测试模块或自检脚本，未执行的步骤在说明中如实列出；R4–R5 合入后客户端构建与校验命令统一收归 `cargo xtask`）：

1. **契约与路由同步**：改了 `packages/contracts` 则执行 3.4 节重生成 `coda-contracts` 并校验 `frontendApi.json`（`bun run --cwd packages/contracts validate:inventory`，R4 后改为 `cargo xtask contracts`）；改了 `apps/lite/server/src/routes` 则执行 `bun run --cwd apps/lite/server routes`。
2. **类型与静态检查**：
   - Rust 宿主与模块：`cargo check --workspace --locked`（及受影响 crate 的 `cargo clippy --locked`；须在无 `bun` 环境下可独立通过）
   - TS 前端与共享包：执行前端与受影响包 `typecheck`
3. **前端与扩展资源构建验证**：
   - 构建受影响的前端包、画布节点、文档扩展与团队包
4. **运行与桌面落地验证**：按 [`AGENTS.md`「本地测试与桌面落地」](../AGENTS.md#本地测试与桌面落地) 在仓库外本地副本中另起开发进程（数据默认隔离在副本的 `.tauriDev/`），验证启动、接口状态码（`400`/`403`/`409`）、权限审查与 `redactSecrets` 脱敏，结束后清理进程与残留文件；桌面构建安装仅在用户明确要求时执行。
5. **文档实时收口**：核对受影响的主文件夹 `readme.md`、模块 `readme.md`、本白皮书与文档索引已同步更新，且无残留死链或重复规则文档。
