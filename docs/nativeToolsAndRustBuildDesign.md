# 内置工具全量原生 Rust 化与客户端构建链去 Bun 立项设计

> 状态（2026-12-09）：R1–R3 已完成落地（2026-12-02，15 个内置工具全量原生 Rust 化、9 个 `.vue` 组件按需懒加载及 `packages/tools/*` / `build/toolsV2` 退役删除已完成；之后新增协作空间 `workspace` 与仅 `harness` feature 的 `harnessRemote`，现共 17 个原生内置工具组（2026-12-09 新增权限连接器 `permissionConnector`）（`assetOperator` 已随全局素材库于 2026-12-08 移除）、13 个 `.vue` 卡片、浮窗与面板）。R4–R5 尚未开工：`crates/codaTask` 未创建，`apps/desktop/{shell,mobile}/scripts/` 仍由 Bun 运行。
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

---

## 2. 15 个内置工具全量原生 Rust 化设计

### 2.1 全量迁移账本（`packages/tools/*` → `crates/codaRuntime/src/builtinTools/`）

| 原插件名 (`id`) | 原 `v2.ts` 行数 | 暴露的 Agent 工具名 | 直接复用的既有 Rust 原生能力 | 配置项 / 钥匙串凭据 / 特殊动作 | 目标原生模块 |
| --- | ---: | --- | --- | --- | --- |
| `workspace`（R3a 改名 **`files`**） | 637 | `read`、`write`、`edit`、`ls`、`glob`、`grep`、`downloadImage` | `ScopedFiles`、`Leases`、`WriteQueue`、受 SSRF 保护的公网 HTTPS 下载器 | `readOnly`（只读开关）；R3a 一次性迁移旧 `workspace` 磁盘状态与 `bots.json` 绑定 | `builtinTools/files.rs` |
| `ffmpeg` | 382 | `ffprobe`、`ffmpeg` | `executors::NativeFfmpegBridge`、`NativeAsrBridge`、`ScopedFiles` | 无配置项；严格复用宿主参数与滤镜白名单 | `builtinTools/ffmpeg.rs` |
| `mediaGeneration` | 380 | `listMediaModels`、`generateImage`、`generateVideo`、`generateAudio`、`musicGenerate`、`musicTask`、`musicConnection`、`musicSourceCreate`、`musicBilibiliResolve`、`musicBilibiliExtract` | `MediaTaskEngine`（原 `MediaTasks` 15 个动作） | `allowImage`、`allowVideo`、`allowAudio` | `builtinTools/mediaGeneration.rs` |
| `pluginBuilder` | 157 | `pluginBuilder` | `plugins::services::builder`、`plugins::compiler`（`oxc`）、`plugins::installer`、`SkillService` | `allowInstall`；生成的自定义插件仍输出为 `.tool.js` 装入 `<data>/toolsV2` | `builtinTools/pluginBuilder.rs` |
| `assetOperator` | 111 | `assetOperator` | `NativeServices` 全局素材库服务与工作区复制原语 | `readOnly` | `builtinTools/assetOperator.rs`（2026-12-08 随全局素材库移除） |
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
| `packages/bot/buildPolicy.rs`（`coda-plugin-host`） | `botPolicy.js` | `build.rs` 直接调用 `coda-bundler` 将 `packages/bot/src/*.ts`（7 个零外部依赖白名单文件，含 `linkReview.ts`）加 `policyAdapter.js` 在内存转译打包为单文件 ESM |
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
| `cargo xtask dev` | `apps/desktop/shell/scripts/dev.ts`、`webviewSdk.ts` | 启动前端 Vite 开发服务并拉起 `cargo run -p coda-desktop`（支持 `CODA_DEV_ROOT` 与 `CODA_APP_PRODUCT`），进程组统一回收 |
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
   - 将 `apps/desktop/web/desktopDev.ts` 中仅有的两处 `import.meta.dir` 改为标准 ESM `import.meta.dirname`。
   - 清理 `packages/file/src/index.ts` 中仅针对旧版 Android/OHOS Bun 运行时的 `require("./renameExclusive.ts")`（`bun:ffi`）分支（无人引用的 `@coda/file/sqlite` / `packages/file/src/sqlite.ts` 已删除）；`@coda/file/bun` 仅保留给云端 Bun 服务（`apps/lite/server`）按子路径导入，客户端包与构建链零引用。
   - 从客户端相关子包（`apps/desktop/*`、`packages/{contracts,i18n,host,extScaffold,nodeScaffold,ext/*}` 等）及根 `package.json` 的客户端脚本中移除 `bun -e`、`bun run` 与 `@types/bun`；前端工作区统一使用标准 Node LTS + Corepack `pnpm`（或经 `cargo xtask` 统一调起 Vite / `vue-tsc`）。
   - 归档或移除已失效且指向已删 `apps/desktop/server` 的 `compat/ohos` 旧 Bun 构建脚本。
2. **自部署发布链路与 Linux 构建容器去 Bun**：
   - GitHub Actions 托管构建工作流（原 `debug.yml`、`release.yml`、`releaseNotes.yml`）已移除，仅保留 `.github/workflows/pr.yml` 来源校验；自部署发布目前由 `selfBuild.ts`、`publishRelease.ts` 与 `releaseNotes.ts`（Bun）执行，R4 后改为 `cargo xtask self-build`、`cargo xtask publish-release` 与 `cargo xtask release-notes`（纯 Rust 执行，无需任何 JS 运行时）。
   - [`apps/desktop/shell/scripts/linuxContainer.dockerfile`](../apps/desktop/shell/scripts/linuxContainer.dockerfile)：将 `FROM oven/bun` 替换为标准 Debian/Ubuntu + Node LTS + Rust 基础环境，移除全部内联 `bun -e`（如 macOS 钥匙串证书切分、平台架构核对、归档解包检查统一收归 `cargo xtask` 子命令）。
3. **与云端服务的清晰边界**：
   - 云端与本地辅助服务端（`apps/lite/server`、`apps/desktop/updateServer`）按 [`AGENTS.md`](../AGENTS.md) 既有边界继续由 Bun 独立运行（`apps/lite` 镜像基于 `oven/bun`），不与客户端构建链耦合；开发者在没有安装 `bun` 的机器上可完整执行客户端代码编译、前端构建、桌面/移动打包、签名与发布。

---

## 5. 分批实施路线（R1–R5）与验收标准

为控制单批变更体积、保证每批可独立审查与回退，按依赖顺序分为 5 个批次推进：

| 批次 | 名称 | 范围与交付物 | 放行验收标准 |
| --- | --- | --- | --- |
| **R1**（已完成） | `build.rs` 去 Bun 与 `codaBundler` | 新建 `crates/codaBundler`（`oxc` 转译打包）；抽离静态 `.json` 真相源；改写 `packages/bot/buildPolicy.rs` 与 `crates/codaRuntime/build.rs`，清零 `Command::new("bun")`（`canvas`/`media` 暂读已提交静态 Schema，R3 完成后直接内聚） | 在 `PATH` 屏蔽 `bun` 与 `node` 的纯 Rust 环境下，`cargo check --workspace --locked`、`cargo clippy --workspace --locked`、`cargo build -p coda-desktop` 直接通过，内嵌策略与契约字节行为一致 |
| **R2**（已完成） | 内置工具 `.vue` 懒加载收口与画布契约抽离 | 将 `@coda/tool-canvas/runtime` 抽入 `@coda/contracts/canvas`；把 9 个 `.vue` 组件迁入 `apps/desktop/web/src/components/builtinTools/` 并接入 `registry.ts` 按需懒加载；保留第三方自定义插件 `/api/tools/renderers` 回退；移除 8 个内置 `buildV2.ts` 的 `components`/`configComponent` UMD 打包 | 前端 `typecheck` 与 `vite build` 通过；对话内提问卡、浏览器实时画面、画布节点聚焦卡、大肥鱼卡、QQ 卡及 4 个插件设置面板均按需异步加载正常，网络面板不再请求内置工具的 `/api/tools/client` |
| **R3**（已完成） | 15 个内置工具全量原生 Rust 化与退役 `packages/tools/*` | **R3a（7 个纯后端工具）**：原生实现 **`files`**（由原 `workspace` 改名至 `builtinTools/files.rs`，同步替换宿主插件 ID 引用并落地老用户 `toolData`/`disabled`/`removed`/`bots.json` 一次性迁移，保留 C1 `FileRoot::Workspace` 等目录语义不变）、`ffmpeg`、`mediaGeneration`、`pluginBuilder`、`assetOperator`、`webFetch`、`skillOperator`。<br>**R3b（8 个带面板/后台服务工具 + 清理）**：原生实现 `askUser`、`browser`、`canvas`、`fishPet`、`biliEyes`、`mailbox`、`webSearch`、`qqOfficial`；接入统一管理路由与老用户配置/钥匙串兼容；彻底删除 `packages/tools/*` 15 个包与 `build/toolsV2`（并与 W1b 协作空间 `builtinTools/workspace.rs` 共同组成 16 个原生内置工具组；H1b 起另有仅 `harness` feature 的 `harnessRemote`；`assetOperator` 已于 2026-12-08 随全局素材库移除，现共 17 组，含 2026-12-09 新增的 `permissionConnector`） | Coda 对话、Work/Harness/Science 回合及对外 `/mcp` 逐工具实测通过；`reviewToolCall()` 审查与 SSRF/路径写守卫行为不变；已有 `<data>/toolData/*` 配置、`.disabled`/`.removed` 与钥匙串凭据原位继承（含旧 `workspace` → `files` 一次性迁移与 `bots.json` 绑定更新）；自定义 `.tool.js` 插件通过原生 `pluginBuilder` 构建安装照常运行 |
| **R4**（未开工） | `crates/codaTask`（`cargo xtask`）接管客户端脚本 | 新建 `crates/codaTask` 与 `.cargo/config.toml` `xtask` 别名；全量迁移桌面与移动端开发、构建、多产品打包、模块包与 CLI 打包、更新签名、冒烟启动、自构建与发布脚本，删除 `apps/desktop/{shell,mobile}/scripts/*.ts` | `cargo xtask dev`、`cargo xtask package`（含独立 App）、`cargo xtask pack-module`、`cargo xtask pack-cli`、`cargo xtask sign-update` 与 `cargo xtask smoke-launch` 实测通过；产出的更新归档与签名经 `codaUpdate` 验签解包一致；Windows 在 Windows 构建机验证通过 |
| **R5**（未开工） | 前端脚本、构建容器与发布全链路去 Bun 收口 | 清理 `desktopDev.ts`、`packages/file` 旧分支、`compat/ohos` 失效脚本及客户端 `@types/bun` / `bun` 脚本；切换前端工作区命令与 `linuxContainer.dockerfile`；同步刷新 `AGENTS.md`、`developerWhitepaper.md`、`development.md`、`CONTRIBUTING.md` 与各目录 `readme.md` | 在未安装 `bun` 的洁净环境中走通「依赖安装 → 前端构建 → Rust 编译 → Tauri 安装包打包签名 → `smoke-launch` 启动检查 → 真实回合调用内置原生工具」全流程；全仓客户端目录与工作流零 `bun` 调用残留 |
