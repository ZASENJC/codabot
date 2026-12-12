# Coda 项目地图

本文按源码整理仓库的整体结构、各部分的职责与相互关系，帮助新会话快速找到入口。它是**某一时刻的快照**，规则以 [`AGENTS.md`](../AGENTS.md) 为准，阅读顺序以 [`docMap.md`](./docMap.md) 为准；与源码冲突时以源码为准。

**按功能查源码** → [功能架构地图](./featureMap.md) · `bun run map 关键词` · 反查 API 用 `bun run map --routes 路径`。

## 0. 快照信息

| 项 | 值 |
| --- | --- |
| 基线 | `dev` 的 `51c10bcb`，在 [#113](https://github.com/ZASENJC/codabot/pull/113) 的 `8b16233c` 补录文档引擎、工具与路由。其余规模数据保留基线口径，当前目录以查询命令为准。 |
| 版本 | `0.2.8`（根 `package.json`，`0.x.y` 仍属内测开发版） |
| 阶段 | 桌面与 Android 均为进程内单 Rust 宿主，安装包不含 Bun；产品线进度见第 11 节 |

## 1. 全景

```mermaid
flowchart TB
  subgraph clients["客户端（用户设备）"]
    desktop["Tauri 桌面 Coda Bot<br/>apps/desktop/shell + crates/*<br/>单 Rust 宿主"]
    android["Android APK<br/>apps/desktop/mobile + crates/*<br/>单 Rust 宿主"]
    browser["浏览器<br/>线上 Web / 接力页面"]
  end
  web["统一前端 Vue 3<br/>apps/desktop/web"]
  workbench["Work 工作台签名包<br/>packages/workbench"]
  editors["原生文档编辑界面<br/>packages/docEditors"]
  web --> editors
  kernelRepo["codacli 内核<br/>codacli 仓库（git 依赖）"]

  subgraph cloud["本仓云端与边缘服务"]
    lite["线上 Web 后端<br/>web.codabot.app<br/>apps/lite"]
    relay["接力中继 Worker<br/>relay.codabot.app<br/>apps/relay"]
    site["官网与下载 Worker<br/>codabot.app<br/>apps/site"]
    fb["feedback / telemetry Worker"]
  end
  subgraph ext["外部在线服务"]
    sso["在线身份认证（OIDC）<br/>auth.codabot.app"]
    gateway["在线模型网关（/v1）<br/>gateway.codabot.app"]
  end
  subgraph store["存储"]
    r2[("R2 / S3<br/>更新包 · Coda Cloud 产物")]
    d1[("D1 / Durable Object")]
  end

  desktop --> web
  android --> web
  browser --> web
  web -. 按需下载 .-> workbench
  desktop -->|进程内链接| kernelRepo
  desktop -->|OIDC 登录| sso
  desktop -->|在线模型 /v1| gateway
  desktop <-->|出站 WebSocket| relay
  browser --> lite
  browser --> relay
  lite --> sso
  lite --> gateway
  relay --> sso
  lite --> r2
  site --> r2
  relay --> d1
  fb --> d1
```

## 2. 顶层目录

| 目录 | 内容 |
| --- | --- |
| `apps/desktop/` | 客户端：`shell`（Tauri 外壳，Rust）、`web`（统一前端）、`mobile`（Android）、`updateServer`（本地更新静态服务） |
| `apps/lite/` | 线上 Web 工作台后端（`server/`） |
| `apps/relay`、`apps/site`、`apps/workspace`、`apps/news`、`apps/feedback`、`apps/telemetry` | Cloudflare Worker |
| `crates/` | 客户端 Rust 核心：`codaBundler`、`codaContracts`、`codaCore`、`codaHarness`、`codaHost`、`codaKernel`、`codaMobile`、`codaNews`、`codaPluginHost`、`codaRemoteDesktop`、`codaRuntime`、`codaScience`、`codaWork` |
| `packages/` | TS 包：插件生态、领域库、服务端共享库、产品/模块前端包 |
| `docs/` | 规则、设计、进度与历史记录（入口 [`docs/readme.md`](./readme.md)） |
| `deploy/` | 用户自部署标准基础设施模板（如 `deploy/selfHostedTurn/` 宿主机桌面远控自建 coturn 一键脚本与 Compose 模板），不含二进制、不入客户端安装包 |
| `compat/ohos` | 鸿蒙 HAP 实验构建（旧脚本依赖已退役的 Bun 客户端后端，暂无法打包，见其 readme） |
| `brand/logo` | 各平台品牌图标源文件 |
| `patches/` | `@vue-flow/core@1.48.2` 补丁 |
| `.github/workflows/` | 仅 `pr.yml`（校验开向 `main` 的 PR 来自 `dev`） |
| `build/`、`target/`、`data/`、`.tauriDev/`、`work/` 等 | 产物与本机数据，均被 `.gitignore` 忽略 |

工作区声明：Bun workspaces 覆盖 `apps/desktop/*`、`apps/lite/*`、`apps/site`、`packages/*`、`packages/{nodes,teams,ext}/*`（其余 Worker 不在 Bun workspaces 内）；Cargo workspace 覆盖 `apps/desktop/shell`、`crates/` 下 13 个顶层 crate 与 `crates/codaHarness/agent` 远端助手，共 15 个成员。

## 3. 客户端 Rust 宿主

### 3.1 crate 依赖

```mermaid
flowchart BT
  contracts["coda-contracts<br/>线上传输类型（生成）"]
  core["coda-core<br/>网关 · 存储 · 钥匙串 · 账号 · 更新"]
  bundler["coda-bundler<br/>编译期 oxc 转译打包"]
  host["coda-host<br/>C1 能力门禁"]
  kernel["coda-kernel<br/>codacli 适配"]
  pluginHost["coda-plugin-host<br/>QuickJS 插件与策略"]
  work["coda-work<br/>Work 协作空间后端"]
  harness["coda-harness<br/>Harness 路由与目录校验"]
  science["coda-science<br/>Science 科研后端"]
  news["coda-news<br/>News 本地引擎"]
  mobile["coda-mobile<br/>移动端协议与桥"]
  remoteDesktop["coda-remote-desktop<br/>桌面远控媒体进程"]
  docs["coda-docs<br/>文档读写与会话"]
  runtime["coda-runtime<br/>回合 · 工具 · 路由 · MCP"]
  shell["coda-desktop<br/>Tauri 外壳"]
  nhc["codacli<br/>coda + coda-protocol"]

  core -. model feature .-> contracts
  host --> contracts
  host --> core
  kernel --> contracts
  kernel --> core
  kernel --> nhc
  pluginHost --> contracts
  pluginHost --> host
  pluginHost -. build .-> bundler
  work --> contracts
  work --> core
  work -. build .-> bundler
  harness --> core
  science --> contracts
  science --> core
  news --> contracts
  news --> core
  mobile -. relay feature .-> core
  docs --> core
  work --> docs
  science --> docs
  runtime --> docs
  shell -->|桌面| docs
  runtime --> contracts
  runtime --> core
  runtime --> host
  runtime --> kernel
  runtime --> pluginHost
  runtime -. work feature .-> work
  runtime -. harness feature .-> harness
  runtime -. science feature .-> science
  runtime -. news feature .-> news
  runtime -. build .-> bundler
  shell -->|桌面| runtime
  shell -->|桌面| core
  shell -->|桌面| contracts
  shell -->|Android / iOS| mobile
  shell -. product-bot .-> remoteDesktop
```

`coda-kernel` 依赖 [Waitforw1nd/codacli](https://github.com/Waitforw1nd/codacli) 的固定提交，版本及嵌入接口见[内核说明](../crates/codaKernel/readme.md)。

### 3.2 各 crate

| crate（目录） | 规模 | 职责与关键类型 |
| --- | --- | --- |
| `coda-bundler`（`crates/codaBundler`） | 2 文件，约 1.1k 行 | 编译期纯 Rust `oxc` TS 去类型转译与白名单 ESM 打包（供 `coda-runtime`、`coda-work` 的 `build.rs` 与 `packages/bot/buildPolicy.rs` 调用） |
| `coda-contracts`（`crates/codaContracts`） | 2 文件，约 6.2k 行 | `generated.rs` 由 `packages/contracts/scripts/exportContracts.ts` 生成：`HostCall`、`KernelEvent`、`SessionEntry`、`ToolDescriptor`、`PluginManifestV*` 等约 174 个类型 |
| `coda-core`（`crates/codaCore`） | 49 文件，约 35.4k 行 | 按 feature 拆分（见下表）；另有 bin `codaUpdate`（安装更新助手）与 `pack`（发布打包） |
| [coda-docs](../crates/codaDocs/readme.md) | 83 个 Rust 源文件 | 文件识别与提取、Word / Excel / PDF / PPT、会话版本和原件备份、隔离子进程。编辑器在 [docEditors](../packages/docEditors/readme.md)，格式与裁剪见[文档设计](./codaDocsDesign.md)。 |
| `coda-host`（`crates/codaHost`） | 14 文件，约 7.4k 行 | 插件宿主侧能力门禁，入口 `Invocation`；按能力分文件：`fs`（`FsMounts`）、`kv`、`lease`、`secret`、`session`、`ws`、`fetch`、`routes`、`browser`/`ffmpeg`/`asr`/`service`（Bridge trait）、`request`（C1 解码与 `Dispatcher`） |
| `coda-kernel`（`crates/codaKernel`） | 12 文件，约 3.8k 行 | 把 codacli `Engine` 嵌入宿主并适配 C3 v2：`Kernel`、`SessionFile`、`RunFrame`；`transport/` 提供 `DesktopModelTransport`；`media.rs` 处理媒体引用块 |
| `coda-plugin-host`（`crates/codaPluginHost`） | 9 文件，约 3.8k 行 | QuickJS（rquickjs）运行 v2 插件：`PluginHost`、`PluginSession`，上限 64 实例、8 并发、32 MiB 堆；`policy/` 的 `PolicyWorker` 运行内嵌的 `packages/bot` 策略 |
| `coda-work`（`crates/codaWork`） | 16 文件，约 12.0k 行 | Coda for Work 专属后端：工作台规格（`expectedHostVersion: 9`）、离线协作空间 SQLite FTS5、CF 一键部署器与 35 个协作空间工具 |
| `coda-harness`（`crates/codaHarness`） | 126 文件，约 50.6k 行（另有 `agent/` 11 文件，约 1.9k 行） | Coda Harness 专属后端：`harnessSpec`（`expectedHostVersion: 7`）、编程工作区目录校验 `validateCodingDirectory` 与路由判定；`remote/` 为远程 VPS 中枢 `RemoteHub`（主机档案与指纹、`russh`（仅 `ring`，不含 `aws-lc`）连接池与认证、`PtyHub` 与 `vt100` 屏幕、单条多路复用事件流、短命令 / SFTP 辅助通道、tmux 持久化与转发、上传与清扫、控制权与本地 Harness 工具中枢、原生 TUI 适配器与发送流水线、远程 Claude Code 会话视图、`sync/` 工作树镜像同步引擎（只检测、手动同步，三方自动合并、熔断与待审、回收目录、`git bundle` 回流）、SFTP 远端文件栏与拖出暂存、`syncTools.rs` 同步工具与信任门、`gitReview.rs` 远端 Git 只读审阅、`helper/` 可选会话级远端助手、多跳 `ProxyJump`）；`acp/` 为外部 ACP 内核中枢 `AcpHub`（按供应商各一个：官方 `agy acp` 与本机 DeepSeek Harness `dsh --profile acp`，`dshLog.rs` 只读 `dsh` 会话日志；按工程目录隔离 `ConnPool`、合规参数白名单、如实申报 `Coda Harness`、`supervisor::processGroup` 托管、双向 JSON-RPC、历史回放与多路复用事件流），`assets/dsh/codaModelRouter.mjs` 是内嵌的「Coda 模型路由」插件。`agent/`（`coda-harness-agent`，二进制 `codaHarnessAgent`）是独立的远端助手 workspace 成员，不依赖 `coda-harness`，经根 `Cargo.toml` 的 `[profile.agent]` 构建 musl 静态二进制 |
| `coda-science`（`crates/codaScience`） | 23 文件，约 22.2k 行 | Coda for Science 专属科研后端：论文独立工作区、学术检索、Zotero、多模态 OCR、圆桌与科研绘图 |
| `coda-news`（`crates/codaNews`） | 8 文件，约 4.7k 行 | Coda News 本机引擎：`<data>/news/news.db` SQLite WAL、云端离线镜像、RSS/Atom/JSON Feed 与 OPML 导入导出、`NewsOutbound` 防 SSRF、正文清洗与三口吻 AI 伴读缓存 |
| `coda-mobile`（`crates/codaMobile`） | 8 文件，约 4.1k 行 | 移动端协议校验；`android`（Kotlin 插件桥 `MobileHandle`）、`ios`（SFSafariViewController 登录）、`relay`/`iosRelay`（iOS 回环转接） |
| `coda-remote-desktop`（`crates/codaRemoteDesktop`） | 12 文件，约 9k 行 | 宿主机桌面远程控制独立媒体工作进程（Windows DXGI/GDI 采集、MF H.264 编解码、STUN 反射探测、`str0m` WebRTC 推流与 `SendInput` 键鼠注入，仅桌面 `product-bot` 可选链接） |
| `coda-runtime`（`crates/codaRuntime`） | 503 个 Rust 源文件 | 桌面全部业务：回合、历史、审查、工具、插件、MCP、媒体任务、131 个路由源文件（3.3、3.4） |
| `coda-desktop`（`apps/desktop/shell`） | 25 文件，约 6.8k 行 | Tauri 2 外壳与组合根（3.5） |

`coda-core` 的 feature 与模块：

| feature | 模块 | 主要类型 / 作用 |
| --- | --- | --- |
| `storage` | `lease`、`storage` | `Leases`（工作区占用唯一权威）、`DataRoots`、`ScopedFiles`、`WriteQueue`（写入队列唯一权威） |
| `credentials` | `credentials`、`origin` | `Vault`（OS 钥匙串，含分片） |
| `desktopAccount` | `desktopAccount/*` | `DesktopAccountAuthority`（SSO 凭据只在 Rust）、`RelayAgent`（接力出站 WebSocket） |
| `offlineProviders` | `offlineProviders`、`modelProxy` | `OfflineProviderStore`、`MagpieBridge`、离线自定义模型代理 |
| `gateway` | `gateway/*` | `Gateway`（WebView 唯一公开入口，`bindDetached` + 开发态 Vite 上游）、`NativeRoutes`、静态页 |
| `lanTls` | `lanTls/*` | `LanTlsManager`（局域网设备互联 HTTPS）与出站 TLS 客户端 |
| `model` | `model/*` | `ModelGateway`、`ModelRoute`、`TrustedModelContext` |
| `oidc` | `oidc/*` | `OidcClient`（移动端用） |
| `supervisor` | `supervisor/*` | `GatewayHost`、`processGroup`（仅依赖 `gateway` + `tokio`） |
| 常开 | `update`、`download`、`updateLayout` | 更新验签（Ed25519）、布局版本（1 为旧 Bun 布局，2 为纯 Rust 布局）、通用模块验签 `ModuleSpec` / `verifyModule` |

### 3.3 `coda-runtime` 模块分区

| 分区 | 模块 | 职责 |
| --- | --- | --- |
| 组合与入口 | `desktop`、`dispatch`、`routes`、`loopback` | `DesktopHost`、`routesWithRegistry` 组合；`NativeDispatch` 分派对话端点；`ControlRoutes` 包住全部业务路由（含 `routes/news/`） |
| 移动端 | `mobile` | Android 单进程 Rust 宿主、`Platform::Phone` 纯聊天、本机回环网关与 `/api/mobile/*` |
| 回合 | `turn`、`driver`、`events`、`steering`、`profile` | `Turns`/`SingleSessions` 持有回合；`Driver` 执行单个 C3 回合；NDJSON 事件流；插话队列；回合来源与身份 |
| 审查与交互 | `policy`、`approval`、`interactions` | `BotPolicy`（QuickJS 中的 `reviewToolCall`）；一次性执行许可 `TurnApproval`；授权卡、提问卡、页面调用的结算 |
| 模型与上下文 | `model`、`context`、`memory` | `ModelAuthority` 每次复核模型授权并在 `BoundModel::complete` 写入 `dailyUsage.json`；请求前投影、估算与压缩；双库分层记忆 `MemoryStore`（`memory.db` + `ephemeral.db`、`.memory/MEMORY.md` 双向同步与睡眠整理器 `MemoryConsolidator`） |
| 历史 | `history`、`management` | Coda、Work、临时会话共用的历史树（会话锁、SHA-256 CAS、旧格式转换）；Work 历史管理接口（含对话回退 `rewind` 与分支 `fork`） |
| 工具 | `tools`/`tools.rs`、`builtinTools`、`registry`、`files`、`shell`、`executors` | 工具描述符装配；完整构建含 18 个工具组及界面插件 notionImport（含 `documents.rs` 文档会话、`files.rs` 经 `coda-docs` 异步抽取文档、`workspace.rs` 与仅 `harness` feature 的 `harnessRemote*.rs`）、`PageControl`、`NativeMcpSource`（含 `coda://workspace/ops-kb-skill`）、团队与群组总线；受审查的文件工具与命令；浏览器 CDP、ffmpeg、ASR 原生执行器 |
| 插件 | `plugins` | `PluginRuntime`、`PluginServices`、`BackgroundPlugins`、安装器、编译器；`<data>/toolsV2` 专供用户自定义 v2 工具插件 |
| MCP | `mcpClient`、`mcpServer`、`harnessToolkit`（仅 `harness` feature） | 外部 MCP 客户端（stdio/http/sse/DXT）；对外 `/mcp`、独立监听与 stdio（rmcp）；`harnessToolkit` 把远程 VPS 工具包经 `/mcp` 开放给 agy 会话（ACP 注入）与主人签发的对外 MCP 授权（`coda_hrt_` 令牌、作用域、外部授权卡、外传密钥扫描） |
| 协作 | `delegation` | 子任务、团队、远端 A2A 任务 |
| 媒体 | `media` | `MediaTaskEngine`（`.coda/tasks.json`、`dailyUsage.json` 唯一写者）、视频渠道、音乐目录 |

### 3.4 桌面原生路由

[前端接口清单](../packages/contracts/frontendApi.json)登记 536 条路由。下表为主要分区，按当前方法和来源文件查询用 `bun run map --routes`。原生入口见 [routes](../crates/codaRuntime/src/routes/mod.rs) 和 [dispatch](../crates/codaRuntime/src/dispatch.rs)。

| 位置 | 条数 | 前缀 |
| --- | --- | --- |
| `account.rs`、`avatar.rs`、`providers.rs`、`fetchModels.rs`、`relay.rs`、`lease.rs`、`settings/` | 6 + 2 + 3 + 2 + 2 + 3 + 16 | `/api/desktop/{account,avatar,providers,fetchModels,relay}*`、`/api/workspaces/lease/*`、`/api/settings/*`（含记忆与个性化）、`/api/audioTranscription/config` |
| [docs/](../crates/codaRuntime/src/routes/docs/mod.rs) | 11 | `/api/docs/*`（打开、修改、预览、保存、导出、关闭等） |
| `files/` | 20 | `/api/workspaces/*`（含工程「库」`/api/workspaces/files/library/*`） |
| `plugins/` | 22 | `/api/{tools,nodes,ext,plugins}/*`、`/api/desktop/plugins/install` |
| `bot/` | 21 | `/api/bot/*`（含群聊 `/api/bot/group/*`；另有 `turn/` 的回合端点） |
| `music/` | 14 | `/api/ai/music/*` |
| `mcp/`、`mcpServer/control.rs`、`pageControl.rs` | 10 + 3 | `/api/mcp/*`（含页面控制 `/api/mcp/control/*`） |
| `desktop.rs` | 13 | 剪贴板、打开链接、保存文件、选目录等 |
| `ai/`、`usage.rs` | 9 + 2 | `/api/ai/{generate,models,media/*}`、`/api/usage/{daily,activity}` |
| `skills/` | 10 | `/api/skills/*` |
| `teams/` | 9 + 1 | `/api/agents/*`、`/a2a/:name` |
| `mobileLink/` | 6 | `/api/mobilelink/*` |
| `ffmpeg/`、`audio.rs` | 6 + 2 | `/api/ffmpeg/*`、`/api/workspaces/audio/*`（仅桌面三平台编译） |
| `connection/` | 5 | `/api/connection/*`（桌面连接另一台电脑） |
| `diagnostics.rs`、`ocr.rs` | 8 + 2 | `/api/diagnostics/*`（客户端诊断日志）、`/api/ocr/*` |
| `harnessRemote/`（仅 `harness` feature） | 93 | `/api/harness/remote/*`（主机、连接、终端、事件流、历史、文件上传、探针、痕迹、端口转发、收回控制权、远端文件栏与拖出、工作树镜像同步、远端 Git 审阅、远端助手同意、远程工具包外部授权卡与对外 MCP 授权、远程联调及远程 Claude Code 会话视图；全部经 `strictLocal`；另含 `helperFetch.rs` 助手包下载验签、`toolkit.rs` 授权卡作答与授权签发吊销） |
| `harnessAcp/`（仅 `harness` feature） | 17 | `/api/harness/acp/*`（`?vendor=` 区分 `agy` / `dsh`：状态探测、非机密设置、官方 ACP 认证委派、会话列表/创建/打开/关闭/分叉、模型与档位配置、Prompt/Steering、中止、权限与提问回执、单条多路复用事件流；全部经 `strictLocal`） |
| `harnessGit.rs`（仅 `harness` feature） | 4 | `/api/harness/git/{status,diff,branches,checkout}` |
| `update.rs`、`workbench.rs` | 4 + 12 | `/api/desktop/update*`、`/api/{workbench,harness,science}/{state,install,remove,files}` |
| `workspaceCollab/` | 63 | `/api/workspace/*`（57 条业务 + 6 条工具包管理路由：协作空间注册、Cloudflare 预检/部署、文档与版本锁、运维知识库提案审稿、TODO、调研、归档、Notion 双轨导入与工具包授权） |
| `science/` | 52 | `/api/science/*`（论文工作区、学术文献、Zotero、OCR 审校、多模型圆桌与科研绘图；另 4 条签名包管理在 `workbench.rs`） |
| `news/`（仅 `news` feature） | 17 | `/api/news/*`（bootstrap、早晚报、快讯、刷新、正文抽取、已读收藏、流式三口吻锐评与双语译文、记忆沉淀、RSS/OPML 源管理与只读 `agentPulse`；`/pulse*`、`/sources*` 写操作与 `/items/:id/remember` 经 `strictLocalWith`） |
| `remoteDesktop.rs`（仅桌面 `remoteDesktop` feature） | 19 | `/api/remoteDesktop/*`（宿主机桌面远程控制状态、自建 TURN 配置与测试、无人值守 PIN、控制接管、信任设备、会话信令与按需中转凭据、20 s 心跳事件流） |
| `agent/`、`browser.rs` | 3 + 5 | `/api/agent/{mentionsource,skills}`、`/api/desktop/convertHistories`、`/api/browser/*`（含 B4 `sessions`/`close` 与 B1 `handback`） |
| `turn/`、`management/`、`desktop/reads.rs` | 7 + 17 + 2 | `POST /api/bot`、`POST /api/agent`、`/api/singleAgent/*`、`/api/agent/{list,get,create,rename,archive,message,answer,canvasResult,goal,rewind,fork,services*}`、`/api/bot/{list,state,workbenchResult}` |
| `mobile/`（仅 Android） | 7 | `/api/mobile/*` |
| `mcpServer` | — | `/mcp` |

`guard.rs`、`workspace.rs` 是共用守卫。

### 3.5 外壳与启动装配

`apps/desktop/shell/src/`：

| 文件 | 职责 |
| --- | --- |
| `main.rs` | 先处理隐藏工作模式（插件编译器、文档抽取、MCP stdio），再进 `coda_desktop_lib::run()` |
| `lib.rs`、`desktop.rs`、`mobile.rs` | 按桌面 / 移动端条件编译；`desktop.rs` 建 Tauri Builder（single-instance、deep-link、dialog） |
| `child.rs` | 单 Rust 宿主生命周期：持有 `GatewayHost` 与 `Native`，退出与更新交接时按依赖顺序排空并 `Leases::releaseAll()` |
| `native.rs` | **组合根**：创建账号、供应商、模型授权、设置、记忆、外部 MCP、执行器、插件、`NativeLink`、`RemoteClient`、`McpHost`，组成 `ControlRoutes` 后启动网关 |
| `window.rs`（含 `macChrome`、`winChrome`、`macMenu`、`macSplash`） | 主窗口、托盘、原生菜单、标题栏 |
| `fileDrag.rs` | Harness 文件栏拖出到系统的原生文件拖拽（`drag` crate，仅 macOS / Windows，`Shell::startFileDrag` 的桌面实现） |
| `navigation.rs`、`page.rs`、`overlay.rs`、`clipboard.rs`、`layout.rs` | 导航策略、退出前向页面请求批准、桌宠悬浮窗、剪贴板文字、`DataRoots::resolve` |
| `update.rs`、`handoff.rs`、`launcher.rs` | 更新器（调用 `codaUpdate` 助手）、交接、Windows 协议转发 bin `coda-forward` |

```mermaid
sequenceDiagram
  participant T as Tauri desktop.rs
  participant B as child.rs Backend
  participant N as native.rs Native
  participant G as codaCore GatewayHost
  participant W as WebView
  T->>B: start()
  B->>N: Native::start(app, layout, gateway)
  N->>N: 创建各权威与 routesWithRegistry → ControlRoutes
  N->>G: ensureStartedWith(withNativeRoutes + withStaticPage(assets/web))
  G-->>N: 回环端口
  N->>N: 启动 BackgroundPlugins、BotScheduler、RemoteClient 心跳
  B->>W: 导航到 http://127.0.0.1:端口/?desktop=1
```

开发时 `bun run dev` 经 `apps/desktop/shell/scripts/dev.ts` 执行 `cargo run -p coda-desktop`，网关把非 API 的 GET/HEAD 转给 Vite（`CODA_DEV_VITE_PORT`）。

配置：`tauri.conf.json`（`Coda Bot`、`local.coda.desktop`、deep-link `coda`，debug 加 `.dev`）；`tauri.android.conf.json`、`tauri.ios.conf.json`（`com.coda.mobile`，Tauri 移动线，是否投产未确认）；`gen/android`、`gen/apple`、`iosAssets/`、`native/*.swift`（macOS 转写与系统音频）、`installer/`（NSIS 与 WebView2）、`updateKeys.json`（官方更新公钥）。

## 4. 前端

### 4.1 `apps/desktop/web`（`@coda/web`）

| 构建 | 产物 | 用途 |
| --- | --- | --- |
| `build` | `build/web`（Android 构建经 `CODA_WEB_OUT_DIR` 输出到 `build/mobile/web`，与同时进行的桌面构建互不覆盖） | 桌面与 Android；`CODA_WEB_WORKBENCH=installed`、`CODA_WEB_HARNESS=installed`、`CODA_WEB_SCIENCE=installed` 时不打包工作台、Harness 与 Science；`CODA_WEB_NEWS=disabled` 可显式关闭 News |
| `build:web`（`--mode web`） | `build/webWorkbench` | 线上 Web，由 `apps/lite/server` 托管，注入 `VITE_CODA_HOST="web"` 且不打包工作台、Harness、Science 与 News |

路由（`src/router/index.ts`，hash history）：

| 路径 | 页面 | 条件 |
| --- | --- | --- |
| `/` | 重定向到 `/coda`、`/work`、`/harness`、`/science` 或 `/news` | 手机或首次启动去 `/coda` |
| `/coda` | 空渲染，Coda 页常驻 `App.vue` | 全端 |
| `/work` | `loadWorkbench().loadHomePage()` | 工作台可用（保留 `/home` 重定向）；切到其他一级入口时留在后台 |
| `/harness` | `loadHarness().loadHarnessPage()` | Harness 可用（非手机、非 Web）；切到其他一级入口时留在后台，对话照常推进 |
| `/science` | `loadScience().loadSciencePage()` | Science 可用（非手机、非 Web）；切走时释放租约、页面留在后台，切回时重新领取 |
| `/news` | `loadNews().loadNewsPage()` | News 可用（桌面 Coda Bot 内置，非手机、非 Web、非独立 App）；切到其他一级入口时留在后台 |
| `/workbench` | `loadWorkbench().loadWorkbenchPage()` | 画布工作台，Web 下已停用；切到 `/coda` 或 `/harness` 时留在后台保活，切到 `/science` 或 `/news` 时卸下但记着工程 |
| `/workspace/:id?` | `loadWorkbench().loadWorkspacePage()` | Work 协作空间，可用状态同 Work；切到其他一级入口时留在后台 |
| `/canvas`、`/home`、`/module/:pathMatch(.*)*` | 重定向旧地址（分别到 `/workbench`、`/work` 与 `/harness`） | — |

目录：

- `src/components/`：`bot/`（Coda 聊天、授权卡、模式切换、`newsMark.vue`）、`agent/`（内置 Agent 对话）、`builtinTools/`（按需懒加载的内置工具 `.vue` 卡片、浮窗与面板）、`news/`（全局伴随抽屉容器 `newsDrawerHost.vue`）、`remoteDesktop/`（宿主机桌面远控查看器、统计浮层、本机确认窗与提示条）、`settings/panels/`（account、providers、modules、mcp、pluginMarket、deviceLink、developer 等）、`mobile/`（Android 卡牌舞台 MVP 6 组件，已无「创作」页）、`setupGuide/`、`feedback/`、`ui/`（基础组件与四产品共用沉浸式图片编辑器 `imageEditor/`）。
- `src/lib/`：`host.ts`（`isWeb`、`hostCapabilities`）、`platform.ts`（URL 参数 `mobile`/`desktop`/`remote`/`relay`）、`moduleBundleState`/`moduleBundleInstalled`、`workbench.ts`（`createWorkbenchHost`、`loadWorkbench`）、`workbenchSource`/`workbenchInstalled`/`workbenchState`、`harness.ts`（`createHarnessHost`、`loadHarness`）、`harnessSource`/`harnessInstalled`/`harnessUnavailable`/`harnessState`、`science.ts`（`createScienceHost`、`loadScience`）、`scienceSource`/`scienceInstalled`/`scienceUnavailable`/`scienceState`、`news.ts`（`createNewsHost`、`loadNews`）、`newsSource`/`newsUnavailable`/`newsState`、`workspaceFiles.ts`（`useWorkspaceFiles`）、`webSession.ts`、`projectManifest.ts`、`cloudClient.ts`、`appMode.ts`、`modeRoute.ts`、`projectLease.ts`、`codaFiles.ts`。
- `src/stores/`：Pinia store 只有 `workspace.ts`、`developer.ts`；`settings.ts`、`desktopUpdate.ts` 是模块级 ref。

### 4.2 `packages/workbench`、`packages/harness`、`packages/science` 与 `packages/news`

- `@coda/workbench`：exports 只有 `.`（`installWorkbench` 与 `loadHomePage`、`loadWorkbenchPage`、`loadWorkspacePage`、`loadExtensionAssociationsDialog`）与 `./canvasShortcuts`（重导出 `@coda/contracts/canvasShortcuts`）。构建为 IIFE（全局 `codaWorkbench`），输出 `build/workbench/`；`src/` 包含 `home/`（`/work`）、`workspace/panels/{canvas,document}`（`/workbench`）、`collab/`（`/workspace`）与 `host.ts`（`WorkbenchHost`，`workbenchHostVersion = 9`，含系统文件拖放 `onFileDrop`、工作区文件 `importLocal` 与工程「库」接口 `listLibrary` / `renameLibraryItem` / `recordLibraryImports` / `exportLibraryItems`、`isStandaloneWorkApp`、`pendingWorkspaceId`、`startCfDeployGuide`、`registerCollabLeaveGuard`；画布不再内嵌 Harness，已去掉 `embeddedHarness` 与 `harnessAvailable`）。
- `@coda/harness`：exports 只有 `.`（`installHarness`、`loadHarnessPage`、`harnessPage`）。构建为 IIFE（全局 `codaHarness`），输出 `build/harness/`；`src/` 包含三栏工作区 `harnessPage.vue`（设计规范 D70 版式）、`leftRail/harnessLeftRail.vue`、`harnessSearchModal.vue`、`rightInspector/`（检视面：`harnessInspectorPanel`、文件、变更与 Git 差异，`dockActions.vue` 为中栏面板开关）、`rows/`（`agy` 与 `CC` 共用的消息/工具行及输入浮岛 `composerStyle.scss` / `composerExpand.ts`）、`cc/`（中栏远程 Claude Code 内核对话视图）、`gitApi.ts`、`format.ts`、`host.ts`（`HarnessHost`，`harnessHostVersion = 7`，含通用 `remote` 与 `acp` 桥、`pendingPulseTarget`、`pendingNewsDraft` 与工作区文件/确认弹窗能力）、`acp/`（外部 ACP 内核 API、单流状态管理、安全 Markdown、`acpConversation.vue` 会话视图与权限菜单，按本机 `agy` / `dsh` 探测结果开放，含 `dsh` 引导与无模型提示）与 `remote/`（空态右侧栏、远程会话、终端视图与连接对话框，以及 `files/` 远端文件栏、`sync/` 镜像同步界面、`git/` 远端 Git 审阅、`helperCard.vue` 助手同意卡与 `jumpPath.ts` 多跳路径显示；工作区内默认接入三栏右栏远程面）。
- `@coda/news`：exports 只有 `.`（`installNews`、`loadNewsPage`、`loadNewsDrawer`、`newsPage`、`newsDrawer`）。构建为 IIFE（全局 `codaNews`），输出 `build/news/`；`src/` 包含 `page/newsPage.vue`（`/news` 三栏刊物台）、`drawer/newsDrawer.vue`（全局右侧伴随抽屉）、`components/`（`editionView.vue`、`feedCard.vue`、`articleReader.vue`、`commentaryBox.vue`、`agentPulseBar.vue`、`handoffMenu.vue`、`sourceManagerDialog.vue`）、`store.ts`、`api.ts`、`draft.ts` 与 `host.ts`（`NewsHost`，`newsHostVersion = 2`）。
- 签名包链路：发布 `apps/desktop/shell/scripts/{publishRelease,packModule,packWorkbench,packHarness,packScience}.ts` → 契约 `packages/contracts/src/desktop.ts`（`workbenchHostVersion = 9`、`harnessHostVersion = 7`、`scienceHostVersion = 6`）→ 验签 `crates/codaCore/src/update.rs::verifyModule` → 安装与删除 `crates/codaRuntime/src/routes/workbench.rs`（`<data>/{workbench,harness,science}/{current.json,removed,<ver>-<uuid>}`）→ 前端 `lib/{workbenchState,harnessState,scienceState}.ts`、`settings/panels/modules.vue`。

### 4.3 页面与后端的连接方式

| 形态 | 页面来源 | `/api` 由谁处理 |
| --- | --- | --- |
| Tauri 桌面 | `codaCore` 网关的静态页（`assets/web`） | 进程内 `ControlRoutes` / `NativeDispatch` |
| 桌面连接另一台电脑（`remote=1`） | 本机网关 | `RemoteClient` 按所选执行设备转发 |
| Android | `codaRuntime::mobile::gateway` 静态页（APK `assets/payload/web`） | 进程内 `codaRuntime::mobile`（`/api/mobile/*`、`/api/connection/*` 与手机端白名单交给 `ControlRoutes`） |
| 线上 Web | `apps/lite/server` 托管 `build/webWorkbench` | lite 的 `/api/cloud/*`（Coda Cloud 与接力入口），无本地工程 |
| 接力（Web / 手机 → 电脑） | `apps/relay` Worker | 电脑 `RelayAgent` 出站 WebSocket 接收后交本机路由 |
| 局域网设备互联 | 电脑 `LanTls` HTTPS | `NativeLink` 交 `ControlRoutes` |

前端所有请求都是同源相对路径；Web 与桌面的分支在构建期常量 `VITE_CODA_HOST` 与 `main.ts`、`webSession.ts`、`workspaceFiles.ts`、路由守卫。

## 5. 一次 Coda 回合的链路

按模块职责整理，细节以 [`botMode.md`](./botMode.md)、[`corePluginBotArchitecture.md`](./corePluginBotArchitecture.md) 与源码为准。

```mermaid
sequenceDiagram
  participant P as 页面 botChat.vue
  participant D as NativeDispatch
  participant T as Turns / Driver
  participant K as codaKernel（codacli Engine）
  participant M as ModelAuthority → 网关 /v1 或离线供应商
  participant R as BotPolicy（QuickJS reviewToolCall）
  participant I as interactions 授权卡
  participant X as 工具执行者
  P->>D: POST /api/bot
  D->>T: 建回合（会话锁、历史、Profile）
  T->>K: 运行模型循环
  K->>M: 请求模型（令牌由 DesktopAccountAuthority 注入）
  M-->>K: 流式输出 / 工具调用
  K->>R: 审查工具调用
  alt 需要主人授权
    R->>I: 发授权卡
    I-->>P: NDJSON 事件
    P->>I: 允许或拒绝
  end
  R-->>T: TurnApproval 一次性许可
  T->>X: files / shell / PluginRuntime / 执行器 / PageControl
  X-->>K: 工具结果
  T-->>P: NDJSON 事件流直到结束
```

Work 回合（`POST /api/agent`）、临时会话（`/api/singleAgent/*`）、团队子会话、例行任务共用同一套回合、审查与历史。

## 6. 插件与 Agent 生态

### 6.1 `packages/bot`（`@coda/bot`）

宿主无关的人设、提示词、发送者过滤与审查，不读写磁盘。关键位置：`builtinToolPlugins`（`src/index.ts`，内置工具名权威表）、`toolsForSender`（非主人返回空）、`reviewToolCall`。审查顺序：内置插件改动拦截 → `blockedShellCommand` 硬性禁止（`src/shell.ts`）→ 删除确认 → pluginBuilder 能力授权 → `autoTools` / 完全访问放行 → `reviewAuto` 或 `reviewStrict`。权限模式 `auto | ask | full`。没有独立的风险类别枚举，分级靠 `autoTools`、`costTools`、`autoModeTools` 等集合。

桌面不经 Bun 运行它：`crates/codaPluginHost` 的构建脚本 `packages/bot/buildPolicy.rs` 调用 `coda-bundler`（`oxc`）打成 `botPolicy.js` 后 `include_str!` 内嵌，由 QuickJS 执行。

### 6.2 原生内置工具（`crates/codaRuntime/src/builtinTools/*`，完整构建含 19 个原生内置插件，已退役 `packages/tools/*`）

| 插件 ID | 暴露工具 | 前端懒加载组件（`apps/desktop/web/src/components/builtinTools/`） / 实现位置 |
| --- | --- | --- |
| `files`（原 `workspace`，R3a 原生迁移） | read、write、edit、ls、glob、grep、downloadImage | `codaRuntime::builtinTools::files`（含 `migrateLegacyWorkspaceToolToFiles` 启动迁移） |
| [documents](../crates/codaRuntime/src/builtinTools/documents.rs)（`docsSession`） | docInspect、docRead、docRender、docEdit、docCreate、docProposeChanges | [共享编辑器](../packages/docEditors/src/index.ts) |
| `workspace`（Work 协作空间，35 工具） | 唯一目录在 `crates/codaWork/src/toolCatalog.rs`（覆盖空间、文档、知识库/审稿、TODO、调研与 CF 部署等 35 个小驼峰工具） | `codaRuntime::builtinTools::workspace`、`workspace/{cfDeployCard,openWorkspaceCard,workspaceApprovalStack}.vue` |
| `notionImport`（仅 `work` feature） | 只提供设置页启停与本机导入，不向模型或 MCP 注册工具 | `codaRuntime::builtinTools::notionImport` |
| askUser | askUser | `askUser/questionCard.vue` |
| canvas | 18 个画布操作（getCanvas … nodeTools） | `canvas/nodeFocusCard.vue`（共享契约 `@coda/contracts/canvas`） |
| mediaGeneration | generateImage/Video/Audio/Music、listMediaModels、getMediaStatus，加 11 个音乐工具 | — |
| ffmpeg | ffmpeg、ffprobe、transcribeAudio | — |
| webSearch / webFetch | web_search / web_fetch | `webSearch/configPanel.vue` |
| browser | browser（`action: "task"` 交给 `browserAgent.rs` 的轻模型子循环，默认优先 `gemini-4-hydrogen`） | `browser/browserPanel.vue`、`browser/browserSidebarPane.vue`、`browser/browserStatusDock.vue`、`browser/browserClient.ts` |
| skillOperator / pluginBuilder | 同名 | — |
| biliEyes | biliEyes | `biliEyes/loginPanel.vue` |
| qqOfficial | qqOfficial | `qqOfficial/officialCard.vue`、`qqOfficial/connectionPanel.vue` |
| permissionConnector（权限连接器：IM 与例行任务的长期授权、群聊主人身份与待批请求） | permissionConnector（仅 App 页面主人单聊回合可见；propose 逐次确认） | `permissionConnector/{configPanel,grantCard,pendingItem}.vue`；数据与判定 `codaRuntime::permissionConnector` |
| mailbox | mailbox | `mailbox/mailboxPanel.vue` |
| fishPet | fishPet | `fishPet/fishPetCard.vue` |
| harnessRemote（仅 `harness` feature；全局 MCP 令牌不可见，经作用域授权开放给 agy 会话与主人签发的对外 MCP 客户端） | vpsListSessions、vpsHostConnect、vpsTerminalOpen、vpsTerminalTakeover、vpsTerminalSnapshot、vpsTerminalSend、vpsTerminalWait、vpsAgentTranscript、vpsExec、vpsFilesList、vpsFileRead、vpsFilesTransfer、vpsFilesMkdir、vpsFilesDelete、vpsPortsList、vpsPortForward、vpsGitReview、vpsSyncStatus、vpsSyncDetail、vpsSyncHandoff、vpsSyncControl、vpsSyncResolve、vpsWorktreeOpen、vpsWorktreeArchive | `codaRuntime::builtinTools::harnessRemote`（插件外壳；调用方抽象 `RemoteCaller` 在 `harnessRemoteCaller.rs`，工具按 `harnessRemoteTerminal.rs`、`harnessRemoteFiles.rs`、`harnessRemoteSync.rs` 分模块；授权卡在 `harnessRemoteCards.rs`；同步信任门挂钩在 `desktop/syncGate.rs` 与 `approval/syncGate.rs`） |

`<data>/toolsV2/` 专供用户导入或经 `pluginBuilder` 生成的自定义第三方 v2 插件（在 `codaPluginHost` QuickJS 中运行）。节点、扩展、团队仍是 v1 格式。统一规范见 [`developerWhitepaper.md`](./developerWhitepaper.md)。

### 6.3 节点、扩展、团队、技能

| 类别 | 内容 |
| --- | --- |
| 节点（`packages/nodes/*`，9 个，基于 `nodeScaffold` + `nodeShared`） | audioGenerationNode、audioNode、director3dNode、frameAnalysisNode、imageGenerationNode、imageNode、textNode、videoGenerationNode、videoNode |
| 扩展（`packages/ext/*`，5 个，基于 `extScaffold`） | canvasNode、image、md、media、txt（文档页的预览与编辑器） |
| 团队（`packages/teams/*`，基于 `teamScaffold`） | storyboardTeam（director 委派 writer、reviewer） |
| 技能（`packages/skills`） | canvas、episodeWorkflow、memoryImport、workflow |
| 脚手架 | `toolScaffold`（`@coda/tools-scaffold`）、`nodeScaffold`、`extScaffold`、`teamScaffold`（含 A2A） |

### 6.4 其他 Agent 相关包

| 包 | 职责 |
| --- | --- |
| `@coda/host`（`packages/host`） | 插件后端唯一有副作用的入口声明（`.`）与静态导入检查（`./source`）；运行时由 `codaPluginHost` 注入虚拟模块 |
| `@coda/agent-kernel` | C3 v2 内核接口类型（只有 `.d.ts`） |

## 7. 领域与基础包

| 包 | 职责 | 主要使用方 |
| --- | --- | --- |
| `@coda/file` | 文件原语、原子写入、按路径排队（唯一允许直接用 `fs` 的地方） | 几乎所有 TS 应用与包 |
| `@coda/contracts` | 前后端契约：hostApi、kernelEvent、sessionFile、projectManifest、desktop、apiInventory、modelData、harnessRemote、harnessAcp 等 26 个子路径；生成 `codaContracts` | desktop/web、desktop/shell、packages/bot |
| `@coda/server-kit` | 路由生成、响应、校验、限流、网络、i18n | `apps/lite/server` 及独立云端服务 |
| `@coda/identity` | 通用会话、Express Cookie 鉴权、浏览器客户端与 OIDC 客户端工具 | `apps/lite/server`、前端 |
| `@coda/providers` | 模型协议与媒体兼容层 `src/compat/`；视频渠道登记 `videoChannels/index.ts` 的 `registrations`（flow2api、video-botcf01、video-03 三个渠道） | 各后端、media、musicServer |
| `@coda/media` | 媒体生成类型、校验、编排、轮询 | 前后端、节点 |
| `@coda/music` / `@coda/music-server` | 共用操作定义与音乐档案（`src/catalog.ts`）/ 服务端目录、伙伴、网易云与 B 站提取 | 前后端 / lite |
| `@coda/ffmpeg`、`@coda/asr` | ffmpeg 命令工厂与浏览器桥；浏览器语音识别 | 节点、工具、后端 |
| `@coda/i18n`、`@coda/model-icons` | 多语言（词条也内嵌进 Rust）；模型图标组件 | 前端为主 |

## 8. 云端与边缘服务

本仓库内的云端与边缘应用如下（在线身份认证 `auth.codabot.app` 与模型网关 `gateway.codabot.app` 作为外部 HTTP / OIDC 服务接入）：

| 应用 | 运行时与入口 | 规模 | 存储 | 部署 |
| --- | --- | --- | --- | --- |
| `apps/lite/server`（`@coda/lite-server`） | Bun + Express，端口 3000 | 30 个路由文件 | SQLite `state.sqlite`、R2（Coda Cloud 生成产物） | `web.codabot.app`（仅 Coda Cloud 与接力入口） |
| `apps/relay` | Cloudflare Worker `coda-relay` | 4 个源文件（含流空闲/最大存活超时护栏与 Observability） | Durable Object `RelayAccount`（按账号用户分实例，WebSocket 休眠） | `relay.codabot.app` |
| `apps/site`（`@coda/site`） | Worker `coda-site` | 静态资源 + 语言分流、`/api/latest`（Cache API 60s 边缘缓存）、`/download/*` | R2 `coda-updates`（只读） | `codabot.app` / `www.codabot.app` |
| `apps/feedback` / `apps/telemetry` | Worker `coda-feedback` / `coda-telemetry` | 反馈容错定时同步与限流保护 / 统计覆盖索引与每小时预汇总快照（均启用 Observability 与 `limits.cpu_ms`） | APAC D1（开启 Read Replication） | `feedback.codabot.app` / `telemetry.codabot.app` |
| `apps/workspace` | 用户自建 Cloudflare Worker 模板 | 18 个源文件（零 `@coda/*` 依赖） | D1 + 可选 R2 | 用户自部署 `*.workers.dev` / 自定义域名（`docs/workspaceMcpGuide.md`）；托管实例 `coda-workspace`（`work.codabot.app`）因 Coda Web 暂停开发已停止并删除（底层 D1/R2 数据保留） |
| `apps/news` | Cloudflare Worker `coda-news` | 公开只读聚合 + Cloudflare Workflows（`NewsIngestWorkflow`）+ 30m Cron + 早晚报编排（零 `@coda/*` 依赖，启用 Observability） | APAC D1 `coda-news-apac`（开启 Read Replication + `withSession`）+ Cache API | `news.codabot.app`（已部署上线） |

```mermaid
flowchart LR
  lite["lite"] -->|OIDC BFF / 权益 / 接力地址| sso["在线身份服务"]
  lite -->|/v1| gw["在线模型网关"]
  lite -->|设备与开关| relay["relay"]
  relay -->|jwks · auth/me| sso
  relay -->|票据续签| lite
  fb["feedback"] --> gh["GitHub issue"]
```

生产部署与蓝绿流程见维护者私有运维文档。服务端部署没有 CI workflow。

## 9. 构建、发布与 CI

| 命令 | 作用 |
| --- | --- |
| `bun run dev`（= `dev:desktop` = `dev:server`） | Tauri 开发窗口，Rust 宿主 `cargo run` + Vite |
| `bun run dev:plugins` | 构建节点、扩展与团队 |
| `bun run build` / `build:desktop` | 组装当前平台 Tauri 应用（macOS 另出 DMG） |
| `bun run package` / `package:desktop` | `scripts/release.ts --packageOnly` 生成安装包 |
| `bun run typecheck` | 所有 `@coda/*` 包类型检查 |
| `dev:liteServer`、`dev:webWorkbench` 等 | 线上轻量服务端与 Web 模式开发入口 |

`apps/desktop/shell/scripts/`：`dev.ts`、`build.ts`、`stage.ts`、`packageTauri.ts`/`packageLinux.ts`/`packageWindows.ts`、`release.ts`、`selfBuild.ts`（自构建链路：macOS 与 Android 在维护者本机，Windows 在 Windows 构建机，Linux 在 Linux 构建机；Android 默认跳过，`CODA_SELF_BUILD_ANDROID=1` 才构建；模块包与远端助手与平台构建并行提前打好）、`remoteJob.ts`（Windows / Linux 远端后台构建作业：发起机断网不影响构建，重跑接上同一作业，产物按清单断点续传并核对 SHA-256）、`publishRelease.ts`（唯一发布脚本）、`releaseNotes.ts`（中英文发布说明与补写）、`smokeLaunch.ts`/`linuxSmoke.sh`（发布前启动检查）、`desktopConfig.ts`、`packModule.ts` 与 `packWorkbench.ts`/`packHarness.ts`/`packScience.ts`（模块签名包）、`packCli.ts`/`cliRelease.ts`（Harness CLI 归档与 npm 包；内核提交未变时复用线上已签名归档）、`packHarnessAgent.ts`（Harness 远端助手 musl 静态构建与签名，构建机须装两个 musl rustup 目标）、签名与版本脚本。

CI（`.github/workflows/`）：仅保留 `pr.yml`（校验开向 `main` 的 PR 来自本仓库 `dev`，仓库零机密）；多平台构建、签名公证、启动检查与发布统一由维护者自部署链路执行。

更新链路：R2 主源 `dl.codabot.app/desktop`，Coda Bot 各平台只读写 `stable-<平台>-<架构>-tauri-*`（独立 App 为 `stable-<product>-<平台>-<架构>-tauri-*`）；`workbench-<版本>.*`、`harness-<版本>.*`、`science-<版本>.*` 与 `cli-<CLI版本>.sig.json` 与平台无关；更新布局 2 起不含 Bun，跨布局需手动重装一次。

## 10. 构建期跨语言内嵌

客户端 crate 的 `build.rs` 已通过 `crates/codaBundler`（`oxc`）清除 `bun` 调用，纯 Rust 离线可编译；改下列源码或静态 JSON 会改变 Rust 产物：

| 源位置 | 进入 Rust 的方式 |
| --- | --- |
| `packages/bot`（7 个白名单源文件 + `policyAdapter.js`） | `buildPolicy.rs` + `coda-bundler` → `botPolicy.js`，`codaPluginHost/src/policy` 内嵌 |
| `packages/bot/data/botCards.json` | `codaRuntime/build.rs` → `OUT_DIR/botCards.json` |
| `crates/codaRuntime/data/canvasOperations.json` | `codaRuntime/build.rs` → `OUT_DIR/canvasOperations.json` |
| `crates/codaRuntime/data/mediaSchemas.json` | `codaRuntime/build.rs` → `OUT_DIR/mediaSchemas.json` |
| `packages/contracts/data/models.json`、`packages/bot/data/workPrompt.json` | `codaRuntime/build.rs` → `OUT_DIR/{models,workPrompt}.json` |
| `packages/bot/data/appOperations.json` | `codaRuntime/build.rs` → `OUT_DIR/appOperations.json` |
| `packages/contracts/src/{projectManifest,nodeMenu}.ts`、`apps/desktop/web/src/lib/browserCapabilities.ts` | `codaRuntime/build.rs` + `coda-bundler` → `OUT_DIR/{manifest,nodeMenu,browserProbe}.js` |
| `packages/contracts` | `exportContracts.ts` → `crates/codaContracts/src/generated.rs` |
| `packages/i18n` 词条 | `include_str!` 进 `codaRuntime/src/request/locale.rs` |
| `crates/codaRuntime/assets/petSprites.json` | `include_str!` 进 `codaRuntime/src/plugins/services/companion.rs` |
| `packages/contracts/src/hostApi.ts`、`packages/ffmpeg` 白名单 | 手工镜像到 `codaHost/src/{service,ffmpeg}.rs`，改一边要同步另一边 |

## 11. 进度与遗留

| 项 | 状态 |
| --- | --- |
| 客户端去 Bun | 安装包运行时已零 Bun；客户端构建发版脚本仍由 Bun 运行（R4–R5 未开工）；Android 卡牌舞台 MVP 本机真机验收已过，线上主力机自动接力待联机验收，发布构建默认跳过；Windows / Linux 正式打包验收待安排 |
| 产品系列路线 | 各阶段状态见 [`productFamily.md`](./productFamily.md) 第 7 节；独立 App 发布与首次 npm 发布须经用户同意后开始 |
| Harness | 远程 VPS 侧边栏、远程工具包、远程联调、远程终端会话视图、会话指令、对话回退与分支、外部 ACP 内核 `agy` 与本机 `dsh`（DS1–DS3）均已合入并默认开放；双平台实机复验与 `dsh` 的 DS4 验收待做 |
| 设计规范 v3.0「辉光」 | W1–W4 代码层已完成，待实机浅深双模式验收（[`designSystem.md`](./designSystem.md) §17–§18） |
| 后续分期 / 未创建 | `crates/codaTask`（R4–R5）未创建；各已合入立项的后续阶段待推进：宿主机桌面远控 RD1c（键鼠/无人值守）与 RD2a（自建 TURN）已合入 `dev`，Windows 跨网/多缩放实机验收待补齐、RD2c（官方有限中转）待 §11 B10 拍板后开工、Coda News N2（签名包/工具组）、远程终端视图 TV6（Codex）、分叉子代理 F2–F3、会话目标 G3 |
| 发版前待办 | 最新安装版手测结论与正式发版流程（维护者私有运维文档） |
