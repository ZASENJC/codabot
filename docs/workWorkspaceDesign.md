# Coda for Work 协作空间（Workspace）立项与架构设计

> 状态（2026-12-11）：W1a、W1b 与 W2 的便携归档、在线空间只读离线缓存和调研 Turnstile 防刷已落地，离线 SQLite、本地 `wrangler dev` Worker、双通道 MCP 与宿主 / 前端全链路已本地实测；因 Coda Web 暂时停止开发，托管 Worker `coda-workspace`（`work.codabot.app`）已停止并删除（底层 `coda-workspace-db` D1 与 `coda-workspace-assets` R2 数据保留未清理），`apps/workspace` 继续作为桌面端一键部署与用户自建模板保留；**连接真实 Cloudflare 账号的一键部署待实测验收**；W2 的运维词条过期巡检联动 `routine` 提醒未落地（界面只对超过 30 天未核验的词条标黄）；W3 待按需立项。协作空间工具包（35 个工具）见 [`workWorkspaceToolkitDesign.md`](./workWorkspaceToolkitDesign.md)，实机验收待做。
> 权威边界：全仓通用红线服从 [`AGENTS.md`](../AGENTS.md)，客户端单 Rust 宿主、C1–C4 契约、原生内置工具与插件规范服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)，内置工具原生化与客户端构建链去 Bun 路线服从 [`docs/nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md)，产品系列公共规则服从 [`docs/productFamily.md`](./productFamily.md) 第 1–6 节，三租户在线身份隔离红线服从 [`AGENTS.md`](../AGENTS.md#在线身份与模型网关接入边界)，前端视觉与交互服从 [`docs/designSystem.md`](./designSystem.md)。本文档是 **Coda for Work 协作空间（Workspace）** 立项范围、路由重构、离线/自定义 Cloudflare Worker 双部署形态、Coda Bot 对话式安全部署引导、统一数据模型、MCP 体系与 W1–W3 分期路线的唯一设计文档。

---

## 1. 产品定位与已定立项决策（W0）

### 1.1 目标场景与四大核心能力

Coda for Work 原有形态聚焦单人本机创意画布工程（`.coda.json`）。本次立项在 Coda for Work 中新增**团队协作空间（Workspace）**能力，与原有画布工作台（Workbench）在 Work 首页并列呈现，围绕四类高频轻协作与运维需求构建克制、低运维、AI 原生的工作空间：

1. **TODO 类文档便签**：低摩擦任务便签墙与文档清单双视图，支持单条卡片粒度协同，并与文档及 Coda Bot / MCP 双向打通。
2. **团队运维知识库（含 MCP AI 自动总结导入）**：面向研发与运维团队沉淀 Runbook、排障复盘与系统手册，支持本地及远端 Agent 经 MCP 自动总结提案，**强制经脱敏预检与人工审稿箱确认后发布**。
3. **在线文档**：基于 `@coda/workbench` 已有 Tiptap 底座，提供空间目录树、块级富文本（含代码块与 Mermaid 图表）、版本锁异步协同、历史快照与可控公网只读分享。
4. **面向外部用户的调研文档与表格**：以扁平结构化表单 + 说明文档块生成公网免登录调研页，回收用户填写与来源 IP 审计，对内提供结果筛选表与 Coda Agent 一键聚类调研报告。

### 1.2 W0 关键立项决策（2026-12-02）

| 编号 | 议题 | 决定 | 落实章节 |
| --- | --- | --- | --- |
| `W-D1` | 部署形态 | MVP 同时支持 **离线本地模式** 与 **用户自定义 Cloudflare Worker 在线协作模式**；不建设官方托管团队云，保持数据主权归用户所有 | §3 |
| `W-D2` | 账号、租户与匿名策略 | 在线协作**不限定同租户**；面向外部用户的公开只读文档与调研填表支持**匿名访问并收集提交者 IP 地址**（仅采信 Cloudflare 可信头 `CF-Connecting-IP`） | §2.2、§6.5、§8 |
| `W-D3` | 协同与冲突机制 | MVP 采用**版本锁异步协同**（写请求强制 `expectedRevision` 乐观锁 CAS + 冲突 `409` 对比合并，叠加编辑态短 TTL 软锁提示）；预留 `syncMode` 字段供 W3 按需平滑扩展实时协同 | §5.2 |
| `W-D4` | 桌面与 Web 边界 | 一期 Team 内部协作（文档编辑、TODO、知识库审核、调研设计与分析）**仅支持桌面端**（Coda for Work 模块与独立 App），严守 M7（线上 Web `apps/lite` 不回归工作台）；公网 Web 仅由用户自建 Worker 提供极简只读文档页与匿名调研填表页 | §2.2、§3.4 |
| `W-D5` | 运维知识库入库与 MCP 体系 | **强制人工审核**：AI 与 MCP 写入一律进入待审草稿箱（`kbProposals`）并过 Secret Scanner 脱敏预检，物理禁止直发或覆写正式知识库；同步完成**本机 + 远端双通道 MCP 插件规划及完整接入文档** | §6.4、§7 |
| `W-D6` | 数据与媒体存储 | **与部署形态强捆绑**：离线模式落本机协作目录与 `assets/`；在线模式由用户自行配置，**MVP 仅支持 Cloudflare D1 + Cloudflare R2**（未开通 R2 时自动降级纯文本模式，暂不接入第三方 S3 兼容桶） | §3.3、§3.4、§5.1 |
| `W-D7` | 路由破坏性正名与首页布局 | **破坏性重构 Work 路由**：Work 首页由 `/home` 改为 **`/work`**，画布工作台由 `/workspace` 改为 **`/workbench`**，协作空间使用 **`/workspace`（含 `/workspace/:id?`）**；`/work` 首页并列展示「画布工程」与「Workspace 协作空间」入口，不塞入画布顶栏；`workbenchHostVersion` 升版（`5 → 6`） | §2.1、§6.1 |
| `W-D8` | 在线成员认证机制 | 自建 `apps/workspace` Worker 独立维护成员表、角色（`owner` / `admin` / `editor` / `viewer`）与一次性/限时邀请码及成员 Token（服务端只存 SHA-256 哈希，桌面端入系统 OS 钥匙串），完全不绑死 Coda SSO 租户 | §5.1、§8 |
| `W-D9` | 离线 ↔ 在线数据流转 | MVP 明确区分「本地协作空间」与「在线协作空间」，提供**标准化便携归档包导入/导出**与**在线空间本地只读离线缓存**；MVP 不做双向离线冲突合并同步引擎 | §3.5 |
| `W-D10` | Worker 仓库命名与一键部署 | 仓库新建独立自包含 Worker 模板 **`apps/workspace`**（零 `@coda/*` 与零 Bun 依赖）；支持**一键部署及自动幂等初始化（`/api/bootstrap`）** | §3.2、§3.4、§4.3 |
| `W-D11` | Coda Bot 对话式部署引导 | 支持使用 **Coda Bot 对话形式引导部署与配置 Cloudflare Worker**；**严守凭据隔离铁律**——CF API Token 与 `ADMIN_SECRET` 仅通过前端原生安全交互卡直交本机 Rust 内存（绕过会话历史与上游大模型，用完即清），独立 App 由 Work 浮窗 Agent 承接，并保留无模型手工表单兜底 | §4 |

---

## 2. 路由破坏性重构与产品边界

### 2.1 Work 三段式路由正名（`W-D7`）

W1 已对 Work 路由完成一次性破坏性更新，使产品概念、前端包名、后端模板目录与 URL 路径完全统一：

| 入口与界面 | W1 前旧路由 | 现行路由 | 职责边界 |
| --- | --- | --- | --- |
| Work 首页 | `/home` | **`/work`** | 并列展示「画布工程」与「Workspace 协作空间」入口卡片及新建/部署入口 |
| 画布工作台 | `/workspace` | **`/workbench`** | 原有本地媒体与节点画布工程（`.coda.json` + 单端独占租约 `Leases` + 文件面板 + Coda Bot 浮窗） |
| 协作空间 | （新增） | **`/workspace` 及 `/workspace/:id?`** | 新增团队协作空间（TODO 文档便签、在线文档、运维知识库与审稿箱、用户调研文档/表格） |

迁移时 `@coda/contracts/desktop` 的 `workbenchHostVersion` 由 `5` 升至 `6`（此后随宿主接口变化继续递增，现为 `8`），阻止旧签名包错配加载；`@coda/workbench` 不导入 `apps/*` 或其他模块包（见 [`packages/workbench/readme.md`](../packages/workbench/readme.md)），`/work` 首页唤起 Coda Bot 部署引导经 `WorkbenchHost.startCfDeployGuide` 由宿主转接。

### 2.2 与既有产品、线上 Web（M7）及三租户 SSO 的边界

- **与线上 Web（M7）完全隔离**：`apps/lite` 与 `build:web`（`--mode web`）继续不打包也不提供 `@coda/workbench` 与团队内部协作界面。外部用户访问公开只读文档或匿名调研表时，直接访问用户自部署的 `apps/workspace` Worker 域名，不经过 `apps/lite` 或 `apps/relay`。
- **与三租户在线身份红线零冲突**：在线账号仍严格执行 `coda` / `siteA` / `siteB` 三租户隔离，绝不合并账号、绝不跨租户共享会话或资源。由于 `apps/workspace` 是用户独立部署的协作服务且采用独立成员 Token 认证（`W-D8`），不同租户或未登录 Coda 账号的成员均可受邀加入同一自建协作空间，不触碰在线身份信任边界。
- **与本地画布工程租约解耦**：本地画布工程继续使用 `coda_core::lease::Leases`（含跨 App `.coda/lease.{lock,json}` 单端独占写锁）；协作空间独立使用文档/条目级乐观版本号 CAS 与短 TTL 软锁（§5.2），两者生命周期互不干扰，允许跨界面按链接互相引用。
- **与 Coda Harness / Science 的协同**：协作空间专注文档、TODO、运维知识库与调研，不做代码 IDE 或科研文献圆桌；运维排障代码与脚本执行交由 Coda Harness（并可通过 MCP 自动将排障结论回写至运维知识库审稿箱）。

### 2.3 双安装形态与三态门控

沿用 [`docs/productFamily.md`](./productFamily.md) §3 的统一规则，Workspace 协作空间前端随 `@coda/workbench` 打包分发，后端原生能力常驻 `crates/codaWork`（由 `crates/codaRuntime` 的 `work` feature 按构建档链接）：

| 维度 | 形态一：作为模块装进 Coda Bot | 形态二：独立 `Coda for Work` 桌面 App |
| --- | --- | --- |
| **一级入口与落点** | 一级入口按可用性显示 `Coda · Work · Harness · Science`，点击 `Work` 进入 `/work` | 启动直接进入 `/work` 首页，不挂载 Coda 闲聊主栏与社交插件 |
| **三态门控** | 复用 Work 现有三态（Rust `Workbench::Missing \| Background \| Enabled`）：`Missing` 停用界面与工具；`Background`（已下载但关闭界面）隐藏 `/work`、`/workbench`、`/workspace` 但保留 Coda 后台数据工具与 MCP 读写；`Enabled` 全量可用 | 随包内置 `@coda/workbench` 与 `coda-work`，常驻可用 |
| **CF 部署引导载体** | 默认唤醒 **Coda Bot 主对话** + 内置部署引导预设与安全交互卡 | 使用 **Work 内置浮窗 Agent**（复用 `codacli`）驱动同一引导流程与安全交互卡；同时保留纯 GUI 手工表单兜底 |

---

## 3. 总体架构与双形态部署

### 3.1 总体架构

```mermaid
flowchart TB
  subgraph desktop["桌面端 Coda for Work (@coda/workbench + crates/codaWork)"]
    ui["/work 首页 · /workbench 画布 · /workspace 协作空间"]
    card["原生安全交互卡 (凭据直交 Rust，绕过 LLM)"]
    tools["统一工具层 ToolCatalog + reviewToolCall()"]
    adapter["WorkspaceAdapter (Rust 统一存储适配 + OS 钥匙串)"]
    deployer["CfDeployer (Rust 直调 CF REST API 一键部署)"]
  end

  subgraph localMode["形态 A：离线本地模式"]
    localDir["本地协作目录 (SQLite FTS5 + Markdown + assets/)"]
  end

  subgraph remoteMode["形态 B：在线自定义 Cloudflare Worker (apps/workspace)"]
    worker["单 Worker 入口 (鉴权 · API · /api/bootstrap)"]
    d1["Cloudflare D1 (SQLite + FTS5 共享 Schema)"]
    r2["Cloudflare R2 (可选附件与图片存储)"]
    pubPages["Worker 静态公开页 (/p/* 只读文档 · /f/* 匿名调研表)"]
    remoteMcp["远端受限 MCP (/mcp Streamable HTTP)"]
  end

  ui --> adapter
  tools --> adapter
  card --> deployer
  card --> adapter
  deployer -- "HTTPS (CF API Token 仅存内存)" --> worker
  adapter -- "离线模式" --> localDir
  adapter -- "在线模式 (HTTPS + 钥匙串成员 Token)" --> worker
  worker --> d1
  worker --> r2
  worker --> pubPages
  worker --> remoteMcp
```

### 3.2 分层开发语言栈与客户端构建去 Bun 边界

严格对齐 [`docs/productFamily.md`](./productFamily.md) §3.3（`D13`/`D15`）、[`docs/developerWhitepaper.md`](./developerWhitepaper.md) §2.6 及 [`docs/nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md)（`R-D1`～`R-D5`），各层语言栈与编译边界如下：

| 层级 | 目录 / Crate | 语言栈 | 核心职责与约束 |
| --- | --- | --- | --- |
| **客户端后端与内置工具** | `crates/codaWork`、`crates/codaRuntime::builtinTools`、`crates/codaCore` | **原生 Rust（100%）** | 离线 SQLite（`rusqlite` + FTS5）、在线 Worker 客户端、OS 钥匙串凭据管理、Cloudflare REST API 一键部署器、Secret Scanner、原生工具与本机 MCP 暴露；**严禁再在 `packages/tools/*` 新建 TS 工具子包** |
| **前端界面与懒加载卡片** | `packages/workbench`、`apps/desktop/web/src/components/builtinTools/workspace/` | **Vue 3 + TypeScript** | `/work`、`/workbench`、`/workspace` 业务界面与 Tiptap 编辑器；安全部署卡与跳转卡按 R-D2 收口至 `builtinTools/workspace/` 动态 `import()` 懒加载 |
| **纯策略与跨语言契约** | `packages/bot`、`packages/contracts` | **纯逻辑 TypeScript** | `"workspace"` 折叠工具组（R3a 已将原文件工具改名为 `"files"` 腾出标识）、`reviewToolCall()` 审查规则（在客户端 `codaPluginHost` QuickJS 中运行）与跨语言契约 Schema（同步导出至 `crates/codaContracts`） |
| **自建云端 Worker** | `apps/workspace` | **TypeScript（CF Workers）** | 与仓库 `apps/relay` / `site` / `telemetry` / `feedback` 一致，仅用标准 Cloudflare Workers 运行时与 Web Crypto，**严禁使用 `Bun.*`、`bun:*`、`@types/bun` 或引入 `@coda/*` 依赖** |

- **Crate 单向依赖与客户端构建期去 Bun 铁律（白皮书 §2.2 & `R-D4` / `R-D5`）**：
  - `crates/codaWork` 运行时依赖严格保持单向，仅允许依赖下层 `coda-contracts` 与 `coda-core`（构建期 `[build-dependencies]` 可依赖 `coda-bundler`），**严禁反向依赖 `coda-runtime`、`coda-host` 或 `coda-plugin-host`**；全部原生 HTTP 路由与 `ToolCatalog` 装配在 `crates/codaRuntime` 的 `work` Cargo feature 下组合挂载。
  - `crates/codaWork/build.rs` 及所有客户端 crate **严禁调用 `Command::new("bun")` 或任何外部 JS 运行时**。
  - 桌面端一键部署所需的**预编译单文件 `apps/workspace` Worker Bundle**，在构建期由纯 Rust **`crates/codaBundler`（基于 `oxc`）** 在内存直接转译打包 `apps/workspace/src/*.ts` 与内联静态公开页资源，保证在无 Bun、无 Node 环境下执行纯 Rust `cargo check / clippy / build --workspace --locked` 一次通过。
  - `workbench` 签名包构建（`kind: "workbench"`、`workbenchHostVersion = 8`）与 C4 路由清单校验当前由 `apps/desktop/shell/scripts/packWorkbench.ts`（共用 `packModule.ts`）与 `packages/contracts/scripts/validateApiInventory.ts` 执行，R4 后收归 `crates/codaTask`（`cargo xtask pack-module` / `cargo xtask contracts`），不新增任何 Bun 构建脚本。

### 3.3 离线本地模式磁盘布局（`W-D1`、`W-D6`）

离线本地协作空间保存在用户显式选定的本地目录（或由 `coda_core::storage::DataRoots::resolve` 解析的数据目录下默认协作目录），兼顾**高性能检索**与**数据透明可读**：

```text
<本地协作空间根目录>/
  .codaWorkspace.json            # 协作空间身份清单（workspaceId、name、mode:"local"、schemaVersion）
  workspace.db                   # rusqlite 主库（与在线 D1 共用同一套 SQL Schema，内置 FTS5 索引）
  exports/                       # 可选：按需同步导出的 Markdown 镜像与便携归档包
  assets/                        # 附件与图片文件（<attachmentId>.<ext>，严格走 Rust WriteQueue 原子写入）
```

- **路径根与写锁权威（对齐白皮书 §2.4）**：宿主数据目录、默认本地空间目录、只读离线缓存与钥匙串元数据路径一律经 `coda_core::storage::DataRoots::resolve` 解析，严禁依赖 `std::env::current_dir()` 或未校验页面入参拼接宿主路径；本地所有磁盘写入统一经 `coda_core::storage::WriteQueue` 串行与原子落盘，路径经宿主沙箱规范校验，拒绝路径逃逸。
- 离线模式支持全部核心编辑与管理功能（TODO 便签、在线文档、运维知识库与审稿箱、调研表设计与本地 CSV 样本导入及 AI 报告生成、本机 MCP 接入）；仅依赖公网可达性的能力（对外公开链接 `/p/*`、公网匿名填表 `/f/*`、多人邀请与远端 `/mcp`）在界面清晰提示「部署或连接在线 Cloudflare Worker 后可用」。

### 3.4 在线自定义 Cloudflare Worker（`apps/workspace`，`W-D1`、`W-D6`、`W-D10`）

参照 [`apps/relay/readme.md`](../apps/relay/readme.md) 的工程边界，`apps/workspace` 为仓库内独立、零 `@coda/*` 与零 Bun 依赖的纯 Cloudflare Worker 模板项目：

- **运行拓扑**：单个 Cloudflare Worker 脚本 + 1 个 D1 数据库绑定（`DB`）+ 0 或 1 个 R2 桶绑定（`BUCKET`，可选）；公开页由 Worker 代码直接渲染（不使用 Workers Static Assets）。
- **R2 私有桶单入口约束（对齐 `AGENTS.md` 云端对象存储红线）**：R2 读写必须收口在 `apps/workspace` 内单一存储模块；Bucket 必须保持私有（不开公开域名或 `r2.dev`、不设对象 ACL、不传 `acl`/`X-Amz-Acl`），对象键统一采用无原始文件名的内部键（如 `spaces/<spaceId>/attachments/<attachmentId>`，原始文件名仅存 D1 元数据），下载由 Worker 鉴权转发并保留原文件名、`Content-Length`、`Content-Disposition` 与 Range 行为。
- **无 R2 自动降级（`W-D6`）**：Worker 启动/响应 `/api/health` 时检测 `env.BUCKET` 是否存在；未绑定 R2 时自动置 `r2Enabled = false`，隐藏或拒绝图片/附件上传与匿名表单文件字段，其余全部文本、文档、TODO、知识库、匿名文本调研与 MCP 功能 100% 正常运行。
- **路由分区**：
  - `/api/bootstrap`：一次性幂等建表与 Schema 升级接口（`ADMIN_SECRET` 鉴权）。
  - `/api/v1/*`：桌面端管理与读写 API（成员 Token Bearer 鉴权，区分 `owner/admin/editor/viewer`）。
  - `/p/<slug>`：公开只读文档渲染页（匿名访问，可选访问密码与过期时间，内置严格 CSP 与 XSS 清洗）。
  - `/f/<slug>` 与 `POST /f/<slug>/submit`：对外匿名调研填表页与提交接口（强制记录 `CF-Connecting-IP` 与 IP 限频）；`GET /f/<slug>/cover`：调研头图（§6.5）。
  - `GET /brand/codaMark.svg`：公开页共用顶栏的 Coda 品牌标记（文档页与调研页左上角为 Coda 标志与「Coda for Work」，点击在新页面打开官网 `https://codabot.app/`；右上角两行说明，说明不进浏览器标签标题）。
  - `/mcp`：标准 MCP Streamable HTTP 远端接口（独立最小权限 Agent Token 鉴权，见 §7.1）。
- **版本兼容**：`/api/health` 返回 `apiVersion` 与 `schemaVersion`（现均为 `1`），桌面端读取但尚不按版本拒绝连接，也没有一键 Schema 升级；首次引入新 SQL 迁移时须同时补齐版本核验与 `owner` 触发的幂等升级。

### 3.5 离线 ↔ 在线数据流转（`W-D9`）

MVP 明确区分「本地空间」与「在线空间」，不做复杂双向离线合并引擎，通过两项清晰原语打通迁移与断网查阅：

1. **标准便携归档包（`.codaWorkspace.zip`）**：包含 `manifest.json`、规范化 Markdown 文档目录（带 Frontmatter）、`data.json`（空间、TODO、审稿记录、调研表与样本）及 `assets/`。支持从本地空间导出后一键导入新部署的在线 Worker，也支持从在线空间全量导出备份回本地。
2. **在线空间只读离线缓存**：桌面端可在 `<数据目录>/workspaceCache/<workspaceId>/` 拉取所连在线空间的只读 SQLite 镜像（含已发布运维知识库与文档正文），断网时自动切为只读离线查阅态，不产生待合并脏写。
3. **从 Notion 双轨一键导入（Coda for Work 内置插件 `notionImport`，支持自由开关）**：以原生内置插件 `notionImport`（`crates/codaRuntime/src/builtinTools/notionImport.rs`，受 `work` feature 门控，状态落盘于 `<data>/tools/notionImport.disabled`，0 大模型工具）形式提供，用户可在「设置 → 插件与 MCP → 插件市场」或「Coda for Work 设置」随时开关；停用时立即清空内存中全部导入会话与令牌、后端硬拦截导入路由并同步隐藏协作空间界面入口。启用后在协作空间侧栏与「空间设置 → 归档与离线」提供三步导入向导（`notionImportModal.vue`），后端由 `crates/codaWork/src/notionImport/` 原生 Rust 引擎执行，同时兼容离线本地空间与在线 Cloudflare Worker（无 R2 自动降级为纯文本与外链）。
   - **轨道 A（Notion API 直连，`Notion-Version: 2025-09-03`）**：支持现代多数据源数据库（`data_source`）与旧版数据库；Integration Token 沿用凭据零入模铁律，仅经本机 `/api/workspace/notion/api/connect` 传入 Rust `Zeroizing<String>` 内存会话（15 分钟自动过期、导入完成或关闭窗口立即擦除），不落盘、不进入 AI 上下文；所有出站请求与附件下载经 `RemoteWorkspaceClient` 公网固定 IP + 禁重定向防 SSRF，内置 `429 Retry-After` 退避重试。
   - **轨道 B（Notion 导出 `.zip`）**：支持外层嵌套 `Export-*.zip` 自动递归展开、ZIP64、NFC 路径归一化、剥离 32 位 Notion ID、优先选取 `_all.csv`、配对数据库行页面、提取图片/附件并重写相对内链。
   - 双轨统一支持预览树逐项映射落点（在线文档 / 运维知识库 / TODO 便签 / 跳过）、新建或指定分区、按 `meta.notion.notionId` 执行去重（跳过已有 / CAS 同步更新 / 始终新建），全部 4 条 `/api/workspace/notion/*` 路由仅限本机桌面真人（`isLocalClientOnly` + `relayLocalOnly` + `pairedLocalOnly` + `HumanOnly`）。

---

## 4. Coda Bot 对话式安全部署引导与一键初始化（`W-D10`、`W-D11`）

### 4.1 凭据零入模安全铁律

允许用户通过 Coda Bot 自然语言对话完成 Cloudflare Worker 部署与排障，但**严禁任何敏感凭据进入大模型上下文、会话 JSONL 或普通日志**：

1. **职责严格分层**：
   - **LLM（Coda Bot / Work 浮窗 Agent）**：负责需求询问、步骤讲解、根据 Rust 返回的脱敏错误码定位问题、确认部署参数、完成后输出入口卡片与 MCP 配置说明。
   - **原生安全交互卡（按 `R-D2` 收口于 `builtinTools/workspace/`，直交本机 Rust 内存）**：所有敏感字段（Cloudflare API Token、`ADMIN_SECRET`、成员邀请 Token）均由 `workspaceCfPreflight` / `workspaceCfDeploy` 唤起位于 `apps/desktop/web/src/components/builtinTools/workspace/cfDeployCard.vue` 的按需懒加载对话卡片（经 `apps/desktop/web/src/components/builtinTools/registry.ts` 动态 `import()` 挂载，与 `openWorkspaceCard.vue` 同目录，零 UMD 桥接与 `/api/tools/client` 请求）。用户提交后直接经本机受控路由传入 `crates/codaWork` 内存，**完全不写入会话消息体、不发送给任何模型供应商**。
   - **历史回放契约（对齐白皮书 §5.1）**：卡片接收 `{ tool: ToolCall, directory?: string }`；在重开历史会话回放时仅有脱敏后的 `args/result`，组件仅展示执行结果摘要与状态徽章，**绝不渲染可提交表单或回填任何凭据**。
2. **凭据生命周期最小化**：
   - 部署期使用的 **Cloudflare API Token** 仅驻留 Rust 进程内存（带单次部署会话 ID 与 15 分钟自动过期超时，`workspaceCfPreflight` 卡片同样预留 15 分钟网页建令牌操作窗口），部署成功、失败中止或用户关闭卡片时立即从内存擦除，**绝不落盘**。
   - 初始化完成后签发的协作空间 **Owner 成员 Token** 与后续导入的成员 Token，直接经 `coda_core` 写入系统 OS 钥匙串（`vaultState` 仅存非机密元数据与 opaque handle），明文永不回传前端页面。
3. **误贴防线**：引导提示词明确提醒用户「切勿在聊天框直接粘贴 API Token」；前端聊天输入框在引导模式激活期间若检测到疑似 Cloudflare Token 格式，可弹出本地拦截提示引导改走安全卡片。

### 4.2 五步对话引导流程与 CF 实操预检

```mermaid
sequenceDiagram
  actor User as 用户
  participant Bot as Coda Bot / 浮窗 Agent
  participant Card as 原生安全交互卡
  participant Rust as crates/codaWork
  participant CF as Cloudflare REST API / 新 Worker

  User->>Bot: 1. 发起「AI 引导部署在线 Workspace」
  Bot->>User: askUser 选择空间名称、是否启用 R2 附件、是否开启外部调研页
  Bot->>User: 2. 给出 CF 最小权限 Token 申请指引与权限清单
  Bot->>Card: 调用 workspaceCfPreflight 唤起安全提交卡
  User->>Card: 3. 填入 CF API Token (及可选 Account ID)
  Card->>Rust: 直传本机内存 (绕过 LLM 与会话归档)
  Rust->>CF: 校验 Token 权限、Account 列表、workers.dev 子域、R2 开通态
  Rust-->>Bot: 仅返回脱敏预检 JSON (ok / subdomainReady / r2Available / errorCode)
  Note over Bot,User: 若缺权限、未激活 workers.dev 或未开通 R2，Bot 给出精确修复指引并可重试
  Bot->>User: 4. 汇报部署清单，经主人确认卡批准后调用 workspaceCfDeploy
  Rust->>CF: 创建 D1 (+ 可选 R2) -> 上传预编译 Worker Bundle -> 写入 Secrets
  Rust->>CF: 调用 POST /api/bootstrap 幂等建表并创建首个 Owner
  Rust->>Rust: Owner Token 写入 OS 钥匙串；立即清零内存中的 CF API Token
  Rust-->>Bot: 返回脱敏就绪结果 (workerUrl / r2Enabled / spaceId)
  Bot->>User: 5. 输出「进入 /workspace」卡片 + 自定义域名绑定提示 + MCP 配置选项
```

预检与收尾阶段内置处理 Cloudflare 真实使用中的高频卡点：
- **Token 最小权限清单与误填识别**：卡片内置新手 3 步自定义令牌指引与直达外链，仅要求 `Account: Workers Scripts (Edit)`、`Account: D1 (Edit)`、`Account: Account Settings (Read)`，启用附件时加选 `Account: Workers R2 Storage (Edit)`；前端与后端双重识别 37 位十六进制 `Global API Key` 误填（`CF_GLOBAL_API_KEY_NOT_SUPPORTED`）与缺失 `Workers Scripts` / `D1` 写入权限，并在原预检卡内保留一键重试。
- **`workers.dev` 子域未激活检测**：调用 `/accounts/:id/workers/subdomain` 检测；新账号未注册子域时，返回明确错误码 `CF_SUBDOMAIN_NOT_REGISTERED` 与直达外链，激活后可在同一预检卡内直接重试。
- **R2 未开通自动降级**：检测 R2 权限或开通状态失败时，不阻断部署，自动降级为纯文本模式并告知后续开通 R2 后可随时补绑。
- **新 Worker 边缘路由传播重试与国内网络兼容**：上传 Worker 并开启 `workers.dev` 路由后，客户端流式推送实时步骤并对 `/api/bootstrap` 自动执行指数退避重试（消除新子域边缘传播初期的瞬态 `404`/`502`/`503`）且开启 `rotateOwnerToken` 保证半程重试幂等自愈；TUN Fake-IP 环境下 `coda_core::origin` 优先通过 `https://1.1.1.1/dns-query`（不可达时回退 `https://223.5.5.5/resolve`）执行无污染 DoH 解析，部署至默认 `*.workers.dev` 成功后主动提示国内团队按需绑定自定义域名。

### 4.3 双轨部署与无模型兜底

| 通道 | 适用人群与场景 | 底层机制 |
| --- | --- | --- |
| **通道 1：Coda Bot / Work 浮窗 AI 引导（主推）** | 绝大多数团队用户与零运维背景用户 | `crates/codaWork` 预检 + 部署工具 + 专属引导 Skill（只写步骤与排障话术，不写业务逻辑）+ 原生安全交互卡 |
| **通道 2：纯 GUI 手工一键部署 / 手动连接弹窗（兜底）** | 尚未配置 AI 模型、离线或偏好直接填表的用户 | 直接调用同一套 `crates/codaWork` 预检、部署与连接接口，零额外后端逻辑 |
| **通道 3：`apps/workspace` 独立 CLI / 模板部署（极客）** | 习惯 GitOps / `wrangler deploy` / 自定义 CI 的运维团队 | 独立目录零 `@coda/*` 依赖；部署后把 `Worker URL + ADMIN_SECRET` 经安全卡交给桌面端执行幂等 `/api/bootstrap` 并签发 Owner Token |

---

## 5. 统一数据模型与版本锁异步协同

### 5.1 共享 SQL Schema（本地 `rusqlite` 与在线 Cloudflare D1 同构）

离线本地库与在线 D1 数据库共享同一份 SQL 迁移定义，确保功能行为、FTS5 检索语义与归档导入导出完全一致：

| 表名 | 核心职责 | 关键字段与约束 |
| --- | --- | --- |
| `meta` | 实例与迁移元数据 | `key`、`value`（记录 `workspaceId`、`schemaVersion`、`syncMode` 缺省 `"async-cas"`、`initializedAt`） |
| `members` | 团队成员与角色 | `id`、`displayName`、`role`（`owner \| admin \| editor \| viewer`）、`tokenHash`（SHA-256 唯一索引）、`status`（`active \| revoked`）、`createdAt`；离线模式内置唯一 `localOwner` |
| `invites` | 邀请码记录 | `id`、`codeHash`、`role`、`createdBy`、`expiresAt`、`maxUses`、`usedCount`、`revokedAt` |
| `agentTokens` | 远端 MCP 最小权限令牌 | `id`、`name`、`tokenHash`、`scopesJson`（硬上限含 7 个：`kb:read`、`kb:propose`、`doc:read`、`doc:draft`、`todo:write`、`survey:summary`、`survey:read`）、`createdBy`、`lastUsedAt`、`revokedAt` |
| `spaces` | 协作空间分区 | `id`、`name`、`kind`（`general \| docs \| opsKb \| research`）、`description`、`sortOrder`、`createdAt` |
| `documents` | 在线文档、运维词条与调研报告 | `id`、`spaceId`、`parentId`、`docType`（`doc \| runbook \| report`）、`title`、`contentMd`、`contentJson`、**`revision`**（整数递增）、`metaJson`（运维服务名/环境/标签/维护人/`lastVerifiedAt`/来源溯源）、`publicSlug`、`publicConfigJson`、`updatedBy`、`updatedAt`、`deletedAt` |
| `documentsFts` | 全文检索虚表 | SQLite / D1 FTS5（索引 `title`、`contentMd`、`metaText`，支持中文预分词与前缀检索） |
| `docLocks` | 软编辑锁（在线编辑器与本地工具） | `docId`（主键）、`holderId`、`holderName`、`acquiredAt`、`expiresAt` |
| `docRevisions` | 历史版本快照 | `id`、`docId`、`revision`、`title`、`contentMd`、`changeSummary`、`authorId`、`createdAt` |
| `kbProposals` | **运维知识库强制审稿箱** | `id`、`spaceId`、`targetDocId`（空为新建，非空为修订）、`baseRevision`、`proposedTitle`、`proposedMd`、`metaJson`、`sourceKind`（`codaBot \| localMcp \| remoteMcp \| manual`）、`sourceDetail`、**`secretScanFlagsJson`**、`status`（`pending \| approved \| rejected`）、`submittedBy`、`reviewedBy`、`reviewNote`、`publishedDocId`、`createdAt`、`reviewedAt` |
| `todos` | TODO 文档便签 | `id`、`spaceId`、`title`、`bodyMd`、`status`（`todo \| doing \| done \| archived`）、`priority`（`low \| medium \| high \| urgent`）、`assigneeId`、`tagsJson`、`dueAt`、`linkedDocId`、**`revision`**、`sortOrder`、`updatedAt` |
| `surveys` | 用户调研表定义 | `id`、`spaceId`、`title`、`introMd`、`introJson`（`cover.dataUrl` 头图）、`schemaJson`（字段定义列表）、`publicSlug`、`isOpen`、`startsAt`、`endsAt`、`limitPerIp`、`privacyNotice`、`allowAttachment`、`maxFileBytes`、`turnstileSiteKey`、`linkedReportDocId`、**`revision`** |
| `surveyResponses` | 调研提交记录 | `id`、`surveyId`、`answersJson`、`isInvalid`、**`submitterIp`**（强制来自 `CF-Connecting-IP`）、`submitterIpHash`、`submitterCountry`、`userAgent`、`submittedAt` |
| `attachments` | 附件与图片元数据 | `id`、`spaceId`、`ownerType`（`doc \| todo \| surveyResponse`）、`ownerId`、`fileName`、`mime`、`sizeBytes`、`sha256`、`storageKey`、`createdBy`、`createdAt` |

Worker 另有限频专用表 `rateLimits`（不进本地库与归档）。

### 5.2 版本锁异步协同协议（`W-D3`）

为在不引入复杂 CRDT 同步引擎的前提下彻底避免多人覆盖丢数，所有写入操作采用「**硬 CAS 版本号 + 软编辑锁提示**」双层机制：

1. **软编辑锁（Advisory Lease，体验防撞）**：
   - 用户在桌面端将某篇在线文档切换为「编辑态」时，调用 `POST /api/v1/docs/:id/lock` 申请 60 秒 TTL 软锁（客户端每 25 秒自动续期，退出编辑或切页立即释放）。
   - 首次获取返回 `acquiredAt`，同一文档的代次严格递增。锁仍有效时，任何成员（含持有者本人）再次发起首次获取均返回 `409`，须等待释放或过期，或明确强制接管。续期（`renewLock`）和释放（`releaseLock`）携带首次回执的 `acquiredAt`，只作用于当前成员持有、代次相同且未过期的锁。释放保留失效行，防止同一毫秒重开后重用代次。工具 `workspaceDocLock` 续期采用 `action=acquire` 并携带代次，释放必须提供代次。
   - 旧 Worker 会忽略代次。新版宿主对续期和释放使用新路径，旧 Worker 上由 TTL 自动过期，不回退到无条件释放。新版 Worker 也拒绝缺少代次的旧解锁请求。自建空间须同步更新 Worker 才能使用完整的锁协议。
   - 其他成员打开该文档时默认进入**只读态**，顶部展示清晰提示条「`<姓名>` 正在编辑（`<相对时间>` 活跃）」，可点击「刷新最新」或在确认对方已离开时点击「强制接管编辑」。
2. **硬版本锁（Optimistic CAS，数据防丢）**：
   - 文档保存、TODO 卡片更新与调研表结构修改均必须携带 `expectedRevision`。
   - 服务端在单个 SQL 语句中原子校验并递增版本：
     `UPDATE documents SET ..., revision = revision + 1 WHERE id = ? AND revision = ?`
   - 若影响行数为 0，服务端返回 **`409 Conflict`**，响应体附带当前远端最新 `revision`、`updatedBy`、`contentMd` 与 `contentJson`。
   - 在线保存、恢复、知识库核验和审稿修订在同一 D1 批事务内写入历史、全文索引与正文。各步核对同一旧版本和未删除状态，审核另核对待审状态，成功回执取自本次写入。离线 SQLite 在提交事务前取得回执。历史只保存标题与 Markdown，恢复时清空结构化正文，单独改写 Markdown 时也不沿用过时缓存。
   - 存量同号快照保留原样，按版本号恢复时遇到多条记录拒绝自动选择。先以只读查询核对明细，本地和在线均可按文档与快照 ID 精确恢复，纯数字字符串也视为快照 ID。查询示例为 `SELECT docId, revision, id, title, contentMd, authorId, createdAt FROM docRevisions WHERE (docId, revision) IN (SELECT docId, revision FROM docRevisions GROUP BY docId, revision HAVING COUNT(*) > 1) ORDER BY docId, revision, createdAt`。
   - 前端收到 `409` 时**禁止静默覆写或丢失本地草稿**，立即弹出「版本冲突处理」视图：展示本地版本与远端最新版的双栏 Diff，提供「合并后保存」「另存为新文档副本」「放弃本地并加载远端」三个明确选项。
3. **结构化条目低冲突特性**：
   - TODO 便签按单条卡片做 CAS，多人同时修改不同卡片互不干扰；
   - 调研表提交为纯追加写（Append-only），零写冲突；
   - 运维知识库提案为独立草稿行，仅在人工点击「审核发布」合并入目标文档时校验 `baseRevision`。

---

## 6. 四大核心业务模块与前端界面设计（`@coda/workbench`）

### 6.1 `/work` 首页并列入口与 `/workspace` 独立布局

界面视觉严格遵循 [`docs/designSystem.md`](./designSystem.md) v3.0（冷中性浅底 / 石墨暗底、Coda Blue 只给点火与光、全局零 Emoji 与 Tabler 线性图标、卡片统一 16px 圆角且零阴影、去顶沿细线与标题分割线）：

1. **`/work` 首页（原 `/home` 升级）**：
   - 顶部轻量分段切换或并列分区展示两类工作资产：**「Workspace 协作空间」**（标注「本地」或「在线 · Worker 域名」徽章、角色徽章、待审知识库数量提示）与 **「画布工程」**（原有 `.coda.json` 工程卡片）。
   - 新建协作空间提供三条并列入口：「新建离线本地空间」「AI 引导部署在线 Cloudflare Worker（主推）」「连接已有 Worker / 粘贴邀请码」。
2. **`/workspace/:id?` 协作空间主界面**：
   - **左侧导航栏**：顶部当前空间切换器（显示连接状态与角色），下方固定四大一级分区——`TODO 便签`、`在线文档`（可展开 Space 与多级页面树）、`运维知识库`（含带角标的「待审草稿箱」入口）、`用户调研`，底部为空间设置（成员与邀请、Agent MCP Token 管理、R2/公开页配置、导入导出与离线缓存）。
   - **右侧工作区**：按所选分区渲染对应主视图，同时保持 Work 浮窗 Agent 可随时唤起（读取当前空间上下文并受 `reviewToolCall()` 审查）。

### 6.2 TODO 类文档便签

- **双视图切换**：
  - **便签墙 / 轻量看板**：按状态列（待办 / 进行中 / 已完成）或优先级分组拖拽流转，卡片内直接渲染精简 Markdown 摘要、负责人、截止日期与关联文档标签。
  - **清单文档视图**：类文档列表形式批量勾选、快速录入与按标签/负责人筛选。
- **互联能力**：在线文档内可通过 `@todo` 快捷引用或插入关联便签卡片；在 Coda Bot 或 MCP 客户端中可直接一句话创建或汇总当前待办。

### 6.3 在线文档

- **编辑底座**：直接复用 `packages/workbench` 已引入的 `@tiptap/*`（MIT 核心），补齐团队文档必备块能力：斜杠命令菜单、多级标题大纲、语法高亮代码块、Mermaid 流程图/架构图预览块、表格块、任务列表、图片块（离线存本地 `assets/`，在线配 R2 后走受控上传代理）。
- **历史快照与恢复**：每次手动保存里程碑或间隔自动留存 `docRevisions`，抽屉内支持查看历史版本 Markdown Diff 并一键恢复为新版本号（不覆写旧历史）。
- **公开只读分享（仅在线模式）**：开启后生成 `/p/<publicSlug>`，支持设置访问密码、有效期与「禁止搜索引擎索引（`noindex`）」响应头；公网页面仅以静态清洗后的 HTML 渲染正文，绝不暴露内部成员信息、历史快照或其他私密页面。

### 6.4 团队运维知识库与强制人工审核（`W-D5`）

- **结构化运维元数据**：每条运维词条（`docType = "runbook"`）顶部提供标准化属性条——`所属服务`、`适用环境`、`严重等级/分类`、`维护人`、`最近核验日期（lastVerifiedAt）`、`来源溯源（会话/工单/MCP 客户端）`；超过 30 天未核验（含从未核验）的词条自动标黄提示待复核（周期目前固定为 30 天，不可配置；过期巡检联动 `routine` 提醒未落地）。
- **强制人工审核流水线**：
  1. AI 总结（来自 Coda Bot、Work 浮窗、本机 MCP 或远端 Worker `/mcp`）只能调用 `workspaceKbPropose` 写入 `kbProposals`（状态固定为 `pending`）。
  2. 写入前在 Rust 端与 Worker 端双重执行 **Secret Scanner 脱敏预检**（识别私钥块、常见云厂商与模型 API Key、JWT、Bearer 串、数据库含密连接串等），命中项记录至 `secretScanFlagsJson`。
  3. 具备 `owner / admin / editor` 权限的成员在桌面端「待审草稿箱」查看列表，点开后呈现：来源摘要、脱敏告警横幅（命中项标红高亮）、**新旧版本 Markdown Diff**（修订场景）或全文预览（新建场景）。
  4. 审核人可执行三项动作：**「编辑后发布」**（允许顺手修掉敏感信息或润色再入正式库）、**「直接通过发布」**（命中高危脱敏标记时强制二次确认）、**「驳回并填写原因」**。

### 6.5 面向外部用户的调研文档与表格（`W-D2`、`W-D4`）

- **克制字段模型（不做关系型多维公式引擎）**：支持 9 种实用字段类型——单行文本、多行文本、单选、多选、量表评分（1–5 / 1–10）、数字、日期、联系方式（邮箱/手机格式校验）、文件上传（仅在线 R2 启用且表单显式勾选时可用）。
- **「调研说明文档 + 表单」一体化**：表单上方支持嵌入一段 Tiptap 富文本说明（用于呈现背景介绍、产品原型截图或对比说明），对外统一以 `/f/<publicSlug>` 单链接发出，适配移动端与桌面浏览器。
- **头图（顶图）**：调研面板可上传一张头图，贴公网表单卡片顶边显示。图存于调研行 `introJson.cover.dataUrl`（不新增表、不占附件归属类型，本地 / 在线、归档与离线缓存都随调研一起走），只收 PNG / JPEG / WebP / GIF（不收 SVG），解码后不超过 512 KiB；桌面端先把大图缩到最宽 1600px 再压缩，Worker 与本地库按同一规则校验。公网页面通过 `GET /f/<slug>/cover?v=<revision>` 单独取图，仅在问卷可填写时返回。
- **删除调研**：调研面板顶栏的删除按钮连同全部回复样本（含原始 IP）与受访者附件一起永久删除，公开链接随即失效；关联的洞察报告文档保留。不可恢复，所以只给真人（`Op::SurveysDelete` 为 `HumanOnly`），在线空间另限 owner / admin（Worker `POST /api/v1/surveys/:id/delete`）。「开放公网提交」开关仍是暂停收集（下线）的方式。
- **匿名提交与 IP 收集风控**：
  - 无需登录即可填写提交；表单顶部展示管理员可定制的隐私提示文案（明确告知将记录提交者 IP 用于防刷与去重）。
  - Worker 侧强制仅从 `request.headers.get("CF-Connecting-IP")` 提取来源 IP，同时记录 `CF-IPCountry` 与加盐哈希指纹 `submitterIpHash`，严格执行每 IP 滑动窗口限频及单问卷每 IP 最大提交数（`limitPerIp`）。
- **对内结果表与 AI 一键调研报告**：
  - 桌面端以数据表查看全部回收记录，支持按字段筛选、关键词过滤、标记无效样本、导出 CSV（导出弹层提供「保留原始 IP / 仅导出 IP 哈希指纹 / 不含 IP」三档选项）。
  - 提供「AI 生成调研洞察报告」按钮：自动将**已剥离原始 IP** 的结构化样本交给 Coda Agent 聚类分析用户高频痛点、满意度分布与原话摘录，生成带统计表与引用的 Markdown 调研报告并落回在线文档库。

---

## 7. MCP 插件规划、工具契约与接入文档规格（`W-D5`）

### 7.1 双通道同构架构（「一份实现，多处对接」）

为同时满足「Coda 桌面生态内无缝调用」与「无桌面端的服务器/CI/第三方 IDE 直连运维知识库」，采用**同一套小驼峰工具名与 JSON Schema 契约、两条接入通道**，并严格遵循 [`docs/developerWhitepaper.md`](./developerWhitepaper.md) §3.2、§4.1 与 §5.1 的原生内置工具规范：

1. **通道 A：本机 Coda 宿主通道（原生 Rust 内置工具，零 TS 工具子包）**
   - 业务实现在 `crates/codaWork`，经 `crates/codaRuntime/src/builtinTools/workspace.rs`（在 `builtinTools/mod.rs` 内置工具权威表登记，受 `work` feature 门控）统一注册进宿主 `ToolCatalog`，**严禁在 `packages/tools/*` 新建 TS 工具包**。
   - **统一使用工具组 ID `"workspace"`（R3a 改名与启动迁移已完成）**：原基础文件读写内置工具已按 [`nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md) R3a 迁入 `crates/codaRuntime/src/builtinTools/files.rs` 并更名为 `"files"`，本协作空间在 `packages/bot` 的 `builtinToolPlugins` 与 `botToolGroups` 统一使用 **`"workspace"`** 折叠工具组（未涉及协作空间时不展开，零常驻 Token 开销），实现路由 `/workspace`、Worker `apps/workspace`、卡片目录 `builtinTools/workspace/` 与工具组 `"workspace"` 全链路同名；宿主启动时**先经 `migrateLegacyWorkspaceToolToFiles` 完成旧文件工具 `workspace → files` 一次性幂等迁移（带迁移标记与旧 `readOnly` 配置特征核对）**，再挂载新 `"workspace"` 协作空间工具，彻底杜绝老用户配置或停用标记串台。
   - 同一份原生实现同时服务：Coda Bot 对话、Work 浮窗 Agent、Coda Harness，以及宿主对外 `McpHost`（本机 `/mcp` 与 `--coda-mcp-stdio`），可直接操作当前打开或指定的本地/在线协作空间。
2. **通道 B：自建 Worker 原生远端 MCP 通道（`apps/workspace` `/mcp`）**
   - 用户自部署的 `apps/workspace` Worker 原生实现标准 **MCP Streamable HTTP** 端点（`POST /mcp`），支持从远端 Linux 跳板机、GitHub Actions、Cursor、Claude Code、Codex 直接接入。
   - 使用桌面端管理员签发的独立 **Agent Token**（`Authorization: Bearer coda_ws_agent_...`），Token 权限在协议与服务端硬编码封顶为 7 个 scope（只读、审稿箱提案、TODO 写入、文档草稿、去 IP 调研样本），**物理上无法越权发布知识库、删除文档或拉取调研原始 IP**。

### 7.2 统一工具契约与 `reviewToolCall()` 分级表（组 ID：`workspace`）

> 工具共 **35 个**，开放给内嵌 codacli、外部 ACP 内核与本机 / 远端 MCP。完整工具表（风险、子集、出口、不可信标记与对应路由）、只给真人的操作清单与三个出口的认证、授权卡规则唯一以 [`workWorkspaceToolkitDesign.md`](./workWorkspaceToolkitDesign.md) §2–§7 为准，本节只保留分级摘要。

全部工具名严格遵守全仓小驼峰规范，且不与 `builtinTools/files.rs`（原 `workspace`）导出的文件工具重名；唯一目录为 `crates/codaWork/src/toolCatalog.rs`：

| 风险 | 工具 | `reviewToolCall()` / 执行器 |
| --- | --- | --- |
| 只读（16） | `workspaceList`、`workspaceOverview`、`workspaceSearch`、`workspaceDocList`、`workspaceDocRead`、`workspaceDocRevisions`、`workspaceKbSearch`、`workspaceKbProposals`、`workspaceTodoList`、`workspaceSurveyList`、`workspaceSurveyRead`、`workspaceSurveySummary`、`workspaceSurveyResponses`、`workspaceSurveyExportCsv`、`workspaceAttachmentRead`、`workspaceMemberList` | 自动放行；调研样本 / 统计 / CSV、附件与待审提案记为不可信来源 |
| 团队内可回滚写入（9） | `workspaceCacheSync`、`workspaceDocDraft`、`workspaceDocSave`、`workspaceDocLock`、`workspaceDocVerify`、`workspaceSpaceUpsert`、`workspaceKbPropose`、`workspaceTodoUpsert`、`workspaceSurveyValidity` | 严格模式询问、自动模式放行；写入一律 CAS 或进待审稿箱（`W-D3`、`W-D5`） |
| 条件授权卡（2） | `workspaceSurveyUpsert`（开放收集或改已开放调研）、`workspaceDocShare`（开启公开分享） | 触及公网暴露时**执行器**强制弹主人授权卡，其余按写入分级；新建调研默认不开放 |
| 强制授权卡（5） | `workspaceDocDelete`、`workspaceDocRestore`、`workspaceTodoDelete`、`workspaceSurveyImportCsv`、`workspaceAttachmentUpload` | 执行器每次弹主人授权卡（不受权限模式豁免）；外部来源的卡只在 Coda 桌面弹 |
| 仅本机主人（3） | `workspaceCfPreflight`、`workspaceCfDeploy`、`openInWorkspace` | 只在 Coda 对话；CF 凭据只经 `cfDeployCard.vue` 直交 Rust 内存（`W-D11`） |

**只给真人、绝不做成工具的操作**（在 `crates/codaRuntime/src/routes/workspaceCollab/mod.rs` 的 `Op::binding()` 登记为 `HumanOnly`）：运维知识库审稿发布与驳回（`W-D5`）、成员角色升降与停用、邀请码与 Agent Token 的签发 / 查看 / 吊销、调研原始 IP（`submitterIp`）读取与导出、删除调研（连同回复样本与附件永久删除）、CF 凭据明文入模、新建 / 打开 / 连接 / 切换地址 / 移除整个协作空间、整空间归档导入导出，以及工具包自身的授权收件箱与授权管理。远端 Worker `/mcp` 只提供出口为 `everywhere` 的 15 个工具，不提供任何需要授权卡的工具。

### 7.3 宿主登记点（对齐白皮书 §2.5、§3.4 与 §6.1）

协作空间工具与路由在以下位置登记，新增或改动时按 [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 同步全部登记点：

| 登记位置 | 要求 | 说明 |
| --- | --- | --- |
| `crates/codaWork/src/tools.rs` 与 `crates/codaRuntime/src/builtinTools/{workspace,mod}.rs` | **必须** | 注册 `workspace` 原生内置工具规格、配置校验与执行器，消费一次性 `ApprovedCall` 并响应 `CancellationToken` |
| `packages/bot/src/index.ts`（`reviewToolCall`、`builtinToolPlugins`、`botToolGroups`、`botPresets`） | **必须** | 逐项登记 35 个小驼峰工具名（`workspaceTools`）、进度文案与按风险的审查分级（`autoTools` / `workspaceWriteReasons` / `workspaceCardTools`）与 `"workspace"` 折叠组，并添加带 `requiresModule: "work"` 的 Cloudflare 部署引导预设 |
| `apps/desktop/web/src/components/bot/botToolLabels.ts` | **必须** | 在 `toolActions` 中为 35 个工具登记 `[动词, 宾语]` 对话进度行标签 |
| `crates/codaRuntime/src/{plugins/installer.rs,approval/guard.rs,tools/entries.rs}` | **必须** | 插件保留名单（35 个）、不可信来源（污点）与团队排除（带授权卡的工具） |
| `crates/codaRuntime/src/workspaceToolkit/` 与 `apps/desktop/web/src/components/builtinTools/workspace/workspaceApprovalStack.vue` | **必须** | 调用方抽象、外部授权收件箱、`coda_wst_` 授权与 ACP 组合注入；桌面根部的外部授权卡（见 [`workWorkspaceToolkitDesign.md`](./workWorkspaceToolkitDesign.md) §3–§6） |
| `apps/desktop/web/src/components/builtinTools/registry.ts` | **必须** | 以动态 `import()` 按需懒加载登记 `workspace/cfDeployCard.vue` 与 `workspace/openWorkspaceCard.vue` |
| `crates/codaRuntime/src/routes/workspaceCollab/`（经 `routes/mod.rs` 挂载）、`crates/codaWork/src/lib.rs` 与 `packages/contracts/frontendApi.json` | **必须** | 登记全部 `/api/workspace/*`（单数，与既有本机目录路由 `/api/workspaces/*` 复数严格区分不混用）原生路由至 C4 清单与 `isWorkRoutePath`（确保非 Work 独立 App 按 `--no-default-features` 完整裁剪）；复用 `guard::devicePolicy`、`guard::localClient`（CF 部署与凭据管理路由仅限本机，同步纳入非本机 `403` 守卫）、`guard::appRequest` 与 `{ code, data, message }` 响应信封；Android `mobileLocalApiAllowlist` 一期不开放 |
| `packages/contracts` → `crates/codaContracts` 与 `crates/codaWork` | **必须** | 57 条业务 + 6 条工具包管理 `/api/workspace/*` 路由（共 63 条）已登记进 C4 `frontendApi.json`，每条路由在 `Op::binding()` 归入工具或「只给真人」，`validate:inventory` 交叉核对（[`workWorkspaceToolkitDesign.md`](./workWorkspaceToolkitDesign.md) §8）；协作空间前后端与 Worker 共享 TS 类型位于 `@coda/contracts/workspace`，Rust 侧领域结构与语义校验位于 `crates/codaWork/src/types.rs`（`crates/codaContracts/src/generated.rs` 专司 C1–C4 核心契约生成），遵守「`serde` 反序列化不等于授权」红线 |
| `crates/codaRuntime/readme.md` 与 `crates/codaWork/readme.md` | **必须** | 同步原生内置工具与协作空间模块目录说明 |

### 7.4 MCP 接入文档与资源规范

改动工具时同步维护：

1. **[`docs/workspaceMcpGuide.md`](./workspaceMcpGuide.md)（用户与运维接入指南）**：
   - 本机 Coda MCP 与远端 `apps/workspace` `/mcp` 的选型对照；
   - 桌面端生成、轮换与吊销 Agent Token 的操作指引；
   - **Claude Code、Cursor、Codex、Coda Harness 及通用 HTTP 脚本**的复制即用 JSON 配置示例；
   - 完整工具参数 Schema、错误码（含 `409` 版本冲突与脱敏告警字段）及排查清单。
2. **MCP Resource `coda://workspace/ops-kb-skill`（宿主内置 `crates/codaWork/src/opsKbSkill.md`，Worker 内联于 `apps/workspace/src/mcp.ts`，两份同步维护）**：
   - 通过 MCP `resources/read` 暴露标准化《团队运维知识库自动总结规范》，指导外部 Agent 在调用 `workspaceKbPropose` 前先检索已有词条避免重复新建、按统一章节（`现象 → 影响范围 → 排查命令 → 根因定位 → 止血与修复 → 后续预防`）组织正文、并主动移除日志中的密钥与个人隐私字段。

---

## 8. 安全、风控与合规底线

1. **凭据隔离、钥匙串硬错误与零泄漏（对齐白皮书 §2.3 & §4.4）**：
   - 桌面端保存的在线空间成员 Token 统一经 `coda_core` 存入 OS 钥匙串（`vaultState` 仅存非机密元数据与 opaque handle），绝不提供 `getToken` 类读取接口，不落 `settings.json`、`localStorage` 或前端状态；
   - **钥匙串硬错误准则**：OS 钥匙串不可用、未解锁或权限被拒时，必须直接返回明确错误码（`503`/`401`/`403`/`409`），**严禁静默降级回内存明文或旧版加密文件**；
   - 部署期 CF API Token 与 `ADMIN_SECRET` 严格走 `cfDeployCard.vue` 原生安全交互卡直交 Rust 内存，用完即清，绝不落盘、不入对话历史；
   - 管理与配置输出统一经宿主 `redactSecrets` 脱敏为 `"[REDACTED]"`；保存接口收到 `"[REDACTED]"` 时直接报错拒绝，防止意外覆写密钥；工具与配置管理仅接受满足 `caller.localOwner` 的本机桌面工作区页与已认证同账号接力工作区页（本地配对受限设备等非主人调用方返回 `403`），CF 部署接口进一步限定仅本机桌面端可调用（配对设备与接力均返回 `403`）；
   - Worker 数据库仅存成员 Token、邀请码与 Agent Token 的 SHA-256 哈希，且校验使用常量时间比对。
2. **原生工具执行与出站网络边界（对齐白皮书 §3.1 & §3.2）**：
   - 全部 `workspace` 协作空间原生工具必须先通过 `toolsForSender()` 与 `reviewToolCall()` 审查并消费一次性 `ApprovedCall`，响应 `CancellationToken` 取消与具名挂钟超时上限；
   - 桌面端连接自定义 Worker 与 Cloudflare REST API 均由 Rust 侧复用宿主受信出站客户端执行：强制 HTTPS、禁止自动跟随跨源重定向、**每次连接核验全部 DNS 解析结果并固定实际远端公网 IP**，阻断回环/私网/链路本地/云元数据 SSRF（仅开发模式显式放行回环调试地址），并按白皮书 §3.1 #3 统一处理 `198.18.0.0/15` TUN Fake-IP（混有真实公网 IP 时仅连真实公网 IP，纯 Fake-IP 或混入其他保留地址整笔拒绝）。
3. **运维知识库防泄密（Secret Scanner）**：
   - 针对 `workspaceKbPropose` 的输入在客户端与 Worker 双侧执行确定性规则扫描（PEM 私钥头、常见云厂商 AK/SK、模型 API Key 前缀、Bearer/Basic 凭据、含密码 URI 等），命中项强制附带告警行号与类型写入 `secretScanFlagsJson`，前端审稿箱标红阻断一键放行。
4. **匿名调研与 IP 采集边界**：
   - Worker 严格从 `CF-Connecting-IP` 获取来源 IP，忽略伪造的 `X-Forwarded-For` / `X-Real-IP`；
   - 强制执行 IP 速率限制与单表每 IP 提交配额；请求体设置严格体积上限（纯文本 JSON ≤ `128 KiB`）；
   - 公开页面强制安全响应头（`Content-Security-Policy`、`X-Content-Type-Options: nosniff`、`Referrer-Policy: no-referrer`、`X-Frame-Options: DENY`），Markdown 渲染输出严格做 HTML 转义与白名单清洗防 XSS；
   - 匿名表单附件上传默认关闭，仅当 R2 已绑定且管理员显式开启并限定单文件上限（如 ≤ `10 MiB`）与安全 MIME 白名单时放行，拒绝可执行文件与 SVG/HTML 直出；
   - 面向模型的工具（`workspaceSurveySummary`、`workspaceSurveyResponses`、`workspaceSurveyExportCsv`）强制剥离原始 IP（样本还剥离 IP 哈希与 User-Agent，CSV 只允许加盐哈希或不含 IP），防止将外部受访者 IP 泄露给第三方模型供应商；原始 IP 导出只给真人。
5. **工程纪律**：测试、验证与多语言边界按 [`AGENTS.md`](../AGENTS.md) 与白皮书 §6.3 执行；协作空间验证以 `typecheck`、`cargo check/clippy --workspace --locked`、`wrangler dev` 及隔离 `CODA_DEV_ROOT` 实机运行完成。

---

## 9. 分阶段实施路线（W0 → W3）

### 9.1 分期里程碑

| 阶段 | 交付范围 | 状态 |
| --- | --- | --- |
| **W0（立项定稿）** | 本文定稿，拍板 `W-D1`～`W-D11`，原文件工具经 R3a 改名 `"files"`、协作空间统一用 `"workspace"` | 已完成 |
| **W1a（路由正名与底座）** | `/home → /work`、`/workspace → /workbench`、新增 `/workspace`；离线 SQLite / D1 共享 Schema、`crates/codaWork` 本地存储与钥匙串凭据、C4 路由登记；`apps/workspace` 零 Bun Worker（D1 + 可选 R2、幂等 `/api/bootstrap`、成员 / 邀请、CAS、`/p/*` 与 `/f/*`、远端 `/mcp`），经 `crates/codaBundler` 构建期内嵌 | 已完成 |
| **W1b（四大业务与 AI 部署引导 MVP）** | `/work` 首页并列入口与 `/workspace` 四模块界面；Rust CF 一键部署引擎、`builtinTools/workspace/{cfDeployCard,openWorkspaceCard}.vue`、Coda Bot / Work 浮窗引导预设与手工兜底；§7.3 全部宿主登记；[`workspaceMcpGuide.md`](./workspaceMcpGuide.md) 与 MCP Resource（`crates/codaWork/src/opsKbSkill.md`） | 已落地并本地实测；**连接真实 Cloudflare 账号的一键部署待验收**（有 R2 与未开 R2 降级、CF Token 零入模及历史回放、跨租户双桌面软锁 / `409` 合并、公网匿名填表 `CF-Connecting-IP` 与限频、远端 `/mcp` 提交审稿发布） |
| **W2（离线流转与运维深化）** | 便携归档 `.codaWorkspace.zip` 本地 ↔ 在线导入导出、在线空间只读离线缓存、调研 Turnstile 防刷开关、运维词条过期巡检联动 `routine` 提醒 | 前三项已落地；`routine` 提醒未做 |
| **W3（按需演进）** | 可选 Durable Objects + Yjs 实时协同（不破坏现有表结构）、混合向量检索、可选 Coda SSO 跨租户成员绑定 | 按团队反馈另行立项 |
