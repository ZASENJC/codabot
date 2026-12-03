<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/heroBannerDark.png" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/assets/readme/heroBannerLight.png" />
    <img alt="Coda Bot — 和它说，或者自己来。全平台个人 Agent 家族" src="./docs/assets/readme/heroBannerLight.png" width="100%" />
  </picture>
</p>

<p align="center">
  <strong>全平台的个人 Agent，也是 Coda 产品系列的主体。</strong><br />
  在桌面、手机和浏览器里与 Coda 对话；按需装入 Work、Harness 与 Science 模块，在一个应用里完成对话、创作、编程与科研。
</p>

<p align="center">
  <a href="https://codabot.app/#download">下载客户端</a> ·
  <a href="#面向用户">面向用户</a> ·
  <a href="#面向开发者">面向开发者</a> ·
  <a href="https://qcn7xdsqgc4z.feishu.cn/docx/RXFqdgR2Xo0dXZxGfd0cZCGgnwf">使用教程</a> ·
  <a href="./docs/readme.md">文档目录</a> ·
  <a href="./CONTRIBUTING.md">贡献指南</a> ·
  <a href="./LICENSE">MIT 许可</a>
</p>

| 如果你是…… | 建议先看 |
| --- | --- |
| **普通用户、创作者、科研与协作团队** | 跳转到 [面向用户](#面向用户)：快速了解四大产品模块、隐私与安全审查机制、各平台下载与首次打开方式。 |
| **开发者、插件作者、仓库贡献者** | 跳转到 [面向开发者](#面向开发者)：查看单 Rust 宿主与云端架构图、回合与安全红线、源码导航、本地运行与扩展规范。 |

---

## 面向用户

### 一个应用，四种工作方式

Coda 是以 **Coda Bot** 为主体的产品系列。除 Coda Bot 外，其余产品均只提供桌面形态，既可作为签名模块在 **「设置 → 模块」** 按需下载、开关或删除，也规划了独立的桌面 App（共用同一底座）。在 Coda Bot 左侧一级入口中随时切换，不会中断另一边正在进行的任务；所有产品共用自研 Agent 内核 `codacli`。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/productFamilyDark.png" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/assets/readme/productFamilyLight.png" />
    <img alt="Coda 产品系列：Coda Bot、Coda for Work、Coda Harness、Coda for Science" src="./docs/assets/readme/productFamilyLight.png" width="100%" />
  </picture>
</p>

| 产品 | 定位与典型用法 | 当前状态 |
| --- | --- | --- |
| **Coda Bot** | 全平台个人 Agent，本仓库主应用。直接对话即可查资料、整理文档、定时巡检，还能建多位不同人设的 Coda 拉群协作；重要操作前会先弹出授权卡等你确认。 | 桌面、Android 与线上 Web（Coda Cloud 与跨端接力入口） |
| **Coda for Work** | 节点画布工作台 + 团队协作空间（Workspace）。用画布积木串联文本、图片、视频、配音与音乐生成；协作空间提供 TODO 便签、在线文档、运维知识库（含审稿箱与 MCP）及对外调研表。 | 仅桌面模块（`/work`、`/workbench`、`/workspace`），已退出线上 Web；离线本地与本地 `wrangler dev` 闭环已完成本地实测（真实公网 Cloudflare 账号一键部署待实测验收）；独立桌面 App 待单独立项开发（共用底座已就绪） |
| **Coda Harness** | 面向专业开发者与 vibe coding 用户的编程 Agent，可独立全屏使用或在 Work 工作区内嵌展开；另有终端 CLI 形态（`coda`）。 | 仅桌面模块（`@coda/harness`），已移除旧 DSH 兼容；CLI 归档与 `@codabot/cli` 构建已接入统一发布链路（首次发布 npm 暂缓）；独立桌面 App 待单独立项开发（共用底座已就绪） |
| **Coda for Science** | 面向科研工作者的论文独立工作区：四大公开学术信源与 Zotero 只读桥接、多模态 OCR 审校、异构多模型圆桌讨论，以及可溯源科研绘图留痕。 | 已落地 S1 MVP：`@coda/science` 模块、`coda-science` 原生后端、9 工具/MCP 审查闭环与 macOS arm64 独立桌面 App 本机共存验证；线上付费多模态模型生成与 Windows / Linux 独立安装包验收待推进 |

> 模块说明：**关闭模块**仅隐藏入口（已下载的 Work / Science 后台能力仍可供 Coda 调用）；**删除模块**仅删除前端包，工程、会话与设置会完整保留。详见 [产品系列与模块架构](./docs/productFamily.md)。

### 交给它，也放心

每次工具调用前，Coda 都会经过本地策略引擎审查。默认「自动」档按风险分级处理，你也可以在输入框随时切换「每次询问」或「完全访问」；定时任务运行时你不在场，任何需要授权的操作都会直接拒绝。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/trustBoundaryDark.png" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/assets/readme/trustBoundaryLight.png" />
    <img alt="Coda 三层安全审查与本机数据主权" src="./docs/assets/readme/trustBoundaryLight.png" width="100%" />
  </picture>
</p>

- **工程与记忆留在本机**：工程文件夹、对话历史与本地记忆始终保存在你自己的设备上，云端不保存工程副本。线上 Web 仅保留 Coda Cloud 轻量会话与跨端接力入口，生成结果经对象存储短暂中转并在 24 小时后自动清理。
- **凭据存入系统钥匙串**：账号令牌、离线模型 API Key 与局域网证书私钥由操作系统钥匙串保管（macOS Keychain / Windows Credential Manager / Linux Secret Service / Android KeyStore），不落明文、不进页面与日志。
- **跨设备接力与局域网互联**：在线上 Web（含手机浏览器）可选择已开启接力的电脑继续操作本机工程；接力默认关闭，换端编辑须确认接管。局域网内也可在设置里开启「设备互联」扫码直连。
- **灵活的模型与账号体系**：在线模型统一经模型网关调用，支持 Coda 账号（积分制，可在线充值）与合作站点账号，不同账号体系的积分与数据严格独立、不合并；桌面端还支持离线模式接入自己的模型供应商。

### 获取与平台支持

推荐直接从官网 **[codabot.app](https://codabot.app/#download)** 下载（始终指向最新更新源），或在 **[GitHub Releases](https://github.com/ZASENJC/codabot/releases)** 获取安装包：

| 平台 | 支持规格 | 说明 |
| --- | --- | --- |
| **macOS** | Apple Silicon（M 系列芯片），不支持 Intel | 当前主要开发与实测平台；提供 `.dmg` 安装包（`Coda Bot.app`） |
| **Windows** | 64 位（x64）安装包 | 发布链路内置启动检查，尚未完成全量验收 |
| **Linux** | 64 位（x64）DEB / RPM / Flatpak | 尚未完成全量验收 |
| **Android** | ARM64，Android 8 及以上 | 手机本机提供 Coda 对话与媒体创作，或连接电脑使用，详见 [Android 说明](./apps/desktop/mobile/readme.md) |
| **线上 Web** | 桌面或手机浏览器 | 提供 Coda Cloud 轻量会话与跨端接力入口（不含 Work / Harness / Science） |

<details>
<summary>内测版首次打开被系统拦截？点此查看各平台放行方式</summary>

- **macOS**：将 `Coda Bot.app` 拖入「应用程序」后，如提示“已损坏”或“无法验证开发者”，在终端执行：
  ```sh
  xattr -dr com.apple.quarantine "/Applications/Coda Bot.app"
  ```
- **Windows**：若出现 SmartScreen 蓝色提示，点击「更多信息」→「仍要运行」。
- **Linux（Ubuntu / Debian）**：在下载目录执行 `sudo apt install ./coda-*-linux-x64.deb`（Fedora 使用 `dnf`，或使用 Flatpak）。
- **Android**：下载 APK 后允许浏览器「安装未知应用」。

</details>

> **验证边界说明**：目前主要在 **macOS（Apple Silicon）** 上开发和验证；Windows、Linux、Android、正式签名安装包、真实公网 Cloudflare 账号一键部署、真实付费多模态生成以及未列出的平台均不视为已通过完整验收。

- **日常教程**：查看 [使用教程](https://qcn7xdsqgc4z.feishu.cn/docx/RXFqdgR2Xo0dXZxGfd0cZCGgnwf) 了解对话、画布与工作流示例。
- **反馈与交流**：在 [GitHub Issues](https://github.com/ZASENJC/codabot/issues) 提交问题，或加入 QQ 交流群 `1131025199`。

---

## 面向开发者

### 全仓系统架构

客户端（Tauri 2 桌面与 Android）已全面收敛为 **单 Rust 宿主架构**，运行时零 Bun 依赖，构建期 `build.rs` 亦通过纯 Rust `coda-bundler`（`oxc`）消除了对 Bun 的调用；云端四大核心与独立边缘 Workers 继续采用 Bun / TypeScript / Cloudflare Workers，各应用之间严禁直接穿透源码导入。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/devArchitectureDark.png" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/assets/readme/devArchitectureLight.png" />
    <img alt="Coda 全仓系统架构：客户端单 Rust 宿主与云端服务解耦" src="./docs/assets/readme/devArchitectureLight.png" width="100%" />
  </picture>
</p>

### 回合调度、统一工具化与安全红线

Coda 在工程上坚持三条不可违背的架构红线：

1. **一份工具实现，多处统一对接**：16 个原生内置工具组（`crates/codaRuntime/src/builtinTools/`）、自定义 v2 工具插件（QuickJS + `@coda/host` C1 门禁）与业务能力只写一份实现，统一经 `ToolCatalog` 同时供给 Coda、内置 Agent（Work / Harness / Science）与对外 MCP（`/mcp` 与 stdio）。
2. **全链路强制策略审查**：每次工具调用都经过编译期内嵌至 `codaPluginHost` 的 `@coda/bot` `reviewToolCall()` 审查，高风险操作经 NDJSON 推授权卡等待主人签发一次性 `TurnApproval`，硬性禁止项在任何模式及外部 MCP 下都不放行。
3. **凭据隔离与单一权威锁**：明文凭据与 TLS 私钥绝不出 Rust `codaCore`（不提供 `getToken`，钥匙串异常直接报 503/401 不降级）；所有受管文件写入走唯一 `WriteQueue` 三态锁（`Read` / `Write` / `Owner` + 会话 SHA-256 CAS），工程占用由 `Leases` + `.coda/lease.json` 跨进程／跨独立 App 互斥。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/agentTurnFlowDark.png" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/assets/readme/agentTurnFlowLight.png" />
    <img alt="Agent 回合调度、reviewToolCall 审查与凭据隔离链路" src="./docs/assets/readme/agentTurnFlowLight.png" width="100%" />
  </picture>
</p>

### Monorepo 代码导航

| 你想了解或修改的内容 | 核心目录与说明 |
| --- | --- |
| **Tauri 2 桌面外壳与组合根** | [`apps/desktop/shell`](./apps/desktop/shell/readme.md)（`src/native.rs` 唯一组合根、窗口与更新交接、按 `CODA_APP_PRODUCT` 组装独立 App） |
| **客户端统一前端（Vue 3）** | [`apps/desktop/web`](./apps/desktop/web/readme.md)（Coda 本体、`components/ui/` 自有原语、`components/builtinTools/` 懒加载组件与模块桥） |
| **三大独立产品前端包** | [`packages/workbench`](./packages/workbench/readme.md)（Work）· [`packages/harness`](./packages/harness/readme.md)（Harness）· [`packages/science`](./packages/science/readme.md)（Science） |
| **Android 移动端壳** | [`apps/desktop/mobile`](./apps/desktop/mobile/readme.md) + [`crates/codaMobile`](./crates/codaMobile/readme.md)（Kotlin 前台服务 + 进程内单 Rust 宿主） |
| **客户端 Rust 核心（11 Crates）** | [`crates/`](./crates/readme.md)：`codaCore`（底座与钥匙串）、`codaRuntime`（310 路由与 16 原生工具组）、`codaKernel`（嵌入 `codacli`）、`codaPluginHost`（QuickJS）、`codaHost`（C1 门禁）、`codaContracts`、`codaBundler`（`oxc`）、`codaWork`、`codaHarness`、`codaScience`、`codaMobile` |
| **Bot 策略与跨语言契约** | [`packages/bot`](./packages/bot/readme.md)（纯策略与 `reviewToolCall()`）、[`packages/contracts`](./packages/contracts/readme.md)（C1–C4 Zod 源与生成脚本）、[`packages/tokens`](./packages/tokens/readme.md)（v2.0 设计语义 Token 真值） |
| **插件脚手架与内置集合** | 自定义 v2 工具 [`toolScaffold`](./packages/toolScaffold/readme.md) + [`host`](./packages/host/readme.md)；9 个画布节点 [`nodes`](./packages/nodes/readme.md)；5 个文档扩展 [`ext`](./packages/ext/readme.md)；团队 [`teams`](./packages/teams/readme.md)；技能 [`skills`](./packages/skills/readme.md) |
| **云端四大核心与边缘 Workers** | [`apps/sso`](./apps/sso/readme.md)（三租户身份与计费）、[`apps/gateway`](./apps/gateway/readme.md)（模型网关）、[`apps/lite`](./apps/lite/readme.md)（线上 Web BFF）、[`apps/relay`](./apps/relay/readme.md)、[`apps/site`](./apps/site/readme.md)、[`apps/workspace`](./apps/workspace/readme.md)（自建协作空间 Worker）、[`apps/feedback`](./apps/feedback/readme.md)、[`apps/telemetry`](./apps/telemetry/readme.md) |

### 快速开始（本地开发与构建）

**前置环境**：Git、Rust 工具链（Edition 2024）以及与根目录 [`package.json`](./package.json) `packageManager` 一致的 **Bun 1.4.4**（客户端运行时已去 Bun，Bun 目前用于工作区依赖、部分构建脚本与云端服务端）。平台额外依赖：

- **macOS arm64**：Xcode Command Line Tools
- **Windows x64**：MSVC C++ 构建工具与 WebView2
- **Linux x64**：GTK 与 WebKitGTK 4.1
- **音频 WASM（构建节点时）**：`rustup target add wasm32-unknown-unknown` 与 `wasm-bindgen-cli 0.2.105`

```sh
git clone https://github.com/ZASENJC/codabot.git
cd codabot
bun install --frozen-lockfile
bun run dev:plugins   # 首次或修改节点 / 扩展 / 团队插件后执行
bun run dev           # 启动单个 Rust 宿主 (cargo run) + Vite 热更新窗口
```

**常用命令速查**（均在仓库根目录执行）：

| 命令 | 说明 |
| --- | --- |
| `bun run dev` / `dev:desktop` / `dev:server` | 同一入口：从源码启动 Tauri 2 单 Rust 宿主并连接 Vite 前端热更新（数据默认在 `.tauriDev/`，可用 `CODA_DEV_ROOT` 切换） |
| `cargo check --workspace --locked` | 检查全部 12 个 Cargo workspace 成员（11 crates + `coda-desktop`） |
| `cargo clippy --workspace --locked` | 运行 Rust 静态 lint 检查 |
| `bun run typecheck` | 运行全仓 `@coda/*` TypeScript / Vue 类型检查 |
| `bun run build` / `build:desktop` | 组装当前平台 Tauri 应用（macOS 同时生成 DMG；可通过 `CODA_APP_PRODUCT=work\|harness\|science` 构建独立桌面 App） |
| `bun run package` / `package:desktop` | 经 `scripts/release.ts --packageOnly` 生成当前平台安装包 |
| `bun run dev:cloudSso` / `dev:gateway` / `dev:liteServer` | 分别启动云端 SSO、模型网关与线上 Web 后端开发服务 |

> 升级提示：旧 Electrobun 版及旧布局（v1）用户请手动覆盖安装新版 Tauri 布局 2 安装包。客户端构建脚本正按 [`docs/nativeToolsAndRustBuildDesign.md`](./docs/nativeToolsAndRustBuildDesign.md)（R4–R5）推进纯 Rust `cargo xtask` 迁移，请勿在客户端代码与脚本中新增 `Bun.*` 依赖。

### 扩展与二次开发入口

- **新增客户端内置工具**：一律写在 `crates/codaRuntime/src/builtinTools/`，专属 `.vue` 卡片或配置面板放 `apps/desktop/web/src/components/builtinTools/` 按需懒加载（严禁在 `packages/tools/*` 新建 TS 工具包），并登记到 `packages/bot` 的 `reviewToolCall()`。
- **编写自定义 v2 工具插件**：基于 [`packages/toolScaffold`](./packages/toolScaffold/readme.md) 与 [`packages/host`](./packages/host/readme.md) 构建单文件 ESM `.tool.js`，在 `codaPluginHost` QuickJS 沙箱中运行。
- **扩展画布节点 / 文档预览 / 团队 / 技能**：分别参考 [`nodeScaffold`](./packages/nodeScaffold/readme.md)、[`extScaffold`](./packages/extScaffold/readme.md)、[`teamScaffold`](./packages/teamScaffold/readme.md) 与 [`skills`](./packages/skills/readme.md)。

### 必读权威文档

动手改代码前，请务必先按 **[文档地图](./docs/docMap.md)** 阅读对应领域的唯一权威文档：

| 类别 | 权威文档 | 核心内容 |
| --- | --- | --- |
| **全仓唯一总纲** | [AGENTS.md](./AGENTS.md) | 文档先行与实时同步、小驼峰命名、四大核心与模块边界、权限审查、桌面落地与审查轮次 |
| **阅读导航** | [文档地图](./docs/docMap.md) · [文档目录](./docs/readme.md) | 按任务类型确定必读清单；全仓 `apps/`、`crates/`、`packages/` 索引 |
| **Rust 与插件白皮书** | [开发者规则与架构白皮书](./docs/developerWhitepaper.md) | 客户端 Rust 模块边界、C1–C4 跨语言契约、构建期内嵌同步清单与全类型插件规范 |
| **产品与视觉规范** | [产品系列与模块架构](./docs/productFamily.md) · [Coda 设计规范 v2.0](./docs/designSystem.md) | 产品 ID 与代码归属、模块下载/验签/独立 App 规则；暖纸/Flexoki Black/油墨红视觉与零 Emoji 规范 |
| **云端身份与网关** | [Cloud SSO 规则](./docs/cloudSso.md) · [SSO / Gateway 架构设计](./docs/codaSsoGatewayUnifiedDesign.md) | 三租户 OIDC、积分账本、19 协议模型网关与合作站点协议 |
| **开发、全景与协作** | [开发与扩展指南](./docs/development.md) · [项目地图](./docs/projectMap.md) · [贡献指南](./CONTRIBUTING.md) | 源码运行、打包与双发布链路、全仓全景快照与 PR 提交流程 |

---

## 许可证

本项目采用 [MIT 许可证](./LICENSE)。第三方依赖、字体与素材遵循各自的许可与版权声明。
