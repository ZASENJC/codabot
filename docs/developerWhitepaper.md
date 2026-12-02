# Coda 开发者规则与架构白皮书

本文档是 Coda 客户端 **Rust 宿主模块（`apps/desktop/shell` 与 `crates/*`）**、**跨语言契约（C1–C4）** 以及 **全类型插件与扩展体系（`tool`、`module`、`node`、`ext`、`team`、`skill`）** 的唯一现行技术规范白皮书。原《插件清单与运行规范》与《客户端重构 P0 契约》已合并升级至本文并归档；全仓通用硬性约束以 [`AGENTS.md`](../AGENTS.md) 为最高权威。

---

## 1. 总则与权威层级

1. **规则唯一性**：
   - 全仓硬性红线（命名、模块边界、三租户身份、本地测试与桌面落地、审查轮次）以 [`AGENTS.md`](../AGENTS.md) 为唯一总纲。
   - 客户端 Rust 模块边界、C1–C4 跨语言契约、插件清单格式、沙箱能力门禁、双轨构建与宿主登记以**本白皮书**为唯一权威规范。
   - 各主文件夹（`apps/`、`crates/`、`packages/`、`compat/`、`brand/`）及各子包/crate 的 `readme.md` 只说明本目录职责、公开入口与常用命令，并链接至本文，不再重复维护独立规则。
2. **变更闭环铁律**：进行任何功能新增、重构或契约/路由修改前，必须先按 [`docs/docMap.md`](./docMap.md) 阅读本白皮书与目标目录 `readme.md`；修改完成后必须在同一次改动中实时同步对应文档并清理过期描述。
3. **当前多端运行形态**：
   - **Tauri 2 桌面端（Windows / macOS / Linux）**：单 Rust 宿主架构（`apps/desktop/shell` + `crates/*`，安装包不含 Bun），对话内核进程内链接 `codacli`（`crates/codaKernel`），全部业务路由、MCP 与回合由 `crates/codaRuntime` 原生承载；v2 工具插件统一运行于 `crates/codaPluginHost` 的 QuickJS 沙箱，**旧版 v1 工具插件、受限模块运行时（`ModuleRuntime`）、DSH 兼容与客户端 Bun 后端已全面退役移除**。
   - **Android 客户端**：同样采用进程内单 Rust 宿主架构（`apps/desktop/mobile` Kotlin 前台服务 + `apps/desktop/shell/src/mobile.rs` + `crates/codaMobile` + `crates/codaRuntime/src/mobile/`，APK 不含 `libbun.so` 或 `server.js`），未连接电脑时运行本机 `Platform::Phone` 纯聊天回合与媒体创作，凭据经 `AndroidKeyStore` AES-256-GCM 硬件密封；连接电脑时代理至桌面 Rust 宿主。手机本机不加载插件或对外 MCP。
   - **线上 Web 工作台（`apps/lite/server`）**：多用户 OIDC BFF，仅加载声明 `environments` 含 `"web"` 的随包内置节点（`node`）与文件扩展（`ext`），不运行工具或团队插件。

---

## 2. 客户端 Rust 宿主模块开发规范

### 2.1 Cargo Workspace 与命名约定

- **统一锁文件**：所有客户端 Rust 包（`apps/desktop/shell` 与 `crates/*` 共 8 个成员）必须在根目录 `Cargo.toml` 的 `[workspace]` 显式登记，共用根 `Cargo.lock`；编译与检查统一带 `--locked`。唯一例外是 `packages/musicAudio`（独立构建的 `wasm32-unknown-unknown` 音频核心，保留自有锁文件）。
- **命名规则**：
  - 目录名使用**小驼峰**（如 `crates/codaCore`、`crates/codaPluginHost`）。
  - Cargo 包名使用 Cargo 惯例短横线小写（如 `coda-core`、`coda-plugin-host`）。
  - Rust 源文件名优先用**单个小写单词**（如 `window.rs`、`policy.rs`）；确需多词时使用**小驼峰**（如 `macChrome.rs`、`mcpSource.rs`），禁止蛇形或短横线文件名（`Cargo.toml`、`build.rs` 等工具固定名除外）。
  - 自有函数、局部变量与 JSON 字段优先遵循仓库小驼峰约定；自动生成文件（`crates/codaContracts/src/generated.rs`）严禁手改。

### 2.2 模块划分与单向依赖边界

客户端 Rust 按职责拆分为 7 个核心 crate 与 1 个桌面外壳，依赖方向严格单向（下层不得反向依赖上层）：

| Crate（目录） | 依赖下层 | 核心职责与边界 |
| --- | --- | --- |
| [`coda-contracts`](../crates/codaContracts/readme.md)（`crates/codaContracts`） | `serde`、`serde_json` | C1–C4 跨语言线上传输与存档生成类型（`HostCall`、`KernelEvent`、`SessionEntry`、`PluginManifestV2`、`ApiInventory` 等） |
| [`coda-core`](../crates/codaCore/readme.md)（`crates/codaCore`） | `coda-contracts`（可选 `model`） | 基础权威原语：`DataRoots`、`ScopedFiles`、`WriteQueue`、`Leases`、OS 钥匙串 `Vault`、`DesktopAccountAuthority`、`RelayAgent`、`OfflineProviderStore`、`LanTlsManager`、`Gateway`/`GatewayHost`、`processGroup`、Ed25519 更新验签与 `updateLayout` |
| [`coda-host`](../crates/codaHost/readme.md)（`crates/codaHost`） | `coda-contracts`、`coda-core` | C1 插件宿主能力门禁：`Invocation::new(&declared, &granted)`、`Dispatcher`、`FsMounts`、`kv`、`lease`、`secret`、`ws`、`fetch`、`routes` 及 `BrowserBridge`/`FfmpegBridge`/`AsrBridge`/`ServiceBridge` trait |
| [`coda-kernel`](../crates/codaKernel/readme.md)（`crates/codaKernel`） | `coda-contracts`、`coda-core`、`NoHumanCode` | 进程内链接 `codacli` 的 `EmbeddedEngine`，适配 C3 v2 会话树（`SessionFile`、`SessionStore` SHA-256 CAS）、`codaKernel/1.1` 媒体引用块与 `DesktopModelTransport` |
| [`coda-plugin-host`](../crates/codaPluginHost/readme.md)（`crates/codaPluginHost`） | `coda-contracts`、`coda-host` | 基于 `rquickjs` 的 v2 ESM 插件与模块沙箱（`PluginHost`、`PluginSession`），以及编译期内嵌执行 `@coda/bot` 纯策略的 `PolicyWorker` |
| [`coda-mobile`](../crates/codaMobile/readme.md)（`crates/codaMobile`） | `coda-core`（可选 `relay`） | 移动端协议校验、Android Kotlin 前台服务桥（`MobileHandle`）、iOS 登录与回环接力适配 |
| [`coda-runtime`](../crates/codaRuntime/readme.md)（`crates/codaRuntime`） | `coda-contracts`、`coda-core`、`coda-host`、`coda-kernel`、`coda-plugin-host` | 桌面全部业务实现：对话回合与历史、审查与授权卡、模型上下文投影与 `rusqlite` 记忆库、原生工具与 CDP/FFmpeg/ASR 执行器、v2 插件管理与编译、内外部 MCP、媒体任务引擎及约 205 条原生 HTTP 路由 |
| [`coda-desktop`](../apps/desktop/shell/readme.md)（`apps/desktop/shell`） | 桌面连 `coda-runtime`/`coda-core`/`coda-contracts`；移动连 `coda-mobile` | Tauri 2 外壳与**唯一组合根**（`src/native.rs`）：装配全部权威实例、注入静态页与原生路由启动回环网关，管理窗口、菜单、剪贴板、更新交接与幂等停机排空 |

### 2.3 凭据隔离与钥匙串硬错误准则

1. **明文凭据绝不出 Rust**：桌面 SSO 令牌（`DesktopAccountAuthority`）、离线自定义供应商 API Key（`OfflineProviderStore`）、局域网自签 TLS 私钥（`LanTlsManager`）、插件外部账号凭据（`Vault::plugin`）及远端 A2A 凭据统一存入系统钥匙串（macOS Keychain / Windows Credential Manager / Linux Secret Service，支持 4096 B 透明分片）。
2. **磁盘只存非机密元数据**：`data/` 下对应 JSON（如 `vaultState*.json`、`lanTlsVault.json`）仅保存非机密元数据与 43 字符随机 opaque handle。严禁新增任何形式的 `getToken` 接口，严禁将明文密钥传入 WebView、QuickJS、事件流、会话历史或日志。
3. **故障直接报错、禁止降级**：钥匙串不可用、未解锁或权限被拒时，必须直接返回明确错误码（`503`/`401`/`403`/`409`），**严禁静默回退到内存明文或旧版加密文件**。

### 2.4 存储根、工程租约与 `WriteQueue` 锁规范

1. **数据根唯一解析**：必须经 `coda_core::storage::DataRoots::resolve` 解析 `data` 与 `bots` 根目录，严禁依赖 `std::env::current_dir()` 或未校验的页面入参拼接宿主数据路径。
2. **工作区租约唯一权威**：桌面由 `coda_core::lease::Leases` 唯一维护 90 秒工程占用租约——对含常规非软链 `.coda.json` 的工程目录额外经 `.coda/lease.{lock,json}` 系统文件锁与原子状态文件实现同机跨进程／跨独立桌面 App 互斥（含 PID 存活核验与接管撤销记录），普通外部文件夹仅在进程内维护、不创建 `.coda/`。写工作区前须经 `Leases::assertWrite(&workspace, clientId)` 核对；他端持有活跃租约时返回 HTTP `409`（`leaseLost`）；强制接管（`takeOver` / `claimDetailed(true)`）仅限可信宿主在主人明确确认后调用，绝不暴露给插件 C1 接口。
3. **文件写入队列与三态锁（`WriteQueue`）**：桌面所有受管文件操作（`ScopedFiles`、原生业务路由、历史落盘、v2 插件 `fs.*`）共用同一个 `coda_core::storage::WriteQueue`，锁粒度遵循以下并发规则：
   - `LockKind::Read`：共享读锁，排队等待（上限 30s），与 `Read` 及 `Owner` 兼容。
   - `LockKind::Write`：排他写锁，覆盖写、改名、删除、复制必须持锁；业务路由对冲突写立即返回 `409 EBUSY`（或按原语排队），完整快照使用同目录临时文件 + 原子重命名（`WriteMode::Atomic`），只允许新建时使用 `WriteMode::Exclusive`。
   - `LockKind::Owner`：仅用于活跃对话回合持有自身会话文件（单写者占有），排斥重叠路径及祖先目录上的 `Write` / `Owner`（防止回合中途会话或目录被改名/删除/并发写），但**允许并发 `Read`**（回合内列表摘要与跨 Bot 只读历史不死锁）。`SessionStore` 追加或重写时必须附带原文件 SHA-256 做原子 CAS。

### 2.5 新增或修改桌面原生路由规范

1. **路由登记**：在 `crates/codaRuntime/src/routes/mod.rs`（`Route::lookup`）或 `dispatch.rs` 登记方法与路径，并在变更对外 HTTP 契约时同步更新 `packages/contracts/frontendApi.json`。
2. **统一守卫**：设备限权、来源校验与工作区解析必须复用 `crates/codaRuntime/src/routes/guard.rs`（`guard::devicePolicy`、`guard::localClient`、`guard::appRequest`）与 `routes/workspace.rs`（`resolveWorkspace`）及配对设备保护 `files/pairedGuard.rs`（保护 `~/.coda` 下 `.agent`、`.coda.json`、`bots.json`、`skill` 与头像目录），严禁在单个路由内手写绕过或放宽守卫。
3. **响应信封与状态码**：保持与 `@coda/server-kit` 一致的 `{ code, data, message }` 信封及状态码语义（401 会话失效、402 积分不足、403 权限不足、404 资源不存在或跨租户隔离、409 状态/版本/租约冲突、429 限流、502 上游响应异常、503 服务不可达；5xx 对外文案统一为「服务暂时不可用，请稍后再试」）。
4. **移动端白名单同步**：若某接口在未连接电脑的 Android 手机本机同样开放，须核对 `crates/codaRuntime/src/mobile/gateway.rs` 的 `mobileLocalApiAllowlist` 与权限边界。

### 2.6 构建期跨语言内嵌同步清单（必查项）

Rust 编译期会调用本机 Bun 或通过 `include_str!` 将下列 TypeScript 源码与配置内嵌进二进制产物。**修改左侧任一 TS 文件时，必须重新编译对应 Rust crate 并验证双端一致性**：

| TS 源位置 | Rust 消费位置与构建方式 | 维护约束 |
| --- | --- | --- |
| `packages/bot`（6 个白名单源文件） | `crates/codaPluginHost`（`buildPolicy.rs` + `bundlePolicy.ts` → `botPolicy.js`） | 纯函数、零 Node/Bun I/O 依赖，QuickJS 内运行 `reviewToolCall` 等策略 |
| `packages/bot/src/index.ts` | `crates/codaRuntime/build.rs` → `botCards.json` | 预设角色卡、开场白与内置工具插件映射 |
| `packages/tools/canvas/src/runtime.ts` | `crates/codaRuntime/build.rs` → `canvasOperations.json` | 工作台画布工具 Schema 与操作定义 |
| `packages/tools/mediaGeneration/src/runtime.ts`、`packages/music/src` | `crates/codaRuntime/build.rs` → `mediaSchemas.json` | 媒体与音乐工具参数 Schema |
| `packages/contracts/src/modelData.ts`、`packages/bot/src/workPrompt.ts` | `crates/codaRuntime/build.rs` → `models.json`、`workPrompt.json` | 内置模型元数据与 Work 系统提示词 |
| `packages/bot/src/operationSpecs.ts` | `crates/codaRuntime/build.rs` → `appOperations.json` | `appOperation` 管理动作定义 |
| `apps/desktop/web/src/lib/browserCapabilities.ts` | `crates/codaRuntime/build.rs` → `browserProbe.js` | 移动端系统 WebView 浏览器能力预检脚本 |
| `packages/contracts`（Zod Schemas） | `exportContracts.ts` + `cargo-typify` → `crates/codaContracts/src/generated.rs` | 改契约必须重跑导出脚本并一并提交 TS、JSON Schema 与 Rust |
| `packages/i18n` 语言词条 | `crates/codaRuntime/src/desktop/locale.rs`（`include_str!`） | 遵循 `AGENTS.md` 多语言规则 |
| `packages/tools/fishPet/src/petSprites.json` | `crates/codaRuntime/src/plugins/services/companion.rs`（`include_str!`） | 巨型单行资源，勿在终端直接整文件输出 |
| `packages/contracts/src/hostApi.ts`、`packages/ffmpeg` 白名单 | `crates/codaHost/src/{service,ffmpeg}.rs`（**手工镜像**） | **改一侧必须手工同步另一侧**，未列名动作一律拒绝 |

---

## 3. 跨语言契约体系（C1–C4）规范

| 契约 | 当前版本 | TS 权威定义 | Rust 对应模块 | 用途 |
| --- | --- | --- | --- | --- |
| **C1** | `wire: 1` | `@coda/contracts/hostApi`、`@coda/host` | `crates/codaHost` | v2 插件/模块访问宿主的唯一受控能力通道（`call` / `events`） |
| **C2** | v2 为 `2/2`；v1 为 `1/1` | `@coda/contracts/pluginManifest` | `crates/codaContracts`、`codaRuntime::plugins` | 插件与模块清单校验、能力声明与文件头解析 |
| **C3** | `kernel: 2`、`codaSession: 2`（含 `codaKernel/1.1` 媒体块） | `@coda/contracts/kernelEvent`、`sessionFile`、`@coda/agent-kernel` | `crates/codaKernel` | 对话回合事件流、JSONL 会话树存档与媒体引用块 |
| **C4** | `inventory: 1` | `@coda/contracts/apiInventory`、`frontendApi.json` | `crates/codaRuntime/src/routes` | 客户端 HTTP 路由清单、状态码候选与 SSE/NDJSON 流式帧约定 |

### 3.1 C1 宿主能力门禁铁律（`crates/codaHost`）

1. **实时权限取交集**：每次插件调用都由可信宿主按 `清单声明 (declared) ∩ 主人已授权 (granted) ∩ 本次调用上下文 ∩ 设备限制` 计算有效权限（`coda_host::Invocation::new(&declared, &granted)`）。缺字段或 `false` 一律不授权；严禁信任插件自报的身份、工作区路径或字符串句柄。
2. **受限文件（`fs.*`）与租约（`lease.*`）**：路径只能使用具名根（`workspace`、`pluginData` 等）加相对路径，封堵 `..`、反斜线、符号链接、Windows 重解析点与跨根 glob；`read/stat/list/glob` 需 `read` 权限，`write/mkdir` 需 `write` 权限，`remove` 需 `remove` 权限，`move` 源需额外 `remove` 权限。
3. **受限出站网络（`fetch.*` / `socket.*`）**：
   - 仅允许精确列名的规范化公网 `https://` origin（无用户名密码、无通配符、禁止自动跟随重定向）；每次连接核验全部 DNS 解析结果并固定实际远端公网 IP，拒绝回环、私网、链路本地、云元数据及纯 TUN Fake-IP（`198.18.0.0/15`；若同时解析出 Fake-IP 与真实公网 IP，仅连接真实公网 IP，混入其他保留地址则整笔拒绝）。
   - `requestOrigin: true` 仅代表允许向主人弹出单次精确 origin 授权卡（不跨调用、无提问通道即拒绝、不附带任何凭据）。
   - **内置插件随调用单次只读例外**（须四条同时满足）：① 字节与随包发行完全一致的内置插件；② 当前调用已通过 `reviewToolCall` 审查，目标取自工具声明且传入的公网 `https://` `url` 参数，且 `declared` 与 `granted` 均开启 `requestOrigin`；③ 隔离为独立只读槽位，仅放行无凭据、无正文的 `GET`/`HEAD`（含 `fetch.stream`），剥离敏感头，严禁 `POST`、凭据或 `socket.open`；④ 不自动跟随重定向（跨源重定向直接拒绝）。
   - **凭据注入与 WebSocket 鉴权**：插件自填的 `Authorization`、`Cookie`、`Host` 等敏感头一律丢弃，上游响应中的令牌/Cookie 一律剥离。连接后鉴权统一走 `socket.authenticate`，由 Rust 核对绑定的 `pluginAccount` 与预注册协议策略（如 QQ identify/resume 帧），严禁把含令牌的帧回传插件或写入日志。
4. **私有存储（`kv.*` / `sqlite.transaction`）与受控桥（`ffmpeg` / `asr` / `browser` / `routes` / `service`）**：SQLite 仅限插件私有库参数化事务，禁止 `ATTACH`、扩展加载与文件/网络函数；`ffmpeg`/`asr`/`browser` 独立授权且不暴露原生 shell 或任意 CDP socket；`routes.*` 仅限插件自有命名空间，不得遮蔽 `/api`、`/v1`、`/oidc`、`/mcp`，不得把配对/接力请求当作 loopback；`service` 仅转发 `codaHost/src/service.rs` 明确登记的动作并再次经过 `toolsForSender()` 与 `reviewToolCall()`。

### 3.2 C3 会话存档与媒体引用块规范

- 所有字符串与自由 JSON 键必须为合法 Unicode 纯量；线路、存档与旧会话迁移严格拒绝孤立代理码（仅可信生产端在构造新正文前可用 `prepareKernelWriteText` / `prepareKernelToolResult` 替换为 `U+FFFD`，结构 ID/leaf 字段禁止替换）。
- `codaKernel/1.1` 的 `audio`、`video`、`resource` 块仅保存工作区内相对路径与元数据，宿主必须在用户输入、插话追加、工具结果、助手回复、历史加载及单次请求投影覆盖全部入口校验路径边界与符号链接，越界一律报 `INVALID_MEDIA_PATH`。

### 3.3 重新生成 Rust 契约类型与校验要求

修改 `packages/contracts/src/` 下的契约 Schema 或桌面路由后，在仓库根目录显式执行（不隐式绑入日常 `build` 或 CI）：

```sh
cargo install cargo-typify --version 0.10.1 --locked
bun packages/contracts/scripts/exportContracts.ts
bun run --cwd packages/contracts validate:inventory
cargo build --locked -p coda-contracts
bun run typecheck
```

> **安全铁律**：Rust `serde` 反序列化成功不保证覆盖全部 JSON Schema 关键字（如 `const`、细粒度数值范围、Zod `refine`）。宿主在接收端必须显式校验协议版本、枚举范围、规范化 URL、严格 SemVer、相对路径与上下文归属，**严禁仅凭反序列化通过就放行**。

---

## 4. 插件与扩展清单及运行规范

### 4.1 扩展类型全景

| 类型 | 脚手架 / 目录 | 清单版本 | 标识规则 | 构建产物路径 | 运行时目录 | 运行位置 |
| --- | --- | --- | --- | --- | --- | --- |
| `tool`（v2） | `@coda/tools-scaffold` · `packages/tools/*` | `schemaVersion: 2`<br>`apiVersion: 2` | `name`: `/^[a-z][a-zA-Z0-9]*$/` | `build/toolsV2/<name>.tool.js` | `data/toolsV2/<name>.tool.js` | 桌面 `codaPluginHost` QuickJS（唯一启用源） |
| `module`（v2，已停用） | 受限模块历史格式（M2 已随 `/api/modules/*` 与 `ModuleRuntime` 移除） | `schemaVersion: 2`<br>`apiVersion: 2` | `name`: `/^[a-z][a-zA-Z0-9]*$/` | 首行 `/*! codaModule:<JSON> */` ESM | — | 仅保留清单 schema，桌面端不再加载 |
| `node` | `@coda/nodes-scaffold` · `packages/nodes/*` | `schemaVersion: 1`<br>`apiVersion: 1` | `name`: `/^[a-z][a-zA-Z0-9]*$/` | `build/nodes/<name>.umd.js` | `data/nodes/<name>.umd.js` | Work 画布页面（WebView / 浏览器） |
| `ext` | `@coda/ext-scaffold` · `packages/ext/*` | `schemaVersion: 1`<br>`apiVersion: 1` | `id`: `/^ext-[a-z][a-zA-Z0-9]*$/` | `build/ext/<id>.umd.js` | `data/ext/<id>.umd.js` | Work 文档页（Dockview） |
| `team` | `@coda/teams-scaffold` · `packages/teams/*` | `schemaVersion: 1`<br>`apiVersion: 1` | `name`: `/^[a-z][a-zA-Z0-9]*$/`（禁保留字） | `build/agents/<name>/` 与 `.agent.zip` | `data/agents/<name>/` | 桌面 `codaRuntime::delegation` |
| `skill` | `packages/skills/*` | `SKILL.md` frontmatter | 小驼峰目录与 `name` | `build/skills/<name>/` | `data/skills/<name>/` 或工作区 `skill/` | 流程说明注入，不承载工具代码 |

- 文件名或目录名必须与清单中的 `name`（扩展为 `id`）逐字一致，不一致时拒绝构建或返回 HTTP `400`。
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

- **v2 工具与模块附加字段（`pluginManifestV2Schema`）**：
  - `backend`：固定 `"esm"`；打包产物为单一内联 ESM，**唯一允许保留的外部导入为 `@coda/host`**，严禁包含 Node/Bun 内置模块、原生模块、动态任意 `import()` 或 `eval`。
  - `capabilities`：必填权限声明对象（申请所需的 `fs`、`network`、`kv`、`sqlite`、`secretStore`、`ffmpeg`、`asr`、`browser`、`routes`、`service`、`companionWindow` 等最小集合；清单只是申请，实际运行仍受宿主授权记录 `grants.json` 与当次上下文交集约束）。
- **工具专属字段（`toolSpecificSchema`）**：`prompt`（可选静态提示词，上限 `20000` 字符）、`components`（聊天卡片组件名数组，最多 `100` 项，禁保留名 `config`）、`configComponent`（布尔值，是否含自定义配置面板）、`configRules`（`@form-create/element-ui` 纯 JSON 规则数组，最多 `100` 项）。
- **节点专属字段（`nodeSpecificSchema`）**：`configRules`（最多 `100` 项纯 JSON 对象）。
- **文件扩展专属字段（`extSpecificSchema`）**：`id`、`extensions`（不带点的小写字母数字后缀，最多 `64` 项；`resourceKind === "file"` 时至少 1 项）、`resourceKind`（`"file" | "canvasNode"`）、可选 `text`、可选 `icon`（上限 `64 KiB`，仅限 `http:`/`https:` 或安全 `data:image/*`）、`configRules`。
- **团队专属字段（`teamSpecificSchema`）**：`name`（禁 Windows 设备保留名及原型污染键）、`entry`（必须在 `members` 中）、`members`（`1`–`64` 位成员，成员名不可仅大小写不同，委派图 `delegates` 禁止成环）、可选私有 `tools`。

### 4.3 单行文件头与客户端包格式

- 构建器在单文件产物第 1 行写入 `/*! codaTool:<JSON> */`（或 `codaModule`、`codaNode`、`codaExt`），JSON 字符串中的 `/` 统一转义为 `\u002f` 防止提前闭合注释；宿主静态列表扫描只读取首行，不执行插件代码。
- 声明了 `components` 或 `configComponent` 的工具，第 2 行紧跟 `/*! codaToolClient:{"code":"...","css":"..."} */`（独立编译的浏览器 UMD 组件包，经 `/api/tools/renderers` 与 `/api/tools/client` 下发，绝不暴露后端代码、配置或凭据）。
- **注意**：`build/tools*/*.tool.js`、`build/{nodes,ext}/*.umd.js` 首行与次行内联了完整 `readme.md`、组件与样式，单行可达数十万字符；排查时严禁直接 `cat` 整文件，应只截取首行或解析指定字段。

### 4.4 错误码、版本保护、内置同步与脱敏规则

1. **HTTP `400` vs `409`**：
   - `400`（`PluginManifestError`）：`kind: "corrupt"`（缺文件头、JSON 非法、非严格 SemVer、含废弃字段、`tool`/`team` 误写 `environments`、文件名与标识不符）或 `kind: "unsupported"`（`schemaVersion` / `apiVersion` 高于当前宿主上限，提示更新应用）；已安装列表捕获后写入 `loadError`。
   - `409`（覆盖与冲突保护）：非强制安装（`force !== true`）时，若同名已安装插件版本损坏、待安装版本不高于现有版本（`compareSemver(next, installed) <= 0`），或团队目录存在本地修改 / 缺失 `.codaInstall.json` SHA-256 指纹，一律拒绝并返回 `409`；开发者选项开启 `force: true` 时跳过版本顺序与指纹比较并清除 `.removed` 标记。
   - **桌面能力授权门槛**：通过 HTTP 直接安装声明了非空宿主 `capabilities` 的第三方 v2 插件会返回 `403`，引导经 `pluginBuilder` 弹出主人能力授权卡确认后写入 `<data>/toolsV2/grants.json`。
2. **内置同步与卸载保留（`bundled.json`、`.removed`、`.invalid`）**：
   - 桌面以 `<data>/toolsV2/` 为工具插件唯一主源（`syncBundledV2` 同步随包 `app/toolsV2/`，同时兼容旧 `tools/<name>.removed`、首次安装 `fishPet.disabled`（`disabledOnFirstInstall`）、按需安装集合 `optionalBundledTools`（`defaultInstalled: false`）及退役内置插件清理 `retiredBundled`）；节点与扩展同步至 `<data>/{nodes,ext}/`；技能与团队在首次启动未见 `initialized` 标记时初始化，后续保留用户增删改。
   - 用户主动卸载插件时写入 `<name>.removed` 空标记，重启与升级均不自动恢复；重新安装时删除 `.removed`。
   - 启动发现同名文件与 `bundled.json` 哈希不同且无法解析出合法版本时，先以 `0600` 权限备份为 `<文件名>.<内容哈希>.invalid`（同内容仅备一次），再写入随包版本。
   - 列表接口的 `builtin` 字段只按当前发行包内置目录文件名集合判定，严禁按 `author === "Coda Bot"` 判定。
3. **非本机限权与敏感字段脱敏（`redactSecrets`）**：
   - 插件的安装、启停、卸载与配置保存只接受本机请求（配对设备与接力返回 `403`；非本机读取列表时 `canManage`/`canConfigure` 为 `false` 且 `config` 返回 `{}`）。
   - 凡涉及密钥、Token、Cookie、密码的表单字段，必须在 `configRules` 中标记 `sensitive: true` 或 `props: { type: "password", showPassword: true }`。宿主在管理输出与对外 MCP 返回中对敏感字段及键名匹配 `/(?:api.?key|access.?token|refresh.?token|password|secret|authorization|cookie)$|^token$/i` 的非空值统一替换为 `"[REDACTED]"`；保存接口收到 `"[REDACTED]"` 时直接报错拒绝，防止覆盖真实密钥。

---

## 5. 插件开发实操与脚手架规范

### 5.1 工具插件开发（v2 单一架构）

内置工具子包位于 `packages/tools/<name>/`，统一采用 v2 架构（旧版 v1 `build.ts` / `src/index.ts` 已全面退役移除）：

```text
packages/tools/exampleTool/
  package.json       # scripts 含 "build": "bun buildV2.ts" 与 "build:v2": "bun buildV2.ts"
  tsconfig.json      # extends "../../../tsconfig.base.json"
  readme.md          # 必须包含 7 个标准章节（见 5.3 节）
  buildV2.ts         # v2 构建配置（含 entry: "src/v2.ts"、outDir、capabilities）
  src/v2.ts          # 默认导出 ToolPluginV2（仅可使用 @coda/host 与纯 JS）
  src/exampleCard.vue # 可选：对话结果卡片或配置面板组件
```

- **桌面 v2 后端（`src/v2.ts` + `buildV2.ts`）**：
  - 在 `src/v2.ts` 默认导出 `ToolPluginV2`（`@coda/tools-scaffold/runtime`），所有文件、网络、KV、浏览器、FFmpeg、ASR 或宿主业务动作统一调用 `import { call, events } from "@coda/host"`。
  - 在 `buildV2.ts` 调用 `createToolConfig({ name, entry: "src/v2.ts", outDir: "../../../build/toolsV2", capabilities: { ... }, displayName, description, ... }, import.meta.url)`，自动产出带 `schemaVersion: 2, apiVersion: 2, backend: "esm"` 首行清单的单一 ESM 包。
  - **QuickJS 运行配额**：最多 64 个实例、8 并发，单运行时堆上限 `32 MiB`、栈 `512 KiB`、单次 JS CPU 求值预算 `1.5s`；外层挂钟超时默认 `120s`（`ffmpeg`/`asr`/`media` 服务调用放宽至 `660s`，`question` 等待主人回答放宽至 `1800s`，超时或取消自动触发子 `CancellationToken`）。
- **Vue 组件约束**：对话组件接收 `{ tool: ToolCall, directory?: string }`（须兼容仅有 `args/result` 的历史回放消息）；配置组件接收 `modelValue`、`disabled`、`callAction(action, input?)`（调用 `/api/tools/action` 按插件名互斥串行执行）。组件须显式导入所需 Element Plus 组件与样式，遵循小驼峰模板属性规范。

### 5.2 节点、文件扩展、团队与技能规范

- **工作台节点（`packages/nodes/<name>`）**：基于 `@coda/nodes-scaffold`（`createNodeConfig`）与跨节点共享包 `@coda/node-shared` 构建；文本生成统一经宿主接口 v4 `useNode().ai.generate()` 调用，FFmpeg 经 `await useNode().ffmpeg(signal?)` 流式调用。节点对外能力一律声明为**节点函数**，由 Agent 经 `canvas` 插件的 `nodeTools` / `workbench` 调用，**禁止为单个节点另建工具插件**。
- **文件扩展（`packages/ext/<name>`）**：在 `src/metadata.ts` 声明 `ExtMetadata`，经 `@coda/ext-scaffold` 构建为 `ext-<小驼峰>.umd.js`，只接收宿主注入的 `context`，不导入 `apps/desktop/web` 源码。
- **团队（`packages/teams/<name>`）**：维护 `team.json`、`members/*.md`、可选 `skills/` 与 `knowledge/`，由 `@coda/teams-scaffold` 的 `createTeamConfig` 校验打包，统一经宿主 `runTeam`（及 Work `subAgent` / `/a2a/:name`）调用。
- **技能（`packages/skills/<name>`）**：仅在 `SKILL.md`（frontmatter 含 `name`、`description` 与 `metadata.{version,displayName,author,repository,license}`）与 `references/` 中编写多步流程与领域规范，**不承载工具执行逻辑**。

### 5.3 插件子包 7 章节 `readme.md` 硬性模板

所有新增或修改的内置插件子包（`packages/tools/*`、`packages/nodes/*`、`packages/ext/*`、`packages/teams/*`），其 `readme.md` 必须完整包含以下 7 个一级或二级标准章节：
1. `清单与标识`
2. `功能职责`
3. `接口与能力`
4. `配置规则`
5. `运行环境与边界`
6. `构建与开发`
7. `仓库与许可`

---

## 6. 宿主登记清单与交付验证流程

### 6.1 新增内置工具插件宿主登记表

| 登记位置 | 要求 | 作用与遗漏后果 |
| --- | --- | --- |
| `packages/bot/src/index.ts` 的 `reviewToolCall()`（`autoTools`、`autoModeTools`、`costTools` 及 `reviewStrict`/`reviewAuto` 分支） | **必须** | 按风险类别（只读、改工作区、改全局、消耗算力、对外发送/上传、删除覆盖）登记每个工具名（含内置插件及 `scienceTools` 等宿主原生工具）；漏登会被判为“未登记工具”触发拦截或弹卡，且同步内嵌进桌面 Rust `PolicyWorker` |
| `packages/bot/src/index.ts` 的 `builtinToolPlugins` | **必须** | 插件名 → 导出的全部 `ToolDefinition.name` 权威表；漏登会导致按插件绑定展开与 `codaRuntime` 工具目录装配缺失 |
| `apps/desktop/web/src/components/bot/botToolLabels.ts` 的 `toolActions` | **必须** | 工具名 → `[动词, 宾语]`，用于对话进度行展示（含 Science 等宿主工具与子动作标签） |
| `crates/codaHost/src/service.rs`、`packages/contracts/src/hostApi.ts` 与 `crates/codaRuntime/src/plugins/services/` | 按需（新增宿主 `service` 能力时） | 双边镜像登记服务动作 Schema 并实现受信处理器，未登记动作一律拒绝 |
| `crates/codaRuntime/build.rs` | 按需（内嵌 Schema 或卡片时） | 同步编译期内嵌 JSON 产物 |
| `packages/bot/src/index.ts` 的 `botToolGroups` / `modelChoiceTools` / `coreBotToolPlugins` / `botPresets` / `exclusiveBotToolPlugins` | 按需 | 低频工具折叠组（如 `"science"`）、媒体模型选择卡、常驻基础插件、预设推荐（可声明 `requiresModule` 按模块三态过滤）、单会话独占连接器（如 QQ/邮箱后台插件另接 `codaRuntime/src/plugins/background/`） |
| `crates/codaRuntime/src/plugins/installer.rs` | 按需 | 首次安装默认禁用（`disabledOnFirstInstall`）或默认不自动安装的可选内置工具（`optionalBundledTools`） |
| `packages/tools/readme.md` 及子包 7 章节 `readme.md` | **必须** | 保持集合索引与内联文档同源码一致 |

### 6.2 新增内置节点、扩展、团队与技能登记表

| 登记位置 | 要求 | 说明 |
| --- | --- | --- |
| `packages/contracts/src/nodeMenu.ts` | 按需 | 节点在画布添加菜单中的默认排序 |
| `apps/desktop/web/src/components/settings/panels/general/nodeMenuSettings.vue` | 按需 | 设置页节点图标映射 |
| `apps/desktop/web/src/lib/anonymousData.ts` 与 `apps/telemetry/src/worker.ts`（`nodeTypes`） | 按需 | 匿名统计识别的节点类型（两端同时登记） |
| `packages/{nodes,ext,teams,skills}/readme.md` | **必须** | 更新对应集合目录索引 |

### 6.3 交付验证清单

根据本次修改涉及的范围，按顺序显式执行对应检查（不新增测试模块或自检脚本，未执行的步骤在说明中如实列出）：

1. **契约与路由同步**：改了 `packages/contracts` 则执行 3.3 节重生成 `coda-contracts` 并运行 `bun run --cwd packages/contracts validate:inventory`；改了 `apps/lite/server/src/routes` 则执行 `bun run --cwd apps/lite/server routes`。
2. **类型与静态检查**：
   - TS 全仓或受影响包：`bun run typecheck`
   - Rust 宿主与模块：`cargo check --workspace --locked`（及受影响 crate 的 `cargo clippy --locked`）
3. **插件构建验证**：
   - 开发态全量构建（含 `musicAudio` 与 `toolsV2`）：`bun run dev:plugins`
   - 生产态分项构建：`bun run build:tools`（清空并产出 `build/toolsV2`）、`bun run build:nodes`、`bun run build:ext`、`bun run build:teams`
4. **运行与桌面落地验证**：使用临时隔离数据目录（`CODA_DEV_ROOT`）验证启动、接口状态码（`400`/`403`/`409`）、权限审查与 `redactSecrets` 脱敏；涉及客户端交付收尾时，按 [`AGENTS.md`「本地测试与桌面落地」](../AGENTS.md#本地测试与桌面落地) 先征询用户同意再执行桌面构建安装。
5. **文档实时收口**：核对受影响的主文件夹 `readme.md`、模块 `readme.md`、本白皮书与 [`docs/versionCheckpoints.md`](./versionCheckpoints.md) 已同步更新，且无残留死链或重复规则文档。
