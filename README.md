<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/heroBannerDark.png" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/assets/readme/heroBannerLight.png" />
    <img alt="Coda Bot — 和它说，或者自己来。全平台个人 Agent 家族" src="./docs/assets/readme/heroBannerLight.png" width="100%" />
  </picture>
</p>

<p align="center">
  <strong>装在你自己设备上的开源个人 Agent 家族，MIT 许可。</strong><br />
  单 Rust 宿主、本地数据主权、全链路权限审查；以 <strong>Coda Bot</strong> 为主体，按需装入 <strong>Work</strong>、<strong>Harness</strong> 与 <strong>Science</strong> 模块，在一个应用里完成对话、多模态创作、编程与科研。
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

| 如果你是…… | 建议先看 |
| --- | --- |
| **普通用户、创作者、科研与协作团队** | 跳转到 [面向用户](#面向用户)：了解四大产品模块、离线自带 Key 与在线模型、安全审查机制、各平台下载与上手方式。 |
| **插件作者与工作流定制者** | 跳转到 [面向插件与扩展开发者](#面向插件与扩展开发者)：查看六条扩展路径（工具、画布节点、文档扩展、团队、技能、双向 MCP）、最小示例与安全沙箱门禁。 |
| **想参与 Coda 源码共建的开发者** | 跳转到 [面向参与共建的开发者](#面向参与共建的开发者)：查看单 Rust 宿主架构、安全红线、Monorepo 导航、零云端依赖本地开发与 PR 规范。 |

---

## 面向用户

### 一个应用，四种工作方式

Coda 是以 **Coda Bot** 为主体的模块化产品家族。除 Coda Bot 外，其余三大专业工作区均面向桌面端提供：你可以在 **「设置 → 模块」** 按需下载、开关或删除签名模块，并从左侧一级入口切换（Coda 与 Work 画布等支持后台保活的场景切换时不会中断任务；Science 正在进行单模型或圆桌研讨生成时，离开守卫会提示留在工作区或停止当前生成后再离开）；所有产品共用同一自研 Agent 内核 `codacli` 与桌面底座，也支持组装为独立桌面 App。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/productFamilyDark.png" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/assets/readme/productFamilyLight.png" />
    <img alt="Coda 产品系列：Coda Bot、Coda for Work、Coda Harness、Coda for Science" src="./docs/assets/readme/productFamilyLight.png" width="100%" />
  </picture>
</p>

| 产品 | 定位与核心能力 | 运行形态与现状 |
| --- | --- | --- |
| **Coda Bot** | 全平台个人 Agent（主应用）。自然语言查资料、处理文件、操作浏览器与定时巡检，支持创建多位不同人设的 Coda 拉群协作；内置分级权限审查与授权确认机制。 | 桌面、Android 与线上 Web（线上 Web 提供 Coda Cloud 轻量会话与跨端接力入口） |
| **Coda for Work** | 节点画布工作台 + 团队协作空间（Workspace）。用画布积木串联文本、图片、视频、配音与音乐创作；协作空间内置 TODO 便签、在线文档、运维知识库（含审稿箱与 MCP）与匿名调研表。 | 桌面模块（`/work`、`/workbench`、`/workspace`），协作空间支持纯离线 SQLite 与自建 Cloudflare Worker（`apps/workspace`）双形态；真实公网 Cloudflare 账号一键部署待进一步验收 |
| **Coda Harness** | 面向专业开发者与 vibe coding 用户的编程 Agent，既可独立全屏编程，也可在 Work 工作区内嵌展开；配套终端 CLI 形态（`coda`）。 | 桌面模块（`/harness`）与 Release 终端 CLI 归档；独立桌面 App 构建底座已就绪 |
| **Coda for Science** | 面向科研工作者的论文独立工作区：聚合公开学术信源与本地 Zotero 只读桥接、系统/多模态 OCR 审校、异构多模型圆桌讨论，以及可溯源科研绘图留痕。 | 桌面模块（`/science`）与原生后端已落地，支持 macOS arm64 独立 App 共存；线上付费多模态模型生成与 Windows / Linux 独立安装包验收持续推进中 |

> **模块说明**：**关闭模块**仅隐藏左侧入口（已下载的 Work / Science 后台能力仍可供 Coda 调用）；**删除模块**只移除前端模块包，本地工程、会话与配置完整保留。详见 [产品系列与模块架构](./docs/productFamily.md)。

### 交给它，也放心

每次工具调用前，Coda 都会经过本地策略引擎（`reviewToolCall()`）与审批链（`TurnApproval`）审查：**硬性禁止项**（如破坏根目录、篡改系统内置插件）在所有模式下均直接拒绝；**始终强制确认项**（如 `bash` 删除保护、授予第三方 v2 插件宿主能力、Cloudflare 协作空间资源部署）在任意交互模式下都必须弹出授权卡由用户显式点选确认，不可经意图复核或「本轮都允许」跳过。此外，消耗算力的媒体生成在存在交互通道与可选媒体模型时，会先经 `TurnApproval::prepare` 触发选模交互（所有权限模式下——含「完全访问」——首次均需由用户选择模型，选中即授权本次生成，同轮已选定同一模型后不再重复询问；无交互通道或无可选媒体模型时照常走权限审查）。其余需授权操作（如通过 QQ 对外发消息、调用外部 MCP 或修改应用配置）按权限模式处理：默认**「自动」模式**放行常规只读与工作区内操作，若主人本轮原话经意图复核（`intent`）确认为明确要求的操作会直接执行而不再弹窗，未获明确指令时再弹授权卡；**「每次询问」模式**不做意图免弹窗，绝大多数工作区外、外部交互或消耗资源的操作均弹窗确认；**「完全访问」模式**直接放行非强制确认的常规与可询问操作。定时任务无人值守时，任何需要授权的操作一律直接拒绝。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/trustBoundaryDark.png" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/assets/readme/trustBoundaryLight.png" />
    <img alt="Coda 三层安全审查与本机数据主权" src="./docs/assets/readme/trustBoundaryLight.png" width="100%" />
  </picture>
</p>

- **数据存储与模型请求边界**：**数据存储**方面——**本机对话（桌面 / Android）**的工程文件夹、对话历史与本地向量记忆保存在你自己的设备上，云端不保存工程副本；**跨端接力**经中继操作已开启接力的本机工程与本机对话，历史与文件仍留在本机；**Coda Cloud 轻量会话（线上 Web）**独立于本机数据，对话与任务正文（提示词、模型回复及任务载荷 `sealed` 列）会在服务端数据库加密保存（用于恢复历史与多轮上下文），用户与工程关联、任务状态、时间戳、请求标识及上游任务 ID 等可查询元数据仍以独立明文列存储，生成结果经私有对象存储短暂中转，创建满 24 小时后由定时任务清理（工程仍有排队或运行中的任务时顺延）。**推理请求去向**方面——**跨端接力**与**线上 Web（Coda Cloud）**只能调用当前登录账号有权限的在线模型网关（不开放离线自定义供应商），提示词及所用会话上下文都会发往在线模型网关；**桌面或 Android 本机对话**选用账号模型时同样发往在线模型网关；选用自建本机或内网自定义供应商时，**当前对话模型的推理请求**留在本机/内网而不经过在线网关。此外，长期记忆的向量模型独立于对话模型配置：已登录账号若同时选用了账号向量模型，后台索引与对话内检索都会把记忆正文或检索词发往在线网关；若改选本机/内网自定义向量模型，当前仅后台补齐向量索引会调用该自定义服务，对话中调用记忆工具查询时仍会退回本地关键词检索。如需避免**向量索引与检索请求**将记忆正文或检索词发往在线网关，须关闭在线向量模型或改选本机/内网自定义向量模型（此时对话查询以本地关键词检索为主）；若当前对话本身仍使用账号模型，会话压缩后的记忆整理（`afterCompaction`）仍会将摘要与候选记忆发往该账号对话模型处理。
- **凭据存入系统钥匙串**：**新版活动凭据**（账号 OIDC 令牌、离线模型 API Key 与局域网证书私钥）均由操作系统钥匙串密封保管（macOS Keychain / Windows Credential Manager / Linux Secret Service / Android KeyStore），活动状态索引文件（`vaultState` / `*Vault.json`）仅存非机密元数据与不透明句柄，不写入日志；账号令牌与局域网私钥全程留在 Rust 侧不进入页面，离线供应商 API Key 仅在用户于本机设置页首次录入或更换（并随获取模型、测试或保存请求提交给本机宿主）时经密码框输入，已保存的完整密钥仅由 Rust 持有，管理与列表接口只返回掩码（不提供读取原值接口）。**旧版升级提示**：从旧版本升级时，历史遗留配置文件及迁移备份（如 `lanTls.json`、`mobileLinkTls.json`、旧 `state*.json` / `key` 及其备份文件）在用户主动确认清理前仍保留在数据目录中并含原有敏感材料，请勿直接对外分享未经清理的数据目录。
- **在线网关或离线自带 Key（BYOK）**：桌面端既可登录官方/自建在线账号使用统一模型网关，也完全支持**离线模式接入自己的自定义供应商**（支持标准 `/v1` 的 OpenAI 兼容接口——含 OpenAI、兼容 `/v1` 的中转服务或本机兼容服务如 Ollama `http://127.0.0.1:11434/v1`——以及 Anthropic Messages 协议），无需绑定任何云端服务即可在本地独立使用。
- **跨设备接力与局域网互联**：在线上 Web（含手机浏览器）可选择已开启接力的电脑继续操作本机工程；接力默认关闭，换端编辑须确认接管。局域网内亦可在设置里开启「设备互联」扫码直连。

### 下载安装与平台支持

推荐直接从官网 **[codabot.app](https://codabot.app/#download)** 下载（自动指向最新更新源），或在 **[GitHub Releases](https://github.com/ZASENJC/codabot/releases)** 获取对应平台安装包：

| 平台 | 支持规格 | 说明 |
| --- | --- | --- |
| **macOS** | Apple Silicon（M 系列芯片），不支持 Intel | 当前主要开发与实测平台；提供 `.dmg` 安装包（`Coda Bot.app`） |
| **Windows** | 64 位（x64）安装包 | 发布链路内置启动检查，尚未完成全量验收 |
| **Linux** | 64 位（x64）DEB / RPM / Flatpak | 尚未完成全量验收 |
| **Android** | ARM64，Android 8 及以上 | 手机本机提供 Coda 对话与媒体创作，亦可连接电脑使用，详见 [Android 说明](./apps/desktop/mobile/readme.md) |
| **线上 Web** | 桌面或手机浏览器 | 提供 Coda Cloud 轻量会话与跨端接力入口（不含 Work / Harness / Science） |

<details>
<summary>首次打开被系统安全提示拦截？点此查看各平台放行方式</summary>

- **macOS**：将 `Coda Bot.app` 拖入「应用程序」后，如提示“已损坏”或“无法验证开发者”，在终端执行：
  ```sh
  xattr -dr com.apple.quarantine "/Applications/Coda Bot.app"
  ```
- **Windows**：若出现 SmartScreen 提示，点击「更多信息」→「仍要运行」。
- **Linux（Ubuntu / Debian）**：在下载目录执行 `sudo apt install ./coda-*-linux-x64.deb`（Fedora 使用 `dnf`，或安装 Flatpak）。
- **Android**：下载 APK 后在系统提示中允许「安装未知应用」。
- **旧版升级提示**：已安装现行 Tauri 桌面版的设备支持应用内自动更新，也可下载对应平台安装包升级（保留本地数据目录与工作区；Windows 安装器在覆盖已有 `app/` 目录前会校验匹配的安装标识）。若从早期 Electrobun 旧版跨引擎升级，无法经应用内自动更新，且 Windows 安装器会拒绝覆盖缺少匹配安装标识的目录，建议先卸载旧版客户端（常规卸载默认保留本地数据目录与工作区；Windows 卸载时请勿勾选「同时删除用户数据」），再下载完整 Tauri 安装包重新安装。

</details>

> **验证边界说明**：当前主要在 **macOS（Apple Silicon）** 上开发与验证；Windows、Linux、Android、正式代码签名安装包、真实公网 Cloudflare 账号一键部署、真实付费多模态生成以及未列出的平台，均不视为已通过完整验收。

- **使用教程**：查看 [在线使用教程](https://qcn7xdsqgc4z.feishu.cn/docx/RXFqdgR2Xo0dXZxGfd0cZCGgnwf) 了解对话、画布与工作流示例。
- **问题反馈与交流**：在 [GitHub Issues](https://github.com/ZASENJC/codabot/issues) 提交缺陷或功能建议，或加入 QQ 交流群 `1131025199`；安全漏洞请按 [安全策略](./SECURITY.md) 私下报告。

---

## 面向插件与扩展开发者

Coda 从架构层就围绕**可扩展、可审查、一次实现多端复用**设计：无论你想写一段 Markdown 流程规范，还是打造自定义工具、画布积木、文件编辑器或多角色团队，都可以独立构建与分享——其中 Work 画布节点、文件扩展、技能、多角色团队及**零额外宿主机能力的自定义 v2 工具**可通过「设置 → 插件与 MCP」本地导入或 `coda://install` 协议唤起确认安装，而声明了非空 `capabilities`（如读写私有 KV 或文件系统）的自定义 v2 工具插件须经对话内 `pluginBuilder` 弹出主人能力授权卡确认后安装；外部 MCP 服务则可在「设置 → 插件与 MCP → MCP 服务」中直接添加连接。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/pluginEcosystemDark.png" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/assets/readme/pluginEcosystemLight.png" />
    <img alt="Coda 插件与扩展生态：六条扩展路径与统一安全门禁" src="./docs/assets/readme/pluginEcosystemLight.png" width="100%" />
  </picture>
</p>

### 六条扩展路径一览

| 扩展类型 | 产物格式 | 运行位置与沙箱 | 脚手架 / 开发入口 | 适用场景 |
| --- | --- | --- | --- | --- |
| **自定义 v2 工具插件** | 单文件 `.tool.js`（ESM） | 后端：桌面 QuickJS 沙箱 + Rust `codaHost` C1 能力门禁；可选 Vue 前端卡片/配置面板：直接运行于宿主页面（同源权限） | [`@coda/tools-scaffold`](./packages/toolScaffold/readme.md) · [`@coda/host`](./packages/host/readme.md) | 为 Agent 新增外部 API、数据处理或自定义业务工具；支持附带 Vue 对话卡片与配置面板，亦可直接用内置 `pluginBuilder` 在对话内生成编译 |
| **Work 画布节点** | `.umd.js` | Work 画布页面（Vue 3 + Vue Flow） | [`@coda/nodes-scaffold`](./packages/nodeScaffold/readme.md) · [`@coda/node-shared`](./packages/nodeShared/readme.md) · [9 个内置示例](./packages/nodes/readme.md) | 新增创作积木（支持 `useNode().ai.generate()` 与 `ffmpeg()`）；节点函数经 `workbench` / `nodeTools` 自动开放给 Agent |
| **文档与文件扩展** | `ext-*.umd.js` | Work 文档页（Dockview） | [`@coda/ext-scaffold`](./packages/extScaffold/readme.md) · `bun run create:ext <名称>` · [5 个内置示例](./packages/ext/readme.md) | 为任意文件后缀新增自定义预览器或编辑器，直接复用宿主保存队列与文件关联 |
| **多角色 Agent 团队** | `.agent.zip` | 桌面 `codaRuntime::delegation` | [`@coda/teams-scaffold`](./packages/teamScaffold/readme.md) · [内置示例](./packages/teams/readme.md) | 用 `team.json` + Markdown 编排多成员角色、无环委派图、专属技能与知识库，统一经 `runTeam` 与标准 A2A 调用 |
| **工作流技能包** | `SKILL.md` + `references/` | 全局 `data/skills/` 或工作区 `skill/` | [`packages/skills`](./packages/skills/readme.md) | 零代码编写领域 SOP、提示词约定与多步编排流程，同名时工作区技能优先 |
| **MCP 双向互联** | stdio / HTTP / SSE | 客户端 `McpClients` / 对外 `McpHost` | [`crates/codaRuntime`](./crates/codaRuntime/readme.md) · [Workspace MCP 指南](./docs/workspaceMcpGuide.md) | 在「设置 → 插件与 MCP → MCP 服务」接入任意外部 MCP 服务，或开启 `/mcp` / `--coda-mcp-stdio` 让外部编程工具安全调用 Coda 能力 |

> **说明**：如果你希望向 Coda 仓库本身贡献新的**桌面内置核心工具**，客户端内置工具统一以原生 Rust 写在 `crates/codaRuntime/src/builtinTools/`，配套对话卡片或设置面板以懒加载 `.vue` 放在 `apps/desktop/web/src/components/builtinTools/`（不再新建 TS 内置工具子包）。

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

该示例调用了 `kv.get` / `kv.set`，因此配套 `buildV2.ts` 的 `createToolConfig` 需显式声明 `capabilities: { kv: true }`：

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

> **安装方式说明**：因本例声明了非空宿主能力（`capabilities.kv: true`），直接在「设置 → 插件与 MCP」导入或通过 `coda://install` 安装会被宿主能力门禁以 HTTP `403` 拒绝（仅放行零能力工具插件）；请通过对话内 `pluginBuilder` 弹出主人能力授权卡确认后安装（授权结果记入 `<data>/toolsV2/grants.json`）。完整构建配置、Vue 卡片/配置面板与 `capabilities` 声明见 [`packages/toolScaffold/readme.md`](./packages/toolScaffold/readme.md) 与 [开发者规则与架构白皮书](./docs/developerWhitepaper.md)。

</details>

<details>
<summary><strong>示例 B：一条命令生成自定义文档扩展（<code>ext-*</code>）</strong></summary>

```sh
bun run create:ext myViewer
bun install
bun run --cwd packages/ext/myViewer typecheck
bun run --cwd packages/ext/myViewer build
```

生成的 `build/ext/ext-myViewer.umd.js` 可在「设置 → 插件与 MCP」中直接导入安装，详见 [`packages/extScaffold/readme.md`](./packages/extScaffold/readme.md)。

</details>

### 插件清单、安全门禁与分发方式

- **静态首行清单与严格版本保护**：单文件插件在首行写入 `/*! codaTool:<JSON> */`（或 `codaNode` / `codaExt`），宿主扫描列表时**不执行插件代码**；非强制覆盖安装必须提供更高的严格 SemVer 2.0.0 版本（冲突返回 HTTP `409`，格式或版本越界返回 `400`）。
- **C1 实时能力交集门禁与前后端边界**：自定义 v2 工具插件声明的 `capabilities` 只是申请，且 QuickJS 沙箱（单运行时堆上限 32 MiB、CPU 预算 1.5s）与 Rust `codaHost` 交集门禁（**`清单声明 ∩ 主人已授权 ∩ 当次上下文 ∩ 设备限制`**，限制命名文件根及阻断私网/回环 SSRF 与自动重定向的公网 HTTPS origin）仅约束**后端 `.tool.js` 代码执行**。若插件附带 Vue 对话卡片或配置面板（`/*! codaToolClient:<JSON> */`），该前端 UMD 脚本会由宿主经 `/api/tools/client` 插入页面 `<script>` 直接运行于宿主页面 DOM 并拥有**宿主同源页面权限**（不经过 QuickJS，与 Work 画布节点、文档扩展相同）；安装含前端 UI 的第三方插件前务必审阅其前端源码或构建产物。
- **凭据隔离与输出脱敏（两层分离）**：外部 API Key、Token 等真实凭据不得经 `validateConfig` 写入普通 `settings.json`（`toolConfigs`），须经 C1 `secretStore.bind` 存入系统钥匙串并仅持有不透明 `handle` 在宿主侧注入出站请求；表单规则（`configRules`）中的 `sensitive: true` 或密码框标记仅在输出对象同时携带 `config` 与 `configRules` 的特定脱敏路径生效（如对外 MCP 返回、管理操作结果、审批预览及受限只读设置视图，由 `redactSecrets` 替换为 `"[REDACTED]"`；若插件单独返回该字段或将其拼入普通文本，规则标记不会随值传递），本机工作区页面及已认证的同账号跨端接力工作区页面（均满足 `caller.localOwner`）经 `GET /api/tools/get` 打开设置表单时仍会收到合并后的配置原值，仅本地扫码/配对直连的受限设备等非主人调用方 `config` 固定返回 `{}`，切勿仅依赖表单标记替代钥匙串保存真实凭据。
- **本地导入与协议唤起**：支持在「设置 → 插件与 MCP」导入本地产物，也支持网页通过 `coda://install?type=<tool|node|ext|skill|agent>&url=<https://...>` 唤起桌面端并由用户二次确认后安装。其中 `type=tool` 经设置直接 HTTP 导入或 `coda://install` 仅放行**零能力** v2 工具插件；声明非空 `capabilities` 的工具插件会返回 HTTP `403`，须通过对话内 `pluginBuilder` 弹出主人能力授权卡确认安装（含前端 UI 的自定义 v2 工具客户端包、画布节点与文件扩展均会以宿主同源权限执行，确认安装前请核验来源与代码，详见 [开发与扩展指南](./docs/development.md)）。

---

## 面向参与共建的开发者

### 全仓系统架构

客户端（Tauri 2 桌面与 Android）已全面收敛为 **单 Rust 宿主架构**：运行时零 Bun 依赖，编译期 `build.rs` 通过纯 Rust `coda-bundler`（基于 `oxc`）完成跨语言脚本转译与内嵌；线上轻量 Web 与边缘 Cloudflare Workers 独立部署、按配置驱动，各应用间严禁穿透源码导入。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/devArchitectureDark.png" />
    <source media="(prefers-color-scheme: light)" srcset="./docs/assets/readme/devArchitectureLight.png" />
    <img alt="Coda 全仓系统架构：客户端单 Rust 宿主与可选云端服务解耦" src="./docs/assets/readme/devArchitectureLight.png" width="100%" />
  </picture>
</p>

### 回合调度、统一工具化与安全红线

参与核心开发前，请先牢记 Coda 在工程上坚持的三条不可违背红线：

1. **一份工具实现，多处统一对接**：16 个原生内置工具组（`crates/codaRuntime/src/builtinTools/`）、自定义 v2 工具插件与业务能力只写一份实现，经 `ToolCatalog` 同时供给 Coda、Work / Harness / Science Agent 与对外 MCP（`/mcp` 与 stdio）。
2. **全链路强制策略审查**：每次工具调用都经过编译期内嵌至 `codaPluginHost` 的 `@coda/bot` `reviewToolCall()` 审查；高风险操作经 NDJSON 推授权卡等待主人签发一次性 `TurnApproval`，硬性禁止项在任何模式及外部 MCP 下都不放行。
3. **凭据隔离与单一权威锁**：明文凭据与 TLS 私钥绝不出 Rust `codaCore`（不提供 `getToken`，钥匙串异常直接报 503/401 绝不静默降级）；受管文件写入走唯一 `WriteQueue` 三态锁（`Read` / `Write` / `Owner` + 会话 SHA-256 CAS），工程占用由 `Leases` + `.coda/lease.json` 跨进程／跨独立 App 互斥。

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
| **三大产品前端模块包** | [`packages/workbench`](./packages/workbench/readme.md)（Work）· [`packages/harness`](./packages/harness/readme.md)（Harness）· [`packages/science`](./packages/science/readme.md)（Science） |
| **Android 移动端壳** | [`apps/desktop/mobile`](./apps/desktop/mobile/readme.md) + [`crates/codaMobile`](./crates/codaMobile/readme.md)（Kotlin 前台服务 + 进程内单 Rust 宿主） |
| **客户端 Rust 核心（11 Crates）** | [`crates/`](./crates/readme.md)：`codaCore`（存储/租约/钥匙串/网关）、`codaRuntime`（311 路由与 16 原生工具组）、`codaKernel`（嵌入 `codacli`）、`codaPluginHost`（QuickJS）、`codaHost`（C1 门禁）、`codaContracts`、`codaBundler`（`oxc`）、`codaWork`、`codaHarness`、`codaScience`、`codaMobile` |
| **Bot 策略、契约与设计 Token** | [`packages/bot`](./packages/bot/readme.md)（纯策略与 `reviewToolCall()`）、[`packages/contracts`](./packages/contracts/readme.md)（C1–C4 Zod 源与生成脚本）、[`packages/tokens`](./packages/tokens/readme.md)（v2.0 设计语义 Token 真值） |
| **插件脚手架与内置集合** | 工具 [`toolScaffold`](./packages/toolScaffold/readme.md) + [`host`](./packages/host/readme.md)；9 节点 [`nodes`](./packages/nodes/readme.md)；5 扩展 [`ext`](./packages/ext/readme.md)；团队 [`teams`](./packages/teams/readme.md)；技能 [`skills`](./packages/skills/readme.md) |
| **线上轻量 Web 与边缘 Workers** | [`apps/lite`](./apps/lite/readme.md)（线上 Web BFF）、[`apps/relay`](./apps/relay/readme.md)（跨端接力中继）、[`apps/workspace`](./apps/workspace/readme.md)（自建协作空间 Worker）、[`apps/site`](./apps/site/readme.md)、[`apps/feedback`](./apps/feedback/readme.md)、[`apps/telemetry`](./apps/telemetry/readme.md) |

### 本地开发快速开始

**前置环境**：Git、Rust 工具链（Edition 2024）以及与根目录 [`package.json`](./package.json) `packageManager` 一致的 **Bun 1.4.4**（客户端运行时已零 Bun；Bun 目前用于工作区依赖、前端与云端服务脚本）。各平台额外依赖：

- **macOS arm64**：Xcode Command Line Tools
- **Windows x64**：MSVC C++ 构建工具与 WebView2
- **Linux x64**：GTK 与 WebKitGTK 4.1
- **音频 WASM（构建画布节点时）**：`rustup target add wasm32-unknown-unknown` 与 `wasm-bindgen-cli 0.2.105`

```sh
git clone https://github.com/ZASENJC/codabot.git
cd codabot
bun install --frozen-lockfile
bun run dev:plugins   # 首次拉取或修改节点 / 扩展 / 团队插件后执行
bun run dev           # 启动单 Rust 宿主 (cargo run) + Vite 前端热更新窗口
```

> **零云端依赖本地联调**：开发桌面端或插件**不需要**搭建任何云端服务。启动 `bun run dev` 后，开发数据默认隔离在工作树 `.tauriDev/`（可用 `CODA_DEV_ROOT` 切换目录），直接在「设置 → 模型供应商」中以离线模式填入标准 `/v1` 的 OpenAI 兼容端点（例如 `https://api.openai.com/v1` 或本机 Ollama `http://127.0.0.1:11434/v1`）或 Anthropic Messages 端点与 API Key 即可跑通全流程；如需调试线上轻量 Web 或协作空间 Worker，也可按需在本地独立启动对应 `apps/*` 服务。

**常用命令速查**（均在仓库根目录执行）：

| 命令 | 说明 |
| --- | --- |
| `bun run dev` / `dev:desktop` / `dev:server` | 从源码启动 Tauri 2 单 Rust 宿主并连接 Vite 热更新（同时直接加载 Work / Harness / Science 模块源码） |
| `cargo check --workspace --locked` | 检查全部 12 个 Cargo workspace 成员（11 crates + `coda-desktop`；已缓存锁文件依赖后纯 Rust 环境离线可直接通过，全新环境首次需先拉取含 Git 依赖在内的 crates） |
| `cargo clippy --workspace --locked` | 运行 Rust 静态 lint 检查 |
| `bun run typecheck` | 运行全仓 `@coda/*` TypeScript / Vue 类型检查 |
| `bun run build` / `build:desktop` | 组装当前平台 Tauri 应用（macOS 同时生成 DMG；可设 `CODA_APP_PRODUCT=work\|harness\|science` 组装独立 App） |
| `bun run package` / `package:desktop` | 生成当前平台可分发安装包 |
| `bun run create:ext <name>` | 使用脚手架创建新的工作区文档扩展子包 |
| `bun run --cwd packages/contracts validate:inventory` | 校验前端路由清单 `frontendApi.json` 与契约一致性 |
| `bun run dev:liteServer` / `dev:webWorkbench` | 按需启动线上轻量 Web 后端与 Web 模式前端开发服务 |

### 参与贡献与工程约定

欢迎通过 Issue、Discussion 与 Pull Request 参与共建（请先阅读 [行为准则](./CODE_OF_CONDUCT.md) 与 [贡献指南](./CONTRIBUTING.md)）。动手改代码前，请关注以下全仓硬性约定：

1. **文档先行、实时同步**：每次改动前先按 [文档地图](./docs/docMap.md) 阅读 [AGENTS.md](./AGENTS.md) 与目标目录 `readme.md`；行为、契约、路由或目录变化时，在同一 PR 中同步更新受影响文档。
2. **命名与视觉统一**：自有变量、函数、类名、**所有新建文件与文件夹**、Vue 模板标签与组件属性一律使用 **小驼峰（`lowerCamelCase`）**；界面严禁使用 Emoji，统一使用 `@coda/tokens` 语义 Token 与 Tabler 线性图标（见 [设计规范 v2.0](./docs/designSystem.md)）。
3. **客户端 Rust 优先**：新增客户端后端能力与内置工具一律写在 `crates/*`，前端配套组件按需懒加载；客户端代码与脚本严禁新增 `Bun.*` / `bun:*` 依赖。新增工具必须同步登记至 `packages/bot` 的 `reviewToolCall()`、`builtinToolPlugins` 与 `botToolLabels.ts`。
4. **显式验证与测试边界**：本仓库不新增自动化测试文件（如 `.test.ts` / `.spec.ts`），请在 PR 中如实记录所执行的 `cargo check/clippy`、`typecheck`、构建和手动验证步骤，以及尚未覆盖的验证边界。
5. **严格脱敏与安全提交**：严禁提交密钥、访问令牌、个人本机路径、私有服务配置或真实用户数据；安全漏洞请遵循 [安全策略](./SECURITY.md) 私下报告。

### 必读权威文档

| 类别 | 权威文档 | 核心内容 |
| --- | --- | --- |
| **全仓唯一总纲** | [AGENTS.md](./AGENTS.md) | 文档先行与实时同步、小驼峰命名、模块边界、权限审查与公开仓库内容边界 |
| **阅读导航** | [文档地图](./docs/docMap.md) · [文档目录](./docs/readme.md) | 按任务类型确定必读清单；全仓 `apps/`、`crates/`、`packages/` 总索引 |
| **Rust 与插件白皮书** | [开发者规则与架构白皮书](./docs/developerWhitepaper.md) | 客户端 Rust 模块边界、C1–C4 跨语言契约、构建期内嵌同步清单与全类型插件规范 |
| **产品与视觉规范** | [产品系列与模块架构](./docs/productFamily.md) · [Coda 设计规范 v2.0](./docs/designSystem.md) | 产品 ID 与代码归属、模块下载/验签/独立 App 规则；暖纸/Flexoki Black/油墨红视觉与零 Emoji 规范 |
| **线上 Web 与跨端接力** | [跨端工程交接](./docs/crossDeviceHandoff.md) · [多用户后端](./docs/cloudRuntime.md) | 严格工程清单、本地目录权威、Web 24h 生成中继与跨端接力规则 |
| **开发、全景与协作** | [开发与扩展指南](./docs/development.md) · [项目地图](./docs/projectMap.md) · [贡献指南](./CONTRIBUTING.md) · [安全策略](./SECURITY.md) | 源码运行、插件安装协议、双发布链路、全仓全景快照、PR 规范与漏洞披露 |

---

## 许可证

本项目采用 [MIT 许可证](./LICENSE)。第三方依赖、字体与素材遵循各自的许可与版权声明。
