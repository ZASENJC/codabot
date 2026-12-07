# 内置工具全量原生 Rust 化与客户端构建链去 Bun 立项设计

> 状态（2026-12-07）：R1–R3 已完成落地（2026-12-02，15 个内置工具全量原生 Rust 化、9 个 `.vue` 组件按需懒加载及 `packages/tools/*` / `build/toolsV2` 退役删除已完成；之后新增协作空间 `workspace` 与仅 `harness` feature 的 `harnessRemote`，现共 17 个原生内置工具组、11 个 `.vue` 卡片与面板）。R4–R5 尚未开工：`crates/codaTask` 未创建，`apps/desktop/{shell,mobile}/scripts/` 仍由 Bun 运行。2026-12-08 起在立项分支 `plan/devLab` 补充**多实例与多端联调编排 `cargo xtask lab`**（`R-D6`、§4.4，规划中）与前置安全加固 P0（`R-D7`，已实现待验证）；维护者 2026-12-08 确认：P0 先做、`apps/relay` 加开发期开关 `RELAY_LAB`、L1 使用维护者提供的专用测试账号。R4 拆为 R4a（`dev` 与 `lab` 骨架）/ R4b（打包发布）/ R4c（封闭本地联调栈），见 §5。
> 权威边界：全仓通用红线服从 [`AGENTS.md`](../AGENTS.md)，现行客户端单 Rust 宿主、C1–C4 契约与插件体系服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)。本文档是**内置工具全量迁入原生 Rust、内置工具 `.vue` 视图按需懒加载及客户端编译/构建/打包/发布全链路去 Bun 化**的唯一立项与实施设计文档；每合入一批，须实时同步更新 [`AGENTS.md`](../AGENTS.md)、[`docs/developerWhitepaper.md`](./developerWhitepaper.md) 及相关目录 `readme.md`。

---

## 1. 立项背景与已定决策

### 1.1 立项时现状与痛点

N0–N5 已将桌面端（Tauri 2）与 Android 移动端的**安装包运行时**收敛为进程内单 Rust 宿主，移除了随包携带的 `bun` / `libbun.so` 与 `sidecar.js`。但客户端侧仍遗留两层历史包袱：

1. **15 个内置工具仍以 TS + QuickJS 胶水形态维护（`packages/tools/*`）**：
   - 底层重活（工作区文件锁、FFmpeg 子进程、ASR 转写、CDP 浏览器控制、媒体异步任务引擎、QQ 官方机器人 WebSocket 长连接、邮箱后台收发、桌面伴侣窗、插件 `oxc` 编译与技能管理）均已在 `crates/codaRuntime` 原生实现；`packages/tools/*/src/v2.ts`（约 5,630 行）仅剩薄参数校验与字符串拼装，却每次调用都要跨越 Rust ↔ QuickJS JSON 序列化边界，并要求在构建期先用 `Bun.build` 产出 15 个 `.tool.js` 随包同步至 `<data>/toolsV2`。
   - 其中 8 个内置工具附带的 9 个 `.vue` 组件（除 `askUser`、`browser` 已局部接入动态 `import()` 外）仍走 Vite UMD 单独打包、拼入 `.tool.js` 注释头、再经 `/api/tools/renderers` + `<script src="/api/tools/client?...">` 动态注入的迂回链路。
2. **客户端编译、打包、签名与发布工具链仍强绑本机 Bun**：
   - **Rust 编译期外调 Bun**：`crates/codaRuntime/build.rs`（7 处）与 `packages/bot/buildPolicy.rs`（1 处）在 `cargo build` 时调用 `Command::new("bun")` 导出 JSON Schema、静态元数据及打包内嵌脚本，导致纯 Rust 环境无法直接执行 `cargo check` / `cargo clippy` / `cargo build`。
   - **发版与签名逻辑双份维护**：`apps/desktop/{shell,mobile}/scripts/*.ts`（29 个脚本，约 4,780 行）依赖 `import { $ } from "bun"`、`Bun.TOML`、`Bun.zstdDecompressSync`、`Bun.semver` 与 `@coda/file/bun`，且其中的更新归档 tar 扫描、SHA-256、`layoutVersion` 必需文件核对与 Ed25519 签名逻辑同 `crates/codaCore/src/{update,updateLayout}.rs` 重复维护两份。
   - **Linux 构建镜像强绑 `oven/bun`**：自构建使用的 `linuxContainer.dockerfile` 基于 `oven/bun` 容器（原 GitHub Actions 托管构建工作流已移除）。

### 1.2 核心立项决策（2026-12-02 拍板）

| 编号 | 议题 | 决定 | 落实章节 |
| --- | --- | --- | --- |
| R-D1 | 15 个内置工具后端归宿 | **全量重构成原生 Rust**。将 `packages/tools/*` 全部 15 个内置工具的参数校验、执行逻辑、系统提示词片段（`prompt`）、配置表单规则（`configRules`）及管理动作迁入 `crates/codaRuntime` 原生内置工具模块；退役并删除 `packages/tools/*` 全部 15 个子包与 `build/toolsV2` 随包内置 `.tool.js` 构建 | §2 |
| R-D2 | 内置工具前端 `.vue` 卡片与面板归宿 | **迁入 `apps/desktop/web` 按需懒加载**。8 个带界面的内置工具共 9 个 `.vue` 组件统一收口至 `apps/desktop/web/src/components/builtinTools/`，经动态 `import()` / `defineAsyncComponent` 按需懒加载；画布共享类型与 Schema 收口至 `@coda/contracts` | §3 |
| R-D3 | 第三方自定义插件沙箱边界 | **保留自定义 v2 插件沙箱，升级用户数据无缝兼容**。`codaPluginHost`（QuickJS）、`codaHost`（C1 门禁）、`compiler.rs`（`oxc` 子进程编译器）及 `/api/tools/{renderers,client}` 完整保留，专供用户导入或经原生 `pluginBuilder` 生成的**自定义第三方工具插件**；原生内置工具完整保留启停（`.disabled`）、卸载（`.removed`）、配置持久化与系统钥匙串凭据，老用户升级零配置丢失 | §2.2、§2.3、§3.2 |
| R-D4 | Rust 编译期（`build.rs`）去 Bun | **`cargo build` 零外部 JS 运行时依赖**。提取基于 `oxc` 的纯 Rust 构建期打包库 `crates/codaBundler`，在进程内直接转译打包 `botPolicy.js`、`manifest.js`、`nodeMenu.js`、`browserProbe.js`；纯静态资料改为 Rust/TS 共读的静态 `.json` 真相源；彻底清除所有 `build.rs` 中的 `Command::new("bun")` | §4.1 |
| R-D5 | 客户端构建、打包与发布链去 Bun | **全面切换至纯 Rust `crates/codaTask`（`cargo xtask`）+ 标准前端 Vite 链路**。用 `cargo xtask` 替代全部 `apps/desktop/{shell,mobile}/scripts/*.ts`、WASM/团队打包脚本及契约校验脚本，直接复用 `coda-core` 更新布局与签名实现；前端构建与 Linux 构建容器移除 `bun`、`oven/bun`、`@coda/file/bun` 与 `@types/bun`（云端 `apps/lite` 与本地更新服务 `apps/desktop/updateServer` 的 Bun 运行时保持独立不动） | §4.2、§4.3 |
| R-D6 | 多实例与多端联调（规划中，2026-12-08 提出） | **`crates/codaTask` 新增 `cargo xtask lab` 子命令组**，一键拉起多个 debug 桌面实例与本地服务、自动隔离、进程组整树回收，并执行预设联调场景。分三层：L0 单宿主多客户端（不登录）、L1 真实云链路（生产 SSO / relay / Web + 维护者提供的专用测试账号）、L2 封闭本地栈（本地假身份服务 `devIdp` + `wrangler dev` 本地运行真实 `apps/relay`）。**不采用**直接注入 `RequestSource::Relay` 的「本地信令回环桩」：它绕过被测鉴权链路，且有误入发布版的风险。`lab` 只存在于开发工具 crate，`coda-desktop` 不依赖、安装包不含 | §4.4 |
| R-D7 | 非生产判定与运行时服务地址覆盖加固（P0，维护者 2026-12-08 确认，已在 `plan/devLab` 实现） | `oidcAuthority::isNonProduction()` 现只看运行时 `NODE_ENV`，发布版进程不设该变量，导致发布版也放行回环 `http` 的 SSO 地址；改为与 `routes/connection/store.rs` 一致的 `cfg!(debug_assertions) && NODE_ENV != "production"`，发布版的运行时 `CODA_DESKTOP_*_ORIGIN` 覆盖只接受公网 `https` 根地址。L2 因此只能在 debug 构建运行 | §4.4.2 |

---

## 2. 15 个内置工具全量原生 Rust 化设计

### 2.1 全量迁移账本（`packages/tools/*` → `crates/codaRuntime/src/builtinTools/`）

| 原插件名 (`id`) | 原 `v2.ts` 行数 | 暴露的 Agent 工具名 | 直接复用的既有 Rust 原生能力 | 配置项 / 钥匙串凭据 / 特殊动作 | 目标原生模块 |
| --- | ---: | --- | --- | --- | --- |
| `workspace`（R3a 改名 **`files`**） | 637 | `read`、`write`、`edit`、`ls`、`glob`、`grep`、`downloadImage` | `ScopedFiles`、`Leases`、`WriteQueue`、受 SSRF 保护的公网 HTTPS 下载器 | `readOnly`（只读开关）；R3a 一次性迁移旧 `workspace` 磁盘状态与 `bots.json` 绑定 | `builtinTools/files.rs` |
| `ffmpeg` | 382 | `ffprobe`、`ffmpeg` | `executors::NativeFfmpegBridge`、`NativeAsrBridge`、`ScopedFiles` | 无配置项；严格复用宿主参数与滤镜白名单 | `builtinTools/ffmpeg.rs` |
| `mediaGeneration` | 380 | `listMediaModels`、`generateImage`、`generateVideo`、`generateAudio`、`musicGenerate`、`musicTask`、`musicConnection`、`musicSourceCreate`、`musicBilibiliResolve`、`musicBilibiliExtract` | `MediaTaskEngine`（原 `MediaTasks` 15 个动作） | `allowImage`、`allowVideo`、`allowAudio` | `builtinTools/mediaGeneration.rs` |
| `pluginBuilder` | 157 | `pluginBuilder` | `plugins::services::builder`、`plugins::compiler`（`oxc`）、`plugins::installer`、`SkillService` | `allowInstall`；生成的自定义插件仍输出为 `.tool.js` 装入 `<data>/toolsV2` | `builtinTools/pluginBuilder.rs` |
| `assetOperator` | 111 | `assetOperator` | `NativeServices` 全局素材库服务与工作区复制原语 | `readOnly` | `builtinTools/assetOperator.rs` |
| `webFetch` | 106 | `web_fetch` | 原生受限出站 HTTP 客户端（禁重定向、禁私网/回环/元数据、编码解码） | `timeoutMs`、`maxChars` | `builtinTools/webFetch.rs` |
| `skillOperator` | 74 | `skillOperator` | `plugins::services::SkillService` | `allowRead`、`allowCreate`、`allowUpdate` | `builtinTools/skillOperator.rs` |
| `qqOfficial` | 797 | `qqOfficial` | `plugins::background::qqOfficial`、`Vault`（`secretStore`）、`openPluginKv`、模型目录服务 | 11 项配置（`appSecret` 存钥匙串）；支持设置面板扫码授权与连接测试 `action` | `builtinTools/qqOfficial.rs` |
| `fishPet` | 734 | `fishPet` | `CompanionActionHandler`、`OverlayWindows`、`petSprites.json` | `petName`、`appetiteRate`、`autoOverlay`、`overlayPort` | `builtinTools/fishPet.rs` |
| `biliEyes` | 581 | `biliEyes` | 受限 HTTPS 客户端（固定 B 站域名白名单）、`Vault`（Cookie 密封）、`openPluginKv`、`NativeFfmpegBridge`（抽帧） | `sessdata`（存钥匙串）、`userAgent`、`defaultCount`、`maxDanmaku`；支持设置面板扫码登录 `action` | `builtinTools/biliEyes.rs` |
| `mailbox` | 440 | `mailbox` | `plugins::background::mailbox`、`LoopbackRouteManager`（OAuth 回调）、`PageInteractions`、`Vault`、`openPluginKv` | OAuth 令牌存钥匙串；支持设置面板连接/断开 Outlook 与 Gmail `action` | `builtinTools/mailbox.rs` |
| `webSearch` | 424 | `web_search` | 原生搜索服务（DuckDuckGo / DeepSeek / Tavily，禁重定向与私网 SSRF）与 `Vault` | `provider`、`apiKey`、`tavilyBaseUrl`、`tavilyApiKey`（敏感项存钥匙串）、`defaultDepth`、`defaultExcludeDomains`、`maxResults`、`timeoutMs`；支持面板连通性测试 `action` | `builtinTools/webSearch.rs` |
| `canvas` | 351 | `getCanvas`、`findCanvasNodes`、`getCanvasNodes`、`getCanvasEdges`、`getNodeTools`、`addCanvas`、`switchCanvas`、`renameCanvas`、`addNode`、`deleteNodes`、`moveNodes`、`renameNodes`、`nodeTools`、`connectNodes`、`deleteEdges`、`selectNodes`、`arrangeCanvas`、`fitCanvas` | `PageInteractions` 画布桥接与内置 JSON Schema 校验 | 无配置项 | `builtinTools/canvas.rs` |
| `browser` | 260 | `browser` | `executors::NativeBrowserBridge`（CDP 操控本机独立 Chrome/Edge、DNS 预检与 SSRF 拦截） | `executablePath`、`allowPrivateNetwork` | `builtinTools/browser.rs` |
| `askUser` | 196 | `askUser` | `PageInteractions` 提问通道（1800s 等待期限、跳过/取消区分） | 无配置项 | `builtinTools/askUser.rs` |

上表是 R3 迁移时的账本；现行工具组与导出的工具名以 `packages/bot/src/index.ts` 的 `builtinToolPlugins` 为准（如 `mediaGeneration` 的音乐工具已改为 `generateMusic`、`getMusicStatus` 等，`ffmpeg` 增加 `transcribeAudio`）。

### 2.2 统一原生内置工具抽象与权限红线

在 `crates/codaRuntime/src/builtinTools/mod.rs` 定义统一接口 `BuiltinToolPlugin`：

- **声明与配置层**：每个内置工具声明 `id`、`displayName`、`description`、`version`、`prompt`、`configRules`、`hasConfigComponent`、`renderedTools`，并实现纯 Rust 的 `validateConfig(&Map<String, Value>) -> Result<Map<String, Value>>`。
- **一处实现，多处对接**：`BuiltinToolRegistry` 按当前会话上下文（`TrustedContext`：工作区、租约 `leaseClient`、`isOwner`、`restricted`、`mobile`、插件启用状态与当前配置快照）直接产出 `Registration` 与 `ApprovedExecutor`，同时接入：
  1. Coda Bot 对话回合（`/api/bot`）与例行任务（`routine`）；
  2. Work / Harness / Science 对话回合与临时会话（`/api/agent/*`、`/api/singleAgent/*`）；
  3. 对外 `/mcp`（`McpHost` / `NativeMcpSource` 与 stdio MCP）。
- **权限与安全边界零放宽**：
  - 每次工具调用仍必须先经 `packages/bot` 的 `reviewToolCall()`（`PolicyWorker`）审查并消费一次性 `ApprovedCall`，**绝不因后端从 QuickJS 迁入原生 Rust 而跳过审查、意图复核、参数脱敏或工作区边界检查**。
  - 原 C1 门禁承担的物理隔离约束（如 `webFetch`/`biliEyes`/`webSearch` 的出站域名白名单与禁私网重定向、`files`（原 `workspace`）/`ffmpeg` 的受保护目录写守卫与 `WriteQueue` 锁、单次调用挂钟超时与 `CancellationToken` 取消传播）在各原生工具执行器内复用同一套 `codaCore` / `codaRuntime` 原语强制执行。

### 2.3 管理面与老用户磁盘状态 100% 兼容

内置工具迁入原生 Rust 后，在「设置 → 插件 → 工具」中依然作为可管理条目呈现，与自定义第三方 v2 插件合并展示，磁盘路径保持原样不变：

- **启停与卸载标记**：继续读写 `<data>/tools/<id>.disabled` 与 `<data>/tools/<id>.removed`（主人可在设置页停用、卸载与重新安装恢复内置工具；Agent 发起的 `pluginBuilder` 与 `appOperation` 仍硬性禁止修改、覆盖或卸载任何内置工具）。
- **配置文件与钥匙串凭据**：非敏感配置继续存于 `<data>/toolData/<id>/config.json`（经 `WriteQueue` 原子写），敏感字段（`biliEyes` Cookie、`qqOfficial` `appSecret`、`webSearch` API Key、`mailbox` OAuth 令牌）继续沿用原钥匙串键空间存取，KV 状态继续读写 `<data>/toolData/<id>/kv.json`。
- **移除冗余随包同步**：删除启动时将 15 个内置 `.tool.js` 复制同步到 `<data>/toolsV2` 的逻辑；启动迁移步骤自动清理 `<data>/toolsV2` 中与 15 个内置 ID 同名（含历史名 `workspace.tool.js`）且哈希匹配历史内置版本的遗留 `.tool.js` 文件（若检测到用户曾手工放入非官方哈希文件则保留备份并拒绝遮蔽内置保留名）。
- **R3a `workspace` → `files` 改名与一次性迁移**：
  - 将原内置文件工具 ID `"workspace"` 正式更名为 **`"files"`**（对应 `builtinTools/files.rs`），把 `"workspace"` 标识完整腾给 Coda for Work 新立项的团队协作空间（`/workspace`、`apps/workspace`、`builtinTools/workspace/` 及 `"workspace"` 折叠工具组）。
  - 宿主代码同步替换：更新 `packages/bot/src/index.ts`（`coreBotToolPlugins`、`builtinToolPlugins`）与 `crates/codaRuntime/src/`（`tools.rs`、`plugins/{installer,executor,mod}.rs`、`desktop/catalog*.rs`、`registry/{mcpSource,collab/manage}.rs`）中的插件 ID `"workspace"` → `"files"`；**以下非插件 ID 语义保持不变**：C1 `FileRoot::Workspace`（`{ root: "workspace", relative }`）、会话头 `"workspace": cwd`、Skill 作用域 `"workspace"` 与前端 `useWorkspaceStore`。
  - 老用户磁盘一次性幂等迁移（**强顺序守卫**：必须在挂载新 `"workspace"` 协作空间工具之前执行，通过迁移标记防重跑并校验旧 `config.json` 含 `readOnly` 特征，杜绝与新协作空间串台）：启动时将 `<data>/toolData/workspace/` 原子迁至 `<data>/toolData/files/`、将 `<data>/tools/workspace.{disabled,removed}` 迁至 `<data>/tools/files.{disabled,removed}`、清理历史内置 `<data>/toolsV2/workspace.tool.js`，并经 `WriteQueue` 原子更新 `~/.coda/bots.json` 中各 Bot `plugins[]` 内的 `"workspace"` → `"files"`。

---

## 3. 内置工具前端 `.vue` 卡片与配置面板按需懒加载设计

### 3.1 9 个 `.vue` 组件收口清单

全部迁入 `apps/desktop/web/src/components/builtinTools/`（严格遵守小驼峰文件与目录命名规范，`.vue` 区块顺序固定为 `<template>` → `<script>` → `<style>`）：

| 原位置 | 目标位置（`apps/desktop/web/src/components/builtinTools/`） | 挂载入口 | 触发懒加载时机 |
| --- | --- | --- | --- |
| `packages/tools/askUser/src/questionCard.vue` | `askUser/questionCard.vue` | `toolMessage.vue` | 消息流出现 `askUser` 工具调用或待答提问卡时 |
| `packages/tools/browser/src/browserPanel.vue`（含 `client.ts` 辅助判断） | `browser/browserPanel.vue`、`browser/browserClient.ts` | `conversation/messageList.vue` | 消息流出现 `browser` 工具调用时 |
| `packages/tools/canvas/src/nodeFocusCard.vue` | `canvas/nodeFocusCard.vue` | `toolMessage.vue` | 消息流出现 `addNode` / `moveNodes` / `nodeTools` 等 9 个画布动作卡片时 |
| `packages/tools/fishPet/src/fishPetCard.vue` | `fishPet/fishPetCard.vue` | `toolMessage.vue` | 消息流出现 `fishPet` 工具调用时 |
| `packages/tools/qqOfficial/src/officialCard.vue` | `qqOfficial/officialCard.vue` | `toolMessage.vue` | 消息流出现 `qqOfficial` 工具调用时 |
| `packages/tools/biliEyes/src/loginPanel.vue` | `biliEyes/loginPanel.vue` | `pluginConfigForm.vue` | 用户在设置页打开「B 站冲浪」配置面板时 |
| `packages/tools/mailbox/src/mailboxPanel.vue` | `mailbox/mailboxPanel.vue` | `pluginConfigForm.vue` | 用户在设置页打开「邮箱」配置面板时 |
| `packages/tools/qqOfficial/src/connectionPanel.vue` | `qqOfficial/connectionPanel.vue` | `pluginConfigForm.vue` | 用户在设置页打开「QQ 官方机器人」配置面板时 |
| `packages/tools/webSearch/src/configPanel.vue` | `webSearch/configPanel.vue` | `pluginConfigForm.vue` | 用户在设置页打开「联网搜索」配置面板时 |

### 3.2 按需懒加载注册表与第三方插件回退链路

1. **内置懒加载注册表（`apps/desktop/web/src/components/builtinTools/registry.ts`）**：
   - 提供 `loadBuiltinToolComponent(toolName: string): Promise<Component | undefined>` 与 `loadBuiltinToolConfigComponent(pluginName: string): Promise<Component | undefined>`。
   - 每个分支均使用静态字面量 `() => import("./...")`，由 Vite 在构建期自动切分为独立异步 chunk（含各自局部样式），**不进入首屏同步 bundle**，且直接与宿主共用同一份 Vue 3、Element Plus、设计 Token（`@coda/tokens`）及 `vue-tsc` 类型检查，彻底省去 UMD 全局变量桥接。
2. **自定义第三方插件渲染回退保留**：
   - `toolMessage.vue` 与 `pluginConfigForm.vue` 先查 `builtinTools/registry.ts`；命中时直接返回异步组件，零 `/api/tools/renderers` 网络请求。
   - 仅当工具不属于内置表时，才懒加载 `@coda/tools-scaffold/client` 查询 `/api/tools/renderers` 并按需加载用户自装第三方 v2 插件的客户端脚本。
3. **跨包类型与子包清理**：
   - 将原 `@coda/tool-canvas/runtime` 中供 `packages/workbench` 与 `apps/desktop/web` 共用的 `CanvasContext`、`CanvasToolCall`、`canvasOperations`、`canvasSchemas` 迁入 `@coda/contracts/canvas`。
   - 移除 `apps/desktop/web/package.json` 与 `packages/workbench/package.json` 对 `@coda/tool-*` 的依赖，删除 `packages/tools/` 目录下全部 15 个工具包并更新根 `package.json` 的 `workspaces`。

---

## 4. 客户端编译、构建、打包与发布全链路去 Bun 化设计

```mermaid
flowchart LR
  subgraph before["改造前（编译机强依赖 Bun）"]
    b1["cargo build<br/>build.rs 8 处调 Command::new('bun')"]
    b2["build:tools<br/>Bun.build 打包 15 个内置 v2 插件"]
    b3["apps/desktop/*/scripts/*.ts<br/>29 个 Bun $ / zstd / semver 脚本"]
    b4["自构建 Linux 容器<br/>FROM oven/bun"]
  end

  subgraph after["改造后（客户端构建链 100% 去 Bun）"]
    a1["cargo build（纯 Rust 离线可编）<br/>codaBundler(oxc) + 静态 JSON 真相源"]
    a2["crates/codaRuntime::builtinTools<br/>内置工具原生编译 + 前端 .vue Vite 懒加载"]
    a3["crates/codaTask（cargo xtask）<br/>复用 codaCore 签名/布局/tar/zstd/semver"]
    a4["自构建 Linux 容器<br/>Rust 工具链 + 标准 Node LTS（仅跑 Vite）"]
  end

  before ==> after
```

### 4.1 消除 Rust 编译期 `build.rs` 对 Bun 的全部调用

新建纯 Rust 构建期辅助 crate `crates/codaBundler`（Cargo 包名 `coda-bundler`），基于仓库已有的 `oxc`（`oxc_parser`、`oxc_semantic`、`oxc_transformer`、`oxc_codegen`）封装去类型转译与受限多文件 ESM 打包，同时供 `build-dependencies` 与运行时 `codaRuntime::plugins::compiler` 复用。

原 8 处 `Command::new("bun")` 逐项清零方案：

| 原调用位置 | 原构建产物 | 去 Bun 改造方式 |
| --- | --- | --- |
| `packages/bot/buildPolicy.rs`（`coda-plugin-host`） | `botPolicy.js` | `build.rs` 直接调用 `coda-bundler` 将 `packages/bot/src/*.ts`（6 个零外部依赖白名单文件）加 `policyAdapter.js` 在内存转译打包为单文件 ESM |
| `crates/codaRuntime/build.rs` #1 | `models.json` | 将 `packages/contracts/src/modelData.ts` 的纯数据表提取为 `packages/contracts/data/models.json`，TS 侧 `import` 该 JSON，Rust 侧直接 `include_str!` 读取 |
| `crates/codaRuntime/build.rs` #2 | `workPrompt.json` | 将默认 Work 系统提示词提取为 `packages/bot/data/workPrompt.md`（或 `.json`），TS 与 Rust 双端直接读取同一份静态文件 |
| `crates/codaRuntime/build.rs` #3 | `botCards.json` | 将预设角色卡、开场白模板、头像 ID 列表与专属插件表收敛至 `packages/bot/data/botCards.json`，TS 与 Rust 双端共读 |
| `crates/codaRuntime/build.rs` #4 | `canvasOperations.json` | 随 `canvas` 工具迁入原生 Rust 及 `@coda/contracts/canvas` JSON 定义共读，移除构建期 Zod 动态导出 |
| `crates/codaRuntime/build.rs` #5 | `mediaSchemas.json` | 随 `mediaGeneration` 工具迁入 `crates/codaRuntime/src/builtinTools/mediaGeneration.rs` 原生 Schema，直接删除该构建步骤 |
| `crates/codaRuntime/build.rs` #6 | `appOperations.json` | 将 `appOperations` 声明与 Draft-07 参数 Schema 收敛为静态 `packages/bot/data/appOperations.json`（或 Rust 原生表），双端共读并在 `xtask` 校验中核对路由一致性 |
| `crates/codaRuntime/build.rs` #7–#8 | `manifest.js`、`nodeMenu.js`、`browserProbe.js` | `build.rs` 直接调用 `coda-bundler`（`oxc`）对 `projectManifest.ts`、`nodeMenu.ts`、`browserCapabilities.ts` 去类型并生成内嵌脚本 |

完成后，**在未安装 Bun 甚至未安装 Node/`node_modules` 的纯 Rust 环境中，`cargo check --workspace`、`cargo clippy --workspace` 与 `cargo build -p coda-runtime` 均可直接一次通过**。

### 4.2 新建纯 Rust 构建与发版编排器 `crates/codaTask`（`cargo xtask`）

在根 Cargo workspace 新增 `crates/codaTask`（包名 `coda-task`），并在 `.cargo/config.toml` 配置别名：

```toml
[alias]
xtask = "run --package coda-task --"
```

将现有客户端构建、打包、签名、验证与发布脚本全量收敛为类型安全的 Rust 子命令，直接链接 `coda-core` 复用更新布局与密码学原语：

| `cargo xtask` 子命令 | 替代的原 Bun TS 脚本 | 核心职责与复用原语 |
| --- | --- | --- |
| `cargo xtask dev` | `apps/desktop/shell/scripts/dev.ts`、`webviewSdk.ts` | 以 Node 启动前端 Vite 开发服务并拉起 `cargo run -p coda-desktop`（支持 `CODA_DEV_ROOT` 与 `CODA_APP_PRODUCT`，产品构建档环境变量由 `desktopConfig.ts` 移植为 Rust），进程组统一回收；默认服务地址与 `dev.ts` 相同（生产 `auth` / `gateway` / `web`），只隔离本地状态、不隔离账号 |
| `cargo xtask lab` | 无（新增） | 多实例与多端联调编排：`up` / `status` / `logs` / `down` / `gc` / `run`，见 §4.4 |
| `cargo xtask build-assets` | `packages/teamScaffold`、根 `build:nodes` / `build:ext` / `build:teams` | 编排内置画布节点与扩展 Vite 构建，并用原生 `zip` + JSON 校验直接打包内置团队（`build/agents/*.agent.zip`） |
| `cargo xtask build` / `package` | `shell/scripts/{build,desktopConfig,stage,packageTauri,packageWindows,packageLinux,windowsSigning}.ts` | 解析 `appVersion` 与产品构建档（`bot` / `work` / `harness` / `science`），组装布局 2 目录树，驱动 Tauri 产出 macOS `.app`/`.dmg`、Windows NSIS、Linux `.deb`/`.rpm`/`.tar.zst` 及平台签名 |
| `cargo xtask pack-module` | `shell/scripts/{packModule,packWorkbench,packHarness,packScience}.ts` | 构建并签名打包按需下载模块（`kind: "workbench" \| "harness" \| "science"`），直接调用 `coda_core::update` 同一套 tar SHA-256 与 Ed25519 签名格式 |
| `cargo xtask pack-cli` | `shell/scripts/{packCli,cliRelease}.ts` | 使用 `toml` crate 解析 `Cargo.toml`/`Cargo.lock` 中内嵌的 `codacli` 提交与版本，构建并打包多平台 `coda-cli` 归档及 `cli-<ver>.sig.json` |
| `cargo xtask sign-update` | `shell/scripts/{signUpdate,updateSigning,releaseShared}.ts` | **消除双份实现**：直接调用 `coda_core::updateLayout::inspectArchiveAnyApp` 校验未压缩 tar 与必需文件，生成 Ed25519 `.sig.json` |
| `cargo xtask smoke-launch` | `shell/scripts/smokeLaunch.ts` | 使用 `zstd` + `tar` 解压发布归档，在隔离临时目录拉起真实安装包进程并校验本机回环健康状态与干净退出 |
| `cargo xtask release` / `self-build` / `publish-release` / `release-notes` / `version` | `shell/scripts/{release,selfBuild,publishRelease,releaseNotes,version}.ts` | 使用 `semver` crate 严格比对版本，编排本机、Windows 构建机与 Linux 构建机容器自构建，校验远端基线布局版本，驱动 `rclone` 上传 R2、`gh` 创建草稿 Release 并生成中英版本说明 |
| `cargo xtask mobile` | `apps/desktop/mobile/scripts/{prepare,payload,androidToolchain,build,buildTauriIos}.ts` | 校验 JDK/NDK/Gradle SHA-256，编译 Android/iOS Rust 目标，注入纯前端静态资源并组装签名 APK / iOS 工程，断言产物不含 `libbun.so` |
| `cargo xtask contracts` | `packages/contracts/scripts/{exportContracts,settingsSchema,validateApiInventory}.ts` | 校验 C4 前后端路由清单（`frontendApi.json` 对齐 `codaRuntime` 原生路由表）与契约 Schema 一致性 |

### 4.3 前端构建、工作区配置与发布链路去 Bun 收口

1. **前端与共享包清理 Bun 专有 API**：
   - 将 `apps/desktop/web/desktopDev.ts` 中仅有的两处 `import.meta.dir` 改为标准 ESM `import.meta.dirname`（提前到 R4a 完成，否则 `cargo xtask dev` 无法用 Node 启动 Vite）。
   - 清理 `packages/file/src/index.ts` 中仅针对旧版 Android/OHOS Bun 运行时的 `require("./renameExclusive.ts")`（`bun:ffi`）分支（无人引用的 `@coda/file/sqlite` / `packages/file/src/sqlite.ts` 已删除）；`@coda/file/bun` 仅保留给云端 Bun 服务（`apps/lite/server`）按子路径导入，客户端包与构建链零引用。
   - 从客户端相关子包（`apps/desktop/*`、`packages/{contracts,i18n,host,extScaffold,nodeScaffold,ext/*}` 等）及根 `package.json` 的客户端脚本中移除 `bun -e`、`bun run` 与 `@types/bun`；前端工作区统一使用标准 Node LTS + Corepack `pnpm`（或经 `cargo xtask` 统一调起 Vite / `vue-tsc`）。
   - 归档或移除已失效且指向已删 `apps/desktop/server` 的 `compat/ohos` 旧 Bun 构建脚本。
2. **自部署发布链路与 Linux 构建容器去 Bun**：
   - GitHub Actions 托管构建工作流（原 `debug.yml`、`release.yml`、`releaseNotes.yml`）已移除，仅保留 `.github/workflows/pr.yml` 来源校验；自部署发布目前由 `selfBuild.ts`、`publishRelease.ts` 与 `releaseNotes.ts`（Bun）执行，R4 后改为 `cargo xtask self-build`、`cargo xtask publish-release` 与 `cargo xtask release-notes`（纯 Rust 执行，无需任何 JS 运行时）。
   - [`apps/desktop/shell/scripts/linuxContainer.dockerfile`](../apps/desktop/shell/scripts/linuxContainer.dockerfile)：将 `FROM oven/bun` 替换为标准 Debian/Ubuntu + Node LTS + Rust 基础环境，移除全部内联 `bun -e`（如 macOS 钥匙串证书切分、平台架构核对、归档解包检查统一收归 `cargo xtask` 子命令）。
3. **与云端服务的清晰边界**：
   - 云端与本地辅助服务端（`apps/lite/server`、`apps/desktop/updateServer`）按 [`AGENTS.md`](../AGENTS.md) 既有边界继续由 Bun 独立运行（`apps/lite` 镜像基于 `oven/bun`），不与客户端构建链耦合；开发者在没有安装 `bun` 的机器上可完整执行客户端代码编译、前端构建、桌面/移动打包、签名与发布。

### 4.4 多实例与多端联调编排 `cargo xtask lab`（`R-D6`，规划中）

跨端接力、Work 租约抢占与远程桌面（[`docs/remoteDesktopDesign.md`](./remoteDesktopDesign.md)）都要多个客户端同时在线才能测。现在只能手工拉起多个进程、手工对短码、手工清理，失败一次就容易残留进程与钥匙串条目。`lab` 把这些收成一条受控的开发命令。

#### 4.4.1 现状核实（2026-12-08，按源码）

lab 尽量复用已有的隔离能力，只补缺的部分：

| 能力 | 现状 | 出处 |
| --- | --- | --- |
| 钥匙串隔离 | **已自动隔离**：外壳凭据库在 debug 构建下命名空间为 `coda.dev:<dataDir>`；账号与离线供应商在隔离 `CODA_DATA_DIR` 下由 `deriveVaultProfile` 按数据目录规范化路径派生，不用正式命名空间 `"desktop"` | `apps/desktop/shell/src/native.rs`、`crates/codaCore/src/desktopAccount/migration.rs`、`crates/codaCore/src/offlineProviders.rs` |
| 同机多实例 | debug 构建的 Tauri identifier 追加 `.dev.<数据目录哈希>`，单实例锁与 WebView2 用户数据目录随之按数据目录隔离；各实例的 localStorage / IndexedDB（含查看端 WebRTC 证书）互不共享 | `apps/desktop/shell/src/desktop.rs` |
| 本机网关端口 | 动态端口，启动日志输出 `桌面服务：http://127.0.0.1:<port>`（`smokeLaunch.ts` 据此取端口） | `apps/desktop/shell/scripts/smokeLaunch.ts` |
| 接力设备身份 | `CODA_DEVICE_UNIQUE_ID` 覆盖设备身份种子 | `crates/codaRuntime/src/routes/mobileLink/identity.rs` |
| 内网直连端口 | 按数据目录存于设置 `cloudRelay.lanPort`，默认 `43124`；同机多实例须各自预置 | `crates/codaRuntime/src/routes/mobileLink/store.rs` |
| Work 租约客户端 | `clientId` 存 `sessionStorage`，每个标签页一个；新开标签页即为新客户端，「复制标签页」会连同 `sessionStorage` 一起复制，不算新客户端 | `apps/desktop/web/src/lib/projectLease.ts` |
| 回环身份服务 | 非生产环境放行 `http://localhost\|127.0.0.1\|[::1]` 的 SSO 地址与中继 WebSocket | `crates/codaCore/src/desktopAccount/oidcAuthority.rs`、`relayAgent.rs` |
| 接力鉴权 | 内网直连与云端接力都以真实 SSO 令牌核验（本地 ES256 验签 + 写请求实时核验）后才以 `RequestSource::Relay("<tenant>:<userId>")` 分发 | `crates/codaRuntime/src/routes/mobileLink/runtime.rs`、`crates/codaCore/src/desktopAccount.rs` |
| 默认服务地址 | `dev.ts` 默认连生产 `auth` / `gateway` / `web`：隔离数据目录不等于隔离账号 | `apps/desktop/shell/scripts/dev.ts` |

#### 4.4.2 前置安全加固 P0（`R-D7`，维护者 2026-12-08 确认，已在 `plan/devLab` 实现）

`oidcAuthority::isNonProduction()` 只判断运行时 `NODE_ENV != "production"`，全仓 Rust 代码不为发布版设置该变量，`resolveServiceOrigin` 又在发布版读取运行时环境变量。因此发布版进程只要带上 `CODA_DESKTOP_ACCOUNT_ORIGIN=http://127.0.0.1:<port>` 就会接受回环明文 SSO；`crates/codaCore/src/lanTls/client.rs` 的开发中继放行同样依赖这个判断。修复先于 lab 单独提交：

1. `isNonProduction()` 改为 `cfg!(debug_assertions) && NODE_ENV != "production"`（与 `routes/connection/store.rs` 一致）；`desktopAccount/proxy.rs` 的回环中继判断（唯一调用 `lanTls/client.rs` 回环发送的入口）复用同一函数。
2. 发布版的 `validateRootOrigin` 不再放行任何回环地址（含 `https` 回环），SSO、网关、工作台与中继 `workerOrigin` 都经它校验，因此发布版的运行时 `CODA_DESKTOP_*_ORIGIN` 覆盖只剩公网 `https` 根地址。`windowsServiceOrigins.ps1` 设置的是公网 `https` 地址，`smokeLaunch.ts` 只继承构建环境，均不受影响。
3. 单测：`nonProduction` 纯函数覆盖发布 / debug × `NODE_ENV` 组合；`validateRootOriginWith` 覆盖发布配置拒绝回环 `http` 与 `https`、debug 配置只放行回环（`crates/codaCore/src/desktopAccount/oidcAuthority.rs`）。

#### 4.4.3 三层拓扑

| 层 | 拓扑 | 依赖线上 | 覆盖 |
| --- | --- | --- | --- |
| **L0 单宿主多客户端** | 1 个 debug 实例 + 多个浏览器标签页或独立浏览器 Profile；不登录（`CODA_DESKTOP_*_ORIGIN` 置空，账号不初始化） | 否 | Work 租约抢占、目标续跑、分叉子代理、浏览器操控等单机功能 |
| **L1 真实云链路** | N 个 debug 实例 + 生产 SSO / relay / Web，**只用维护者提供的专用测试账号** | 是 | 浏览器接力入口、远控 Web 查看端、真实跨网时延与中继行为 |
| **L2 封闭本地栈** | N 个 debug 实例 + 本地假身份服务 `devIdp` + `wrangler dev --local` 运行真实 `apps/relay` 代码 | 否 | 桌面注册、设备列表、App 数据通道、内网直连、异账号拒绝、令牌吊销、中继断线重连、远控信令（桌面查看端） |

```mermaid
flowchart LR
  subgraph lab["cargo xtask lab（coda-task，仅开发机）"]
    S["进程组托管<br/>Job Object / 进程组"]
    I["devIdp 假身份服务<br/>127.0.0.1 随机端口"]
    SC["场景执行器<br/>lab run"]
  end
  R["wrangler dev --local<br/>真实 apps/relay 代码"]
  V["Vite（Node，共享一份）"]
  H["host：coda-desktop（debug）<br/>隔离 data / bots / 设备 ID / lanPort"]
  W["viewer：coda-desktop（debug）<br/>另一套隔离"]
  B["浏览器 Profile（可选）<br/>独立 user-data-dir"]
  S --> I & R & V & H & W & B
  H -- "relayAgent WS" --> R
  W -- "App 数据通道" --> R
  R -- "JWKS / 实时核验" --> I
  H & W -- "OIDC 登录 / 令牌" --> I
  W -. "内网直连 lanTls" .-> H
  SC -- "本机 API" --> H & W
```

#### 4.4.4 命令与拓扑文件

| 命令 | 作用 |
| --- | --- |
| `cargo xtask lab up <topology> [--keep] [--persist <name>]` | 按拓扑文件拉起整组进程并打印各实例本机地址；前台运行，Ctrl+C 即整树回收并清理。`--persist` 使用 `.codaLab/persist/<name>/` 固定目录（供 L1 保持测试账号登录态） |
| `cargo xtask lab status` / `logs <instance>` | 列出运行中实例、端口与状态；日志落在 `<runDir>/<instance>/logs/` |
| `cargo xtask lab down [<runId>] [--purge]` | 回收进程，清理本轮钥匙串条目与临时目录；`--keep` / `--persist` 运行默认保留数据，`--purge` 强制清理 |
| `cargo xtask lab gc` | 清理崩溃残留：按状态文件核对 PID、可执行文件路径与启动时间三者一致才结束进程，并清理无主运行目录与对应钥匙串条目 |
| `cargo xtask lab run <scenario\|all> [--topology <t>]` | 无界面执行预设场景（§4.4.8），输出 `<runDir>/report.json` |

拓扑文件放在 `crates/codaTask/lab/topologies/*.toml`：

```toml
# relayPair.toml：L2 同账号宿主机 + 桌面查看端
tier = "local"            # single（L0）| cloud（L1）| local（L2）
idpUsers = ["alice", "bob"]

[[instance]]
name = "host"
product = "bot"
login = "alice"
relay = true
lanPort = 43201

[[instance]]
name = "viewer"
product = "bot"
login = "alice"
```

#### 4.4.5 实例隔离与守卫

运行根目录 `<repo>/.codaLab/<runId>/`（加入 `.gitignore`），每个实例：

| 项 | 取值 |
| --- | --- |
| `CODA_DATA_DIR` / `CODA_BOT_HOME` | `<runDir>/<name>/{data,bots}`；钥匙串命名空间、单实例锁与 WebView2 数据目录随之隔离 |
| `CODA_DEVICE_UNIQUE_ID` | `lab-<runId>-<name>` |
| 内网直连端口 | 启动前写入隔离目录设置 `cloudRelay.lanPort` |
| `CODA_DESKTOP_{ACCOUNT,GATEWAY,WORKBENCH}_ORIGIN` | L0 置空；L1 生产地址；L2 `devIdp` 地址 |
| `NODE_ENV` | `dev`（P0 之后回环放行只在 debug 构建生效） |
| `CODA_DEV_VITE_PORT` | 共享的同一个 Vite 端口 |

硬性守卫，不满足即拒绝启动：

- 数据目录必须位于 `.codaLab/` 之下，不得是默认数据目录或 `.tauriDev`。
- 只拉起 debug 构建产物。
- `tier = "cloud"` 须显式加 `--cloud`，并从开发机环境变量 `CODA_LAB_CLOUD_ACCOUNT` 读取预先声明的测试账号标识（只存标识，不存任何凭据）；实例登录后核对当前账号与之一致，不一致立即退出登录并终止本轮，防止误用日常账号。

#### 4.4.6 进程托管与清理

1. **整树回收**：复用 `crates/codaCore/src/supervisor/processGroup.rs`（Windows Job Object / Unix 进程组）。`coda-desktop` 派生的媒体工作进程、文档提取进程与受控浏览器均继承进入同组；lab 正常退出、Ctrl+C 或自身崩溃导致句柄关闭时整组结束。
2. **状态文件**：`<runDir>/lab.json` 记录各进程 PID、可执行文件路径、启动时间与端口，供 `status` / `gc` 使用。
3. **钥匙串清理**：`coda-core` 新增 `credentials::purgeProfile(profile)`，只接受 `coda.dev:` 前缀或由隔离数据目录派生的命名空间；传入正式命名空间（`coda`、`desktop`、独立 App identifier）一律报错。`lab down` / `gc` 对每个实例调用一次。
4. **退出登录**：L1 在 `down` 时先经各实例本机 API 退出登录（吊销线上会话），再清钥匙串。

#### 4.4.7 L2 封闭本地栈

1. **`devIdp`**（`crates/codaTask/src/lab/idp.rs`）：只监听 `127.0.0.1` 随机端口，随 lab 进程存活。
   - 令牌按现行校验规则签发：ES256、`typ=at+jwt`、已知 `kid`、`iss=<devIdp>/oidc`、`aud=codaWorkbench`、`scope` 含 `coda.workbench`、`tenant=coda`、`sid`、`azp` 为 `codaDesktop` 或 `codaWorkbench`（对照 `apps/relay/src/token.ts` 与 `crates/codaCore/src/oidc.rs`）。
   - 端点：`/oidc/auth`（自动同意并 302 回桌面 `127.0.0.1` 回调）、`/oidc/token`（授权码 + PKCE、刷新）、吊销、`/oidc/jwks`、`/api/sso/auth/me`、`/api/sso/account/relay`（返回本地中继地址作为 `workerOrigin`）。桌面实际调用的完整端点清单以 `oidcAuthority.rs` / `desktopAccount.rs` 为准，R4c 第一步用真实实例对着 `devIdp` 跑通登录并逐个补齐；下载策略要求 `https` 地址，`devIdp` 返回空策略。
   - 故障注入（只供场景执行器）：`/__lab/revoke?user=`、`/__lab/rotateKeys`、`/__lab/expire?user=&inSeconds=`、`/__lab/down`（模拟 SSO 不可达）。
   - 固定测试用户 `alice`、`bob`（UUID 写死），用于异账号拒绝。
2. **本地中继**：lab 以 Node 执行 `npx wrangler@4 dev --local --port <p>` 运行 `apps/relay` 原始代码（workerd 本地模拟 Durable Object），配置在运行目录生成，`SSO_ORIGIN=http://127.0.0.1:<idpPort>`。`token.ts` 的 `ssoOrigin()` 现只接受 `https://`，需一处仅开发期生效的改动：仅当 `env.RELAY_LAB === "1"` 时额外放行 `http://127.0.0.1:<port>`；生产 `wrangler.jsonc` 永不设置该变量，`cargo xtask contracts` 校验 `wrangler.jsonc` 中不得出现 `RELAY_LAB`。这不改中继帧协议与接口，与远程桌面设计「`apps/relay` 协议零改动」不冲突（维护者 2026-12-08 确认采用；未采用的备选是在 `coda-task` 内用 Rust 另写假中继，协议需维护两份且测不到真实中继代码）。浏览器接力入口依赖 `apps/lite` 签发票据，不在 L2 范围，归 L1。
3. **大模型调用**：生产网关不认 `devIdp` 令牌，L2 实例对话一律走离线供应商；lab 可经 `OfflineProviderStore` 预置 Key（从开发机环境变量 `CODA_LAB_PROVIDER_KEY` 读取，只写入隔离命名空间，不落盘）。接力与远控场景本身不需要大模型。

#### 4.4.8 预设场景（`lab run`）

场景执行器只调用各实例的本机 API（来源为 `Local`），由查看端实例按真实客户端路径经中继或内网直连访问宿主机，不伪造任何来源。

| 场景 | 层 | 断言 |
| --- | --- | --- |
| `lease.preempt` | L0 | 两个租约 `clientId` 争同一工作区：后来者得到 409 冲突码，抢占后前者收到失租 |
| `relay.register` | L2 | 宿主机上线后出现在查看端设备列表，设备 ID 为 `lab-<runId>-host` |
| `relay.appChannel` | L2 | 查看端经中继访问宿主机 `GET /api/cloud/relay/ping`，返回宿主机设备 ID |
| `relay.lanDirect` | L2 | 查看端经内网直连访问成功且证书指纹与登记值一致；篡改登记证书后被拒 |
| `relay.crossAccount` | L2 | `bob` 的令牌访问 `alice` 的宿主机返回 403 |
| `relay.revoke` | L2 | 吊销 `alice` 会话后写请求被实时核验拒绝，读请求在缓存过期后被拒 |
| `relay.reconnect` | L2 | 结束并重启 `wrangler dev`，宿主机在 `relayAgent` 退避上限（15 s）加余量内重新上线 |
| `relay.ssoDown` | L2 | `devIdp` 不可达时中继沿用不超过 1 小时的旧公钥验签，写请求返回 503 |
| `remoteDesktop.signal` | L2 | 随 RD1b 启用：`POST /api/remoteDesktop/sessions` 立即返回 `pending`；宿主机本机确认后事件流下发 `confirmed` 与 answer；事件流 20 s 心跳 |
| `remoteDesktop.webViewer` | L1 | 独立浏览器 Profile 经线上 Web 接力入口进入，远控页取得 `status` |

Windows 本机可无人值守执行；Linux CI 须配 `xvfb`（Tauri 需要窗口环境）。

---

## 5. 分批实施路线（R1–R5）与验收标准

为控制单批变更体积、保证每批可独立审查与回退，按依赖顺序分批推进（原 R4 于 2026-12-08 拆为 R4a / R4b / R4c，并在其前插入安全加固 P0）：

| 批次 | 名称 | 范围与交付物 | 放行验收标准 |
| --- | --- | --- | --- |
| **R1**（已完成） | `build.rs` 去 Bun 与 `codaBundler` | 新建 `crates/codaBundler`（`oxc` 转译打包）；抽离静态 `.json` 真相源；改写 `packages/bot/buildPolicy.rs` 与 `crates/codaRuntime/build.rs`，清零 `Command::new("bun")`（`canvas`/`media` 暂读已提交静态 Schema，R3 完成后直接内聚） | 在 `PATH` 屏蔽 `bun` 与 `node` 的纯 Rust 环境下，`cargo check --workspace --locked`、`cargo clippy --workspace --locked`、`cargo build -p coda-desktop` 直接通过，内嵌策略与契约字节行为一致 |
| **R2**（已完成） | 内置工具 `.vue` 懒加载收口与画布契约抽离 | 将 `@coda/tool-canvas/runtime` 抽入 `@coda/contracts/canvas`；把 9 个 `.vue` 组件迁入 `apps/desktop/web/src/components/builtinTools/` 并接入 `registry.ts` 按需懒加载；保留第三方自定义插件 `/api/tools/renderers` 回退；移除 8 个内置 `buildV2.ts` 的 `components`/`configComponent` UMD 打包 | 前端 `typecheck` 与 `vite build` 通过；对话内提问卡、浏览器实时画面、画布节点聚焦卡、大肥鱼卡、QQ 卡及 4 个插件设置面板均按需异步加载正常，网络面板不再请求内置工具的 `/api/tools/client` |
| **R3**（已完成） | 15 个内置工具全量原生 Rust 化与退役 `packages/tools/*` | **R3a（7 个纯后端工具）**：原生实现 **`files`**（由原 `workspace` 改名至 `builtinTools/files.rs`，同步替换宿主插件 ID 引用并落地老用户 `toolData`/`disabled`/`removed`/`bots.json` 一次性迁移，保留 C1 `FileRoot::Workspace` 等目录语义不变）、`ffmpeg`、`mediaGeneration`、`pluginBuilder`、`assetOperator`、`webFetch`、`skillOperator`。<br>**R3b（8 个带面板/后台服务工具 + 清理）**：原生实现 `askUser`、`browser`、`canvas`、`fishPet`、`biliEyes`、`mailbox`、`webSearch`、`qqOfficial`；接入统一管理路由与老用户配置/钥匙串兼容；彻底删除 `packages/tools/*` 15 个包与 `build/toolsV2`（并与 W1b 协作空间 `builtinTools/workspace.rs` 共同组成 16 个原生内置工具组；H1b 起另有仅 `harness` feature 的 `harnessRemote`，现共 17 组） | Coda 对话、Work/Harness/Science 回合及对外 `/mcp` 逐工具实测通过；`reviewToolCall()` 审查与 SSRF/路径写守卫行为不变；已有 `<data>/toolData/*` 配置、`.disabled`/`.removed` 与钥匙串凭据原位继承（含旧 `workspace` → `files` 一次性迁移与 `bots.json` 绑定更新）；自定义 `.tool.js` 插件通过原生 `pluginBuilder` 构建安装照常运行 |
| **P0**（已在 `plan/devLab` 实现，待维护者验证后先于 R4 合入 `dev`） | 非生产判定与运行时服务地址覆盖加固（`R-D7`、§4.4.2） | `oidcAuthority::isNonProduction()` 加 `cfg!(debug_assertions)`，`proxy.rs` 回环中继判断复用；发布版 `validateRootOrigin` 拒绝一切回环地址；补单测 | 发布配置下回环 `http` 的 SSO 地址被拒、debug 配置照常放行；`smoke-launch` 与 Windows 服务地址脚本行为不变 |
| **R4a**（未开工） | `crates/codaTask` 骨架、`cargo xtask dev` 与 `lab` 基础（§4.4） | 新建 `crates/codaTask` 与 `.cargo/config.toml` `xtask` 别名；`cargo xtask dev` 替代 `dev.ts`；`lab` 的进程组托管、实例隔离与守卫、状态文件、`status` / `logs` / `down` / `gc`、`credentials::purgeProfile`、L0 与 L1 拓扑及 `lease.preempt` 场景；`desktopDev.ts` 的 `import.meta.dir` → `import.meta.dirname` 从 R5 提前到本批 | 在 `PATH` 屏蔽 `bun` 的 Windows 机器上 `cargo xtask dev` 可用；`lab up` 同时起 3 个实例互不干扰；中途 Ctrl+C 与强杀 lab 后 `lab gc` 清理干净（无残留进程、无残留钥匙串条目、正式命名空间未被触碰）；`lease.preempt` 通过；L1 以专用测试账号登录且账号核对守卫生效 |
| **R4b**（未开工） | `cargo xtask` 接管其余客户端脚本 | 全量迁移桌面与移动端构建、多产品打包、模块包与 CLI 打包、更新签名、冒烟启动、自构建与发布脚本，删除 `apps/desktop/{shell,mobile}/scripts/*.ts` | `cargo xtask package`（含独立 App）、`cargo xtask pack-module`、`cargo xtask pack-cli`、`cargo xtask sign-update` 与 `cargo xtask smoke-launch` 实测通过；产出的更新归档与签名经 `codaUpdate` 验签解包一致；Windows 在 Windows 构建机验证通过 |
| **R4c**（未开工） | `lab` 封闭本地联调栈（§4.4.7–§4.4.8） | `devIdp`；`wrangler dev` 本地中继及 `apps/relay` 的 `RELAY_LAB` 开发期开关与 `contracts` 校验；L2 场景集（`remoteDesktop.signal` 随 RD1b 启用） | 不访问任何 `*.codabot.app` 的前提下 `cargo xtask lab run all --topology relayPair` 全部通过；生产 `wrangler.jsonc` 无 `RELAY_LAB` |
| **R5**（未开工） | 前端脚本、构建容器与发布全链路去 Bun 收口 | 清理 `packages/file` 旧分支、`compat/ohos` 失效脚本及客户端 `@types/bun` / `bun` 脚本（`desktopDev.ts` 已在 R4a 处理）；切换前端工作区命令与 `linuxContainer.dockerfile`；同步刷新 `AGENTS.md`、`developerWhitepaper.md`、`development.md`（含 `lab` 使用说明）、`CONTRIBUTING.md` 与各目录 `readme.md` | 在未安装 `bun` 的洁净环境中走通「依赖安装 → 前端构建 → Rust 编译 → Tauri 安装包打包签名 → `smoke-launch` 启动检查 → 真实回合调用内置原生工具」全流程；全仓客户端目录与工作流零 `bun` 调用残留 |
