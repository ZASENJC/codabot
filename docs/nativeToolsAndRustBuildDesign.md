# 内置工具全量原生 Rust 化与客户端构建链去 Bun 立项设计

> 状态：R1–R3 已完成（内置工具全部原生化、专属 `.vue` 视图按需懒加载、`build.rs` 去 Bun）；R4–R5 尚未开工：`crates/codaTask` 未创建，`apps/desktop/{shell,mobile}/scripts/` 仍由 Bun 运行。
> 权威边界：全仓通用红线服从 [`AGENTS.md`](../AGENTS.md)，现行客户端单 Rust 宿主、C1–C4 契约、内置工具安全与管理契约、构建期内嵌同步清单与插件体系服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)（第 2.6、3.2、4.4、5.1、6.1 节）。本文档是**内置工具原生化路线与客户端编译/构建/打包/发布全链路去 Bun 化**的唯一立项与实施设计文档；每合入一批，须实时同步更新 [`AGENTS.md`](../AGENTS.md)、[`docs/developerWhitepaper.md`](./developerWhitepaper.md) 及相关目录 `readme.md`。

---

## 1. 已定决策

| 编号 | 议题 | 决定 | 落实 |
| --- | --- | --- | --- |
| R-D1 | 内置工具后端归宿 | **全部原生 Rust**：参数校验、执行逻辑、系统提示词片段（`prompt`）、配置表单规则（`configRules`）与管理动作都在 `crates/codaRuntime/src/builtinTools/`；不再有 TS 内置工具子包与随包 `.tool.js`，严禁在 `packages/tools/*` 新建 TS 工具包 | §2，已完成 |
| R-D2 | 内置工具前端 `.vue` 卡片与面板归宿 | **`apps/desktop/web` 按需懒加载**：统一放 `apps/desktop/web/src/components/builtinTools/`，经动态 `import()` 拆为异步分块；画布共享类型与 Schema 在 `@coda/contracts/canvas` | §3，已完成 |
| R-D3 | 第三方自定义插件沙箱边界 | **保留自定义 v2 插件沙箱**：`codaPluginHost`（QuickJS）、`codaHost`（C1 门禁）、`plugins::compiler`（`oxc` 子进程编译器）及 `/api/tools/{renderers,client}` 专供用户导入或经原生 `pluginBuilder` 生成的自定义工具插件；原生内置工具保留启停、卸载、配置持久化与钥匙串凭据，老用户升级零配置丢失 | §2.2、§3.2 |
| R-D4 | Rust 编译期（`build.rs`）去 Bun | **`cargo build` 零外部 JS 运行时依赖**：纯 Rust `crates/codaBundler`（`oxc`）在进程内转译打包内嵌脚本，纯静态资料改为 Rust/TS 共读的静态 `.json` | §4.1，已完成 |
| R-D5 | 客户端构建、打包与发布链去 Bun | **纯 Rust `crates/codaTask`（`cargo xtask`）+ 标准前端 Vite 链路**：替代全部 `apps/desktop/{shell,mobile}/scripts/*.ts` 与契约校验脚本，直接复用 `coda-core` 的更新布局与签名实现；前端构建与 Linux 构建容器移除 `bun`、`oven/bun`、`@coda/file/bun` 与 `@types/bun`（云端 `apps/lite` 与本地更新服务 `apps/desktop/updateServer` 的 Bun 运行时不动） | §4.2、§4.3，未开工 |

---

## 2. 原生内置工具现状

### 2.1 工具组与实现位置

现有 17 个原生内置工具组，组 ID 与导出的工具名以 `packages/bot/src/index.ts` 的 `builtinToolPlugins` 为唯一权威表：`files`、`askUser`、`canvas`、`webSearch`、`webFetch`、`browser`、`ffmpeg`、`mediaGeneration`、`skillOperator`、`pluginBuilder`、`fishPet`、`biliEyes`、`mailbox`、`qqOfficial`、`permissionConnector`、`workspace`（Coda for Work 协作空间，仅 `work` feature，目录在 `crates/codaWork/src/toolCatalog.rs`）与 `harnessRemote`（远程 VPS，仅 `harness` feature）。实现位于 `crates/codaRuntime/src/builtinTools/<组 ID>.rs`（`harnessRemote` 拆为 `harnessRemote*.rs`；`browser` 的 `action: "task"` 子控制器在 `browserAgent.rs`）；`fishPet`、`mailbox`、`qqOfficial`、`permissionConnector` 只在 `bot` 特性下编入。新增或修改内置工具的登记位置见白皮书 §6.1。

### 2.2 统一原生内置工具抽象与权限红线

[插件宿主](../crates/codaRuntime/src/plugins/builtin.rs) 定义统一接口 `BuiltinToolPlugin`（`id`、`displayName`、`description`、`version`、`prompt`、`configRules`、`validateConfig`、工具描述符、执行器与可选管理动作）。[产品注册表](../crates/codaRuntime/src/builtinTools/mod.rs) 通过 `BuiltinToolRegistry` 提供查询，按当前会话上下文（`TrustedContext`：工作区、租约、`isOwner`、`restricted`、`mobile`、启用状态与配置快照）产出 `Registration` 与 `ApprovedExecutor`，同时供给 Coda 对话与例行任务、Work / Harness / Science 回合与临时会话、对外 `/mcp`。

[启动对账](../crates/codaRuntime/src/plugins/builtinState.rs) 只接收编译期工具 ID 和首次安装禁用标志。安装、迁移和工具管理共用[制品摘要](../crates/codaRuntime/src/plugins/artifact.rs)。兼容旧版随包记录的短哈希仅用于核对历史副本。当前制品修订仍使用 SHA-256。

[表单遍历](../crates/codaRuntime/src/plugins/configRules.rs) 先访问父项和 `children`，再按声明顺序访问 `control` 中的分支。原生默认值按已保存配置覆盖。v2 安装预检还要收集未设置默认值的字段名，供旧配置不兼容时裁剪。v2 已安装实例仍按 `manifest::config` 读取顶层默认值和已存配置。

- 每次调用都先经 `packages/bot` 的 `reviewToolCall()`（`PolicyWorker`）审查并消费一次性 `ApprovedCall`，原生化不跳过审查、意图复核、参数脱敏或工作区边界检查。
- 原 C1 门禁承担的物理隔离（出站域名白名单与禁私网重定向、受保护目录写守卫与 `WriteQueue` 锁、挂钟超时与 `CancellationToken` 取消传播）在各原生执行器内复用同一套 `codaCore` / `codaRuntime` 原语强制执行，细则见白皮书 §3.2。

### 2.3 管理面与老用户磁盘状态兼容

- 内置工具在「设置 → 插件 → 工具」与自定义 v2 插件合并呈现，启停与卸载标记、配置文件、KV 与钥匙串键名沿用原路径（见白皮书 §3.2 第 3 条、§4.4 第 2 条）；Agent 发起的 `pluginBuilder` 与 `appOperation` 硬性禁止修改、覆盖或卸载内置工具。
- 启动时 `reconcileStartup` 清理 `<data>/toolsV2/` 中与内置 ID 同名且哈希匹配历史内置版本的遗留 `.tool.js`（用户手工放入的非官方哈希文件保留备份并拒绝遮蔽内置保留名）；`<data>/toolsV2/` 只给用户自定义 v2 插件。
- 原内置文件工具 ID `"workspace"` 已改名 **`"files"`**，把 `"workspace"` 腾给 Coda for Work 协作空间。`migrateLegacyWorkspaceToolToFiles` 在挂载协作空间工具之前一次性幂等迁移老用户状态（迁移标记防重跑，并校验旧 `config.json` 含 `readOnly` 特征以防与协作空间串台）：`<data>/toolData/workspace/` → `<data>/toolData/files/`、`<data>/tools/workspace.{disabled,removed}` → `files.*`、清理历史 `workspace.tool.js`，并经 `WriteQueue` 原子更新 `~/.coda/bots.json` 中各 Bot 的插件绑定。非插件 ID 语义不变：C1 `FileRoot::Workspace`、会话头 `"workspace": cwd`、Skill 作用域 `"workspace"` 与前端 `useWorkspaceStore`。

---

## 3. 内置工具前端视图按需懒加载

### 3.1 组件位置

专属卡片、浮窗与设置面板按工具放在 `apps/desktop/web/src/components/builtinTools/<组 ID>/`（小驼峰文件名，`.vue` 区块顺序 `<template>` → `<script>` → `<style>`），现有 `askUser`、`biliEyes`、`browser`、`canvas`、`fishPet`、`mailbox`、`permissionConnector`、`qqOfficial`、`webSearch` 与 `workspace` 子目录。

### 3.2 懒加载注册表与第三方插件回退

1. `builtinTools/registry.ts` 提供 `loadBuiltinToolComponent(toolName)` 与 `loadBuiltinToolConfigComponent(pluginName)`，每个分支用静态字面量 `() => import("./...")`，由 Vite 切分为独立异步 chunk，不进入首屏 bundle，与宿主共用 Vue、Element Plus 与 `@coda/tokens`。
2. `toolMessage.vue` 与 `pluginConfigForm.vue` 先查 `registry.ts`，命中时零 `/api/tools/renderers` 请求；只有不属于内置表的工具才懒加载 `@coda/tools-scaffold/client`，经 `/api/tools/renderers` 加载用户自装 v2 插件的客户端脚本。

---

## 4. 客户端编译、构建、打包与发布去 Bun

```mermaid
flowchart LR
  subgraph now["现状（R1–R3 后）"]
    n1["cargo build<br/>codaBundler(oxc) + 静态 JSON，已零 Bun"]
    n2["apps/desktop/{shell,mobile}/scripts/*.ts<br/>Bun 脚本：打包、签名、发布"]
    n3["自构建 Linux 容器<br/>Bun + Rust"]
  end

  subgraph target["目标（R4–R5）"]
    t1["cargo build（纯 Rust 离线可编）"]
    t2["crates/codaTask（cargo xtask）<br/>复用 codaCore 签名/布局/tar/zstd/semver"]
    t3["自构建 Linux 容器<br/>Rust 工具链 + 标准 Node LTS（仅跑 Vite）"]
  end

  now ==> target
```

### 4.1 `build.rs` 现状（已完成）

`crates/codaRuntime/build.rs`、`crates/codaWork` 的构建脚本与 `packages/bot/buildPolicy.rs` 不再调用 `bun`：纯 Rust 构建期库 `crates/codaBundler`（`coda-bundler`，`oxc` 去类型转译与受限多文件 ESM 打包）在进程内生成 `botPolicy.js`、`manifest.js`、`nodeMenu.js`、`browserProbe.js` 与 `coda-work` 内嵌的 `apps/workspace` Worker 包；模型、Work 提示词、角色卡、`appOperations`、画布与媒体 Schema 改读静态 `.json`。源文件与静态 JSON 的完整对应表以白皮书 §2.6 为准。未安装 Bun 与 Node 的纯 Rust 环境可直接 `cargo check --workspace --locked`。

### 4.2 规划：纯 Rust 构建与发版编排器 `crates/codaTask`（`cargo xtask`，R4）

在根 Cargo workspace 新增 `crates/codaTask`（包名 `coda-task`），并在 `.cargo/config.toml` 配置别名：

```toml
[alias]
xtask = "run --package coda-task --"
```

将现有客户端构建、打包、签名、验证与发布脚本收敛为类型安全的 Rust 子命令，直接链接 `coda-core` 复用更新布局与密码学原语（消除 `releaseShared.ts` 等与 `crates/codaCore/src/{update,updateLayout}.rs` 的双份实现）：

| `cargo xtask` 子命令 | 替代的 Bun 脚本 | 核心职责与复用原语 |
| --- | --- | --- |
| `cargo xtask dev` | `apps/desktop/shell/scripts/dev.ts`、`webviewSdk.ts` | 启动前端 Vite 开发服务并拉起 `cargo run -p coda-desktop`（支持 `CODA_DEV_ROOT` 与 `CODA_APP_PRODUCT`），进程组统一回收 |
| `cargo xtask build-assets` | 根 `build:nodes` / `build:ext` / `build:teams` 与 `packages/teamScaffold` | 编排内置画布节点与扩展 Vite 构建，并用原生 `zip` + JSON 校验打包内置团队（`build/agents/*.agent.zip`） |
| `cargo xtask build` / `package` | `shell/scripts/{build,desktopConfig,stage,packageTauri,packageWindows,packageLinux,windowsSigning}.ts` | 解析 `appVersion` 与产品构建档（`bot` / `work` / `harness` / `science`），组装布局 2 目录树，驱动 Tauri 产出 macOS `.app`/`.dmg`、Windows NSIS、Linux `.deb`/`.rpm`/Flatpak 及平台签名 |
| `cargo xtask pack-module` | `shell/scripts/{packModule,packWorkbench,packHarness,packScience}.ts` | 构建并签名按需下载模块（`kind: "workbench" \| "harness" \| "science"`），直接调用 `coda_core::update` 的 tar SHA-256 与 Ed25519 签名格式 |
| `cargo xtask pack-cli` | `shell/scripts/{packCli,cliRelease}.ts` | 用 `toml` crate 解析 `Cargo.toml` / `Cargo.lock` 中内嵌的 `codacli` 提交与版本，构建并打包多平台 CLI 归档及 `cli-<ver>.sig.json` |
| `cargo xtask sign-update` | `shell/scripts/{signUpdate,updateSigning,releaseShared}.ts` | 调用 `coda_core::updateLayout::inspectArchiveAnyApp` 校验未压缩 tar 与必需文件，生成 Ed25519 `.sig.json` |
| `cargo xtask smoke-launch` | `shell/scripts/smokeLaunch.ts` | 用 `zstd` + `tar` 解压发布归档，在隔离临时目录拉起真实安装包进程并校验回环健康状态与干净退出 |
| `cargo xtask release` / `self-build` / `publish-release` / `release-notes` / `version` | `shell/scripts/{release,selfBuild,publishRelease,releaseNotes,version}.ts` | 用 `semver` crate 比对版本，编排本机与远端构建机自构建作业，校验远端基线布局版本，上传 R2、创建草稿 Release 并生成中英版本说明 |
| `cargo xtask mobile` | `apps/desktop/mobile/scripts/{prepare,payload,androidToolchain,build,buildTauriIos}.ts` | 校验 JDK/NDK/Gradle SHA-256，编译 Android/iOS Rust 目标，注入前端静态资源并组装签名 APK / iOS 工程，断言产物不含 `libbun.so` |
| `cargo xtask contracts` | `packages/contracts/scripts/{exportContracts,settingsSchema,validateApiInventory}.ts` | 校验 C4 前后端路由清单（`frontendApi.json` 对齐 `codaRuntime` 原生路由表）与契约 Schema 一致性 |

立项后新增的 `remoteJob.ts`（远端构建作业）与 `packHarnessAgent.ts`（远端助手签名包）同样在 R4 范围内，对应子命令开工时再定。

### 4.3 规划：前端构建、工作区配置与发布链路去 Bun 收口（R5）

1. **前端与共享包清理 Bun 专有 API**：
   - `apps/desktop/web/desktopDev.ts` 中的 `import.meta.dir` 改为标准 ESM `import.meta.dirname`。
   - 清理 `packages/file/src/index.ts` 中只针对旧版 Android/OHOS Bun 运行时的 `require("./renameExclusive.ts")`（`bun:ffi`）分支；`@coda/file/bun` 只留给云端 Bun 服务（`apps/lite/server`）按子路径导入，客户端包与构建链零引用。
   - 从客户端相关子包与根 `package.json` 的客户端脚本中移除 `bun -e`、`bun run` 与 `@types/bun`；前端工作区改用标准 Node LTS + Corepack `pnpm`（或经 `cargo xtask` 调起 Vite / `vue-tsc`）。
   - 归档或移除指向已删 `apps/desktop/server` 的 `compat/ohos` 旧 Bun 构建脚本。
2. **自部署发布链路与 Linux 构建容器**：
   - GitHub Actions 只保留 `.github/workflows/pr.yml` 来源校验；自部署发布由 `selfBuild.ts`、`publishRelease.ts` 与 `releaseNotes.ts`（Bun）执行，R4 后改为对应的 `cargo xtask` 子命令。
   - [`apps/desktop/shell/scripts/linuxContainer.dockerfile`](../apps/desktop/shell/scripts/linuxContainer.dockerfile) 改为标准 Debian/Ubuntu + Node LTS + Rust 基础环境，内联 `bun -e`（证书切分、平台架构核对、归档解包检查）统一收归 `cargo xtask` 子命令。
3. **与云端服务的边界**：云端与本地辅助服务端（`apps/lite/server`、`apps/desktop/updateServer`）按 [`AGENTS.md`](../AGENTS.md) 继续由 Bun 独立运行，不与客户端构建链耦合；R5 完成后，没有安装 `bun` 的机器可完整执行客户端编译、前端构建、桌面/移动打包、签名与发布。

---

## 5. 分批实施路线（R1–R5）与验收标准

| 批次 | 名称 | 范围与交付物 | 放行验收标准 |
| --- | --- | --- | --- |
| **R1**（已完成） | `build.rs` 去 Bun 与 `codaBundler` | `crates/codaBundler`；静态 `.json` 真相源；清零 `Command::new("bun")` | 纯 Rust 环境 `cargo check --workspace --locked` 直接通过 |
| **R2**（已完成） | 内置工具 `.vue` 懒加载与画布契约抽离 | `@coda/contracts/canvas`；`builtinTools/registry.ts`；保留第三方 `/api/tools/renderers` 回退 | 内置工具不再请求 `/api/tools/client` |
| **R3**（已完成） | 内置工具全量原生 Rust 化 | 原 15 个 TS 内置工具迁入 `builtinTools/` 并删除 `packages/tools/*` 与 `build/toolsV2`；`workspace` → `files` 改名与一次性迁移 | 审查、SSRF 与路径写守卫行为不变；老用户配置、标记与钥匙串凭据原位继承 |
| **R4**（未开工） | `crates/codaTask`（`cargo xtask`）接管客户端脚本 | 新建 `crates/codaTask` 与 `.cargo/config.toml` `xtask` 别名；迁移桌面与移动端开发、构建、多产品打包、模块包与 CLI 打包、更新签名、冒烟启动、自构建与发布脚本，删除 `apps/desktop/{shell,mobile}/scripts/*.ts` | `cargo xtask dev`、`package`（含独立 App）、`pack-module`、`pack-cli`、`sign-update` 与 `smoke-launch` 实测通过；更新归档与签名经 `codaUpdate` 验签解包一致；Windows 在 Windows 构建机验证通过 |
| **R5**（未开工） | 前端脚本、构建容器与发布全链路去 Bun 收口 | 清理 `desktopDev.ts`、`packages/file` 旧分支、`compat/ohos` 失效脚本及客户端 `@types/bun` / `bun` 脚本；切换前端工作区命令与 `linuxContainer.dockerfile`；同步刷新 `AGENTS.md`、`developerWhitepaper.md`、`development.md`、`CONTRIBUTING.md` 与各目录 `readme.md` | 在未安装 `bun` 的洁净环境中走通「依赖安装 → 前端构建 → Rust 编译 → Tauri 安装包打包签名 → `smoke-launch` 启动检查 → 真实回合调用内置原生工具」全流程；全仓客户端目录与工作流零 `bun` 调用残留 |
