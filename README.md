<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/heroBannerDark.png" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/assets/readme/heroBannerLight.png" />
    <img alt="Coda Bot — 和它说，或者自己来。全平台个人 Agent 家族" src="./docs/assets/readme/heroBannerLight.png" width="100%" />
  </picture>
</p>

<p align="center">
  <strong>装在你自己设备上的开源个人 Agent 家族，MIT 许可。</strong><br />
  在 <strong>Coda Bot</strong> 里按需使用 Work、Harness、Science 与 News，或按用途独立构建 <strong>Coda for Work</strong>、<strong>Coda Harness</strong>、<strong>Coda for Science</strong>。三款独立桌面应用共用 Rust 核心，分别拥有自己的应用标识和入口。各平台发行与验证情况见下方产品表。
</p>

<p align="center">
  <a href="https://codabot.app/#download">下载客户端</a> ·
  <a href="#面向用户">面向用户</a> ·
  <a href="#面向插件与扩展开发者">插件与扩展开发</a> ·
  <a href="#面向参与共建的开发者">参与 Coda 共建</a> ·
  <a href="https://qcn7xdsqgc4z.feishu.cn/docx/RXFqdgR2Xo0dXZxGfd0cZCGgnwf">使用教程</a> ·
  <a href="./docs/readme.md">文档目录</a> ·
  <a href="./CONTRIBUTING.md">贡献指南</a> ·
  <a href="./SECURITY.md">安全策略</a> ·
  <a href="./LICENSE">MIT 许可</a>
</p>

---

## 面向用户

### 一个应用，四种工作方式

Coda 是以 **Coda Bot** 为主体的模块化产品家族。桌面端可在 **「设置 → 模块」** 按需下载、开关或删除 Work、Harness 与 Science 模块（并支持开关桌面内置的 Coda News 模块），共用自研 `codacli` 内核并支持组装为独立桌面 App。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/productFamilyDark.png" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/assets/readme/productFamilyLight.png" />
    <img alt="Coda 产品系列：Coda Bot、Coda for Work、Coda Harness、Coda for Science" src="./docs/assets/readme/productFamilyLight.png" width="100%" />
  </picture>
</p>

| 产品 | 定位与核心能力 | 运行形态与现状 |
| --- | --- | --- |
| **Coda Bot** | 全平台个人 Agent（主应用）。支持查资料、处理文件、操控浏览器、定时巡检与多角色群聊协作。 | 桌面、Android、[原生 iOS / iPadOS](./apps/ios/readme.md) 与线上 Web（Web 提供 Coda Cloud 轻量会话与跨端接力） |
| **Coda for Work** | 节点画布工作台与团队协作空间，串联文本/图片/视频/配音/音乐创作、TODO、在线文档、运维知识库（含审稿箱与 MCP）及调研表。在工作台切换到「文件」可查看和编辑本地 Word、Excel、PDF 与 PPT。 | 桌面模块（`/work`、`/workbench`、`/workspace`），支持离线 SQLite 与自建 Cloudflare Worker（`apps/workspace`）；公网 CF 一键部署待进一步验收 |
| **Coda Harness** | 面向专业开发者与 vibe coding 用户的编程 Agent，支持独立全屏与终端 CLI（`coda`）。 | 桌面模块（`/harness`）与 Release CLI 归档；独立桌面 App 构建底座已就绪；远程 VPS 侧边栏、远程联调、[远程终端会话视图](./docs/harnessTermViewDesign.md)（Claude Code、Codex、Antigravity）、会话指令与本机外部内核（`agy`、`dsh`、[Codex](./docs/harnessCodexDesign.md)），部分平台与真实 VPS 待实机复验 |
| **Coda for Science** | 科研论文独立工作区：聚合公开学术信源与本地 Zotero 只读桥接、OCR 审校、多模型圆桌讨论及可溯源科研绘图。 | 桌面模块（`/science`）与 macOS arm64 独立 App 已落地；付费多模态生成与 Win / Linux 独立安装包验收中 |
| **Coda News** | 面向 AI 编程间隙的科技/AI 资讯、早晚报刊物、三口吻按需 AI 锐评、双语对照阅读器与 Harness 脉搏守望联动。 | 桌面内置模块（`/news` 与可拖到左右两侧的伴随抽屉 `Cmd/Ctrl+Shift+N`），由 `apps/news` 公开只读聚合 + 本地 SQLite/RSS 混合驱动；`askCoda` / `sendToHarness` 严格只预填不发送 |

> **模块说明**：关闭模块仅隐藏入口（已下载的 Work / Science 后台能力仍可供 Coda 调用）；删除模块只移除前端包，本地工程、会话与配置完整保留。详见 [产品系列与模块架构](./docs/productFamily.md)。

### 交给它，也放心

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/trustBoundaryDark.png" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/assets/readme/trustBoundaryLight.png" />
    <img alt="Coda 三层安全审查与本机数据主权" src="./docs/assets/readme/trustBoundaryLight.png" width="100%" />
  </picture>
</p>

- **分级权限审查**：每次工具调用均经本地策略审查；危险操作直接拒绝，高风险操作（删除保护、插件能力授权、云端部署）强制弹授权卡，媒体生成首次需选模；其余按「自动 / 每次询问 / 完全访问」控制，无人值守定时任务拒绝需授权操作（详见 [Bot 权限与运行说明](./docs/botMode.md)）。
- **手机和电脑接续对话**。iPhone 或 iPad 可独立使用 Bot。绑定[主工作机](./docs/botContinuity.md)后，手机与电脑可合并单聊、群聊和附件。选择电脑执行时，还可使用电脑上的 [Codex 或 Antigravity](./docs/botLocalKernelsDesign.md)。
- **本地数据主权**：本机对话（桌面、Android、iOS / iPadOS）与跨端接力的工程、会话和记忆留在本地；线上 Web（Coda Cloud）为独立云端会话，正文加密存储，生成结果 24 小时自动清理（详见 [跨端工程交接](./docs/crossDeviceHandoff.md)）。
- **推理与记忆请求去向**：推理与向量索引请求仅发往所选服务（在线网关或本机/内网自定义供应商）；未选用向量模型（或向量模型不可用）时，对话记忆检索回退本地关键词（详见 [记忆系统](./docs/memoryAndContext.md)）。
- **系统钥匙串保管凭据**：账号令牌、离线模型 API Key 与局域网私钥由系统钥匙串保管，不落明文配置或日志；从旧版升级保留的历史备份文件在手动清理前仍留在数据目录，切勿直接对外分享（详见 [架构白皮书](./docs/developerWhitepaper.md)）。
- **在线网关或离线自带 Key（BYOK）**：支持登录账号使用统一网关，也可完全离线接入 OpenAI `/v1` 兼容接口（如 Ollama）或 Anthropic Messages；桌面登录后账号接力默认开启，普通设备可在「设备互联」中关闭，主工作区保持开启。局域网配对和远程桌面控制另行设置，详见[跨端交接](docs/crossDeviceHandoff.md#4-跨端接力)。

### 下载安装与平台支持

推荐从官网 **[codabot.app](https://codabot.app/#download)** 或 **[GitHub Releases](https://github.com/ZASENJC/codabot/releases)** 下载对应安装包：

| 平台 | 支持规格 | 说明 |
| --- | --- | --- |
| **macOS** | Apple Silicon（不支持 Intel） | 主要开发与实测平台；提供 `.dmg` 安装包（`Coda Bot.app`） |
| **Windows** | 64 位（x64）安装包 | 发布链路内置启动检查，尚未完成全量验收 |
| **Linux** | 64 位（x64）DEB / RPM / Flatpak | 尚未完成全量验收 |
| **iOS / iPadOS** | 26 及以上 | [原生工程与本地签名导出](./apps/ios/readme.md)，支持本机 Bot 和电脑接力，跨设备联验待完成 |
| **Android** | ARM64，Android 8 及以上 | 卡牌舞台 MVP 支持本机 Coda 对话，亦可连接电脑使用，见 [Android 说明](./apps/desktop/mobile/readme.md) |
| **线上 Web** | 桌面或手机浏览器 | 提供 Coda Cloud 轻量会话与跨端接力入口（不含 Work / Harness / Science / News） |

<details>
<summary>首次打开拦截放行与旧版升级说明</summary>

- **macOS**：拖入「应用程序」后若提示无法验证，执行 `xattr -dr com.apple.quarantine "/Applications/Coda Bot.app"`。
- **Windows**：出现 SmartScreen 提示时点击「更多信息」→「仍要运行」。
- **Linux**：执行 `sudo apt install ./coda-*-linux-x64.deb`（或对应 `dnf` / Flatpak 包）。
- **Android**：下载 APK 后允许系统提示的「安装未知应用」。
- **升级提示**：现行 Tauri 桌面版支持应用内自动更新及覆盖安装（保留数据与工作区）；从早期 Electrobun 旧版跨引擎升级无法自动更新，请先卸载旧版（保留用户数据）再安装完整 Tauri 包。

</details>

> **验证边界**：当前主要在 **macOS（Apple Silicon）** 验证；Windows、Linux、Android、正式代码签名包、真实公网 Cloudflare 一键部署及真实付费多模态生成均尚未完成全量验收。

- **使用教程**：[在线使用教程](https://qcn7xdsqgc4z.feishu.cn/docx/RXFqdgR2Xo0dXZxGfd0cZCGgnwf)
- **反馈与交流**：[GitHub Issues](https://github.com/ZASENJC/codabot/issues) · QQ 交流群 `1131025199` · 安全漏洞请按 [安全策略](./SECURITY.md) 私下报告

---

## 面向插件与扩展开发者

Coda 提供六条可扩展路径，支持独立构建、本地导入或通过协议分发复用：

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/pluginEcosystemDark.png" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/assets/readme/pluginEcosystemLight.png" />
    <img alt="Coda 插件与扩展生态：六条扩展路径与统一安全门禁" src="./docs/assets/readme/pluginEcosystemLight.png" width="100%" />
  </picture>
</p>

### 六条扩展路径一览

| 扩展类型 | 产物格式 | 运行位置与沙箱 | 脚手架 / 入口 | 适用场景 |
| --- | --- | --- | --- | --- |
| **自定义 v2 工具插件** | 单文件 `.tool.js`（ESM） | 后端 QuickJS + Rust `codaHost` 门禁；可选 Vue 前端卡片运行于宿主页面 | [`@coda/tools-scaffold`](./packages/toolScaffold/readme.md) · [`@coda/host`](./packages/host/readme.md) | 接入外部 API、自定义工具，支持用 `pluginBuilder` 对话生成 |
| **Work 画布节点** | `.umd.js` | Work 画布页面（Vue 3 + Vue Flow） | [`@coda/nodes-scaffold`](./packages/nodeScaffold/readme.md) · [`@coda/node-shared`](./packages/nodeShared/readme.md) · [示例](./packages/nodes/readme.md) | 新增创作积木（支持 `ai.generate()` / `ffmpeg()`），自动开放给 Agent |
| **文档与文件扩展** | `ext-*.umd.js` | Work 文档页（Dockview） | [`@coda/ext-scaffold`](./packages/extScaffold/readme.md) · `bun run create:ext` · [示例](./packages/ext/readme.md) | 为指定文件后缀新增自定义预览器或编辑器 |
| **多角色 Agent 团队** | `.agent.zip` | 桌面 `codaRuntime::delegation` | [`@coda/teams-scaffold`](./packages/teamScaffold/readme.md) · [示例](./packages/teams/readme.md) | 用 `team.json` + Markdown 编排多成员角色与委派图 |
| **工作流技能包** | `SKILL.md` + `references/` | 全局 `data/skills/` 或工作区 `skill/` | [`packages/skills`](./packages/skills/readme.md) | 零代码编写领域 SOP、提示词约定与多步编排 |
| **MCP 双向互联** | stdio / HTTP / SSE | 客户端 `McpClients` / 对外 `McpHost` | [`crates/codaRuntime`](./crates/codaRuntime/readme.md) · [MCP 指南](./docs/workspaceMcpGuide.md) | 接入外部 MCP 服务，或对外暴露 Coda 能力（`/mcp` / `--coda-mcp-stdio`） |

> 贡献桌面**内置核心工具**请直接用原生 Rust 编写于 `crates/codaRuntime/src/builtinTools/`，配套 UI 懒加载组件放于 `apps/desktop/web/src/components/builtinTools/`。

### 5 分钟上手示例

<details>
<summary><strong>示例 A：最小自定义 v2 工具插件（QuickJS + <code>@coda/host</code>）</strong></summary>

自定义 v2 工具插件是单文件 ESM，唯一允许的外部导入为 `@coda/host`（不依赖 `node:*` 或 `bun:*`），参数使用标准 JSON Schema：

```ts
// src/v2.ts
import { call } from "@coda/host";
import type { ToolPluginV2 } from "@coda/tools-scaffold/runtime";

const plugin: ToolPluginV2 = {
  createTools() {
    return [{
      name: "helloNote",
      description: "向插件私有 KV 写入或读取一条笔记。",
      parameters: {
        type: "object",
        properties: { text: { type: "string", minLength: 1, maxLength: 500 } },
        required: ["text"],
        additionalProperties: false,
      },
      async execute(args, signal) {
        signal.throwIfAborted();
        const prev = await call("kv.get", { key: "lastNote" }, signal);
        const previousText = prev.state === "found" ? String(prev.value) : "无";
        await call("kv.set", { key: "lastNote", value: String(args.text) }, signal);
        return {
          content: [{ type: "text", text: `已保存笔记，上一条记录：${previousText}` }],
          details: { hadPrevious: prev.state === "found" },
        };
      },
    }];
  },
};

export default plugin;
```

该示例调用了 `kv.get` / `kv.set`，配套 `buildV2.ts` 需显式声明 `capabilities: { kv: true }`：

```ts
// buildV2.ts（插件目录下另需 package.json 提供 SemVer 2.0.0 的 version）
import { createToolConfig } from "@coda/tools-scaffold";

await createToolConfig({
  name: "helloNote",
  displayName: "笔记工具",
  description: "向插件私有 KV 写入或读取一条笔记。",
  entry: "src/v2.ts",
  capabilities: { kv: true },
}, import.meta.url);
```

> 声明非空宿主能力（如 `capabilities.kv: true`）的插件须通过对话内 `pluginBuilder` 弹出授权卡确认安装，完整规范见 [`packages/toolScaffold/readme.md`](./packages/toolScaffold/readme.md) 与 [架构白皮书](./docs/developerWhitepaper.md)。

</details>

<details>
<summary><strong>示例 B：一条命令生成自定义文档扩展（<code>ext-*</code>）</strong></summary>

```sh
bun run create:ext myViewer
bun install
bun run --cwd packages/ext/myViewer typecheck
bun run --cwd packages/ext/myViewer build
```

生成的 `build/ext/ext-myViewer.umd.js` 可在「设置 → 插件与 MCP」导入安装，详见 [`packages/extScaffold/readme.md`](./packages/extScaffold/readme.md)。

</details>

### 插件清单、安全门禁与分发方式

- **静态清单与版本保护**：首行元数据清单在扫描时不执行插件代码；非强制覆盖升级必须满足严格 SemVer 2.0.0 递增。
- **沙箱与前端同源边界**：自定义 v2 工具后端 `.tool.js` 运行于 QuickJS 沙箱并受 Rust `codaHost` C1 实时能力门禁约束，外部凭据须经钥匙串绑定而非存入普通配置；附带的 Vue 前端卡片/面板、画布节点与文件扩展直接以宿主同源权限运行于页面，安装第三方包前请务必核验来源或代码。
- **安装与分发**：支持「设置 → 插件与 MCP」本地导入或 `coda://install` 协议二次确认安装；声明额外宿主能力的自定义 v2 工具插件须经对话内 `pluginBuilder` 弹出主人授权卡确认安装（详见 [架构白皮书](./docs/developerWhitepaper.md) · [开发与扩展指南](./docs/development.md)）。

---

## 面向参与共建的开发者

### 全仓系统架构

客户端（Tauri 2 桌面、Android 和原生 iOS）全面收敛为**单 Rust 宿主架构**：运行时零 Bun 依赖，编译期由纯 Rust `coda-bundler`（基于 `oxc`）完成转译与内嵌；线上 Web 与边缘 Cloudflare Workers 独立部署，各应用间严禁穿透源码导入。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/devArchitectureDark.png" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/assets/readme/devArchitectureLight.png" />
    <img alt="Coda 全仓系统架构：客户端单 Rust 宿主与可选云端服务解耦" src="./docs/assets/readme/devArchitectureLight.png" width="100%" />
  </picture>
</p>

### 核心工程红线

1. **一份工具实现，多处统一对接**：原生内置工具、自定义 v2 插件与业务能力只写一份实现，经 `ToolCatalog` 同时供给 Coda、Work / Harness / Science Agent 与对外 MCP。
2. **全链路强制策略审查**：每次工具调用均经过内嵌策略 `reviewToolCall()` 审查，高风险操作挂起等待主人授权，硬性禁止项在任何模式及外部 MCP 下都不放行。
3. **凭据隔离与单一权威锁**：明文凭据与 TLS 私钥绝不出 Rust `codaCore`；受管文件写入走唯一 `WriteQueue` 三态锁 + 会话 SHA-256 CAS，工程占用由 `Leases` 跨进程／跨独立 App 互斥。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/agentTurnFlowDark.png" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/assets/readme/agentTurnFlowLight.png" />
    <img alt="Agent 回合调度、reviewToolCall 审查与凭据隔离链路" src="./docs/assets/readme/agentTurnFlowLight.png" width="100%" />
  </picture>
</p>

### Monorepo 代码导航

| 模块 | 核心目录与说明 |
| --- | --- |
| **Tauri 2 桌面外壳** | [`apps/desktop/shell`](./apps/desktop/shell/readme.md)（组合根、窗口、更新交接与独立 App 组装） |
| **客户端统一前端** | [`apps/desktop/web`](./apps/desktop/web/readme.md)（Vue 3 前端、自有 UI 原语、内置工具懒加载组件） |
| **产品前端模块** | [`packages/workbench`](./packages/workbench/readme.md)（Work）· [`packages/harness`](./packages/harness/readme.md)（Harness）· [`packages/science`](./packages/science/readme.md)（Science）· [`packages/news`](./packages/news/readme.md)（News） |
| **iOS / iPadOS** | [Swift / UIKit](./apps/ios/readme.md) · [Rust 静态库](./apps/ios/src/lib.rs) · [执行设备与同步](./docs/projectMap.md#从页面到执行设备) |
| **Android 移动端壳** | [`apps/desktop/mobile`](./apps/desktop/mobile/readme.md) · [`crates/codaMobile`](./crates/codaMobile/readme.md)（Kotlin 前台服务 + 进程内 Rust 宿主） |
| **客户端 Rust 核心** | [`crates/`](./crates/readme.md)（内核、插件宿主、原生文档、新闻、远控媒体与远端助手等）。用 `bun run map --crates` 查本地依赖，`bun run map --routes` 查前端登记路由及实现文件 |
| **策略、契约与 Token** | [`packages/bot`](./packages/bot/readme.md) · [`packages/contracts`](./packages/contracts/readme.md) · [`packages/tokens`](./packages/tokens/readme.md) |
| **插件脚手架与内置集合** | [`toolScaffold`](./packages/toolScaffold/readme.md) · [`host`](./packages/host/readme.md) · [`nodes`](./packages/nodes/readme.md) · [`ext`](./packages/ext/readme.md) · [`teams`](./packages/teams/readme.md) · [`skills`](./packages/skills/readme.md) |
| **线上 Web 与边缘 Workers** | [`apps/lite`](./apps/lite/readme.md) · [`apps/relay`](./apps/relay/readme.md) · [`apps/workspace`](./apps/workspace/readme.md) · [`apps/news`](./apps/news/readme.md) · [`apps/site`](./apps/site/readme.md) · [`apps/feedback`](./apps/feedback/readme.md) · [`apps/telemetry`](./apps/telemetry/readme.md) |

### 本地开发快速开始

前置环境：Git、Rust 工具链（Edition 2024）与 **Bun 1.4.4**（客户端运行时已零 Bun；Bun 用于工作区依赖与构建脚本）。各平台编译依赖详见 [贡献指南](./CONTRIBUTING.md)。

```sh
git clone https://github.com/ZASENJC/codabot.git
cd codabot
bun install --frozen-lockfile
bun run dev:plugins   # 首次拉取或修改节点 / 扩展 / 团队插件后执行
bun run dev           # 启动单 Rust 宿主 (cargo run) + Vite 前端热更新
```

> **零云端依赖本地联调**：开发数据默认隔离在 `.tauriDev/`（可用 `CODA_DEV_ROOT` 切换），直接在「设置 → 模型供应商」离线填入 OpenAI `/v1` 兼容端点或 Anthropic Messages 端点即可跑通全流程。

**常用命令速查**（完整列表见 [贡献指南](./CONTRIBUTING.md) 与 [开发与扩展指南](./docs/development.md)）：

| 命令 | 说明 |
| --- | --- |
| `bun run dev` | 启动 Tauri 2 单 Rust 宿主并连接 Vite 热更新 |
| `cargo check --workspace --locked` | 检查全部 15 个 Cargo workspace 成员 |
| `cargo clippy --workspace --locked` | 运行 Rust 静态 lint 检查 |
| `bun run typecheck` | 运行全仓 TypeScript / Vue 类型检查 |
| `bun run build` | 组装当前平台 Tauri 应用（可设 `CODA_APP_PRODUCT` 构建独立 App） |
| `bun run create:ext <name>` | 创建新的工作区文档扩展子包 |

### 参与贡献与工程约定

欢迎通过 Issue 与 Pull Request 参与共建（请先阅读 [行为准则](./CODE_OF_CONDUCT.md) 与 [贡献指南](./CONTRIBUTING.md)）：

1. **文档先行、实时同步**：改动前先按 [文档地图](./docs/docMap.md) 阅读规范与目录文档，并在同一 PR 中同步更新受影响文档。
2. **命名与视觉统一**：自有变量、函数、**新建文件与文件夹**、Vue 模板标签与属性一律使用小驼峰；界面严禁 Emoji，统一使用 `@coda/tokens` 与 Tabler 图标（见 [设计规范 v3.0](./docs/designSystem.md)）。
3. **客户端 Rust 优先**：新增客户端后端与内置工具统一写在 `crates/*` 并同步登记策略审查，严禁在客户端新增 `Bun.*` / `bun:*` 依赖。
4. **验证与测试边界**：本仓库不新增自动化测试文件，请在 PR 中如实记录所执行的检查、构建与手动验证结果及未覆盖边界。
5. **严格脱敏提交**：严禁提交密钥、令牌、本机路径、私有服务配置或真实用户数据。

### 必读权威文档

| 类别 | 权威文档 | 核心内容 |
| --- | --- | --- |
| **全仓唯一总纲** | [AGENTS.md](./AGENTS.md) | 文档同步、小驼峰命名、模块边界、权限审查与公开仓库内容边界 |
| **按功能找源码** | [功能架构地图](./docs/featureMap.md) | 在仓库根目录运行 `bun run map 文档保存`，从功能名、API 或文件路径查找实现 |
| **阅读导航** | [文档地图](./docs/docMap.md) · [文档目录](./docs/readme.md) | 按任务类型确定必读清单；全仓目录总索引 |
| **Rust 与插件白皮书** | [开发者规则与架构白皮书](./docs/developerWhitepaper.md) | 客户端 Rust 边界、C1–C4 跨语言契约与全类型插件规范 |
| **产品与视觉规范** | [产品系列与模块架构](./docs/productFamily.md) · [Coda 设计规范 v3.0](./docs/designSystem.md) | 产品归属与独立 App 规则；前端视觉与零 Emoji 规范 |
| **开发、全景与协作** | [开发与扩展指南](./docs/development.md) · [项目地图](./docs/projectMap.md) · [贡献指南](./CONTRIBUTING.md) | 源码运行、发布链路、架构全景与 PR 规范 |

---

## 许可证

本项目采用 [MIT 许可证](./LICENSE)。第三方依赖、字体与素材遵循各自的许可与版权声明。
