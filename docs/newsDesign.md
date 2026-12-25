# Coda News 立项与架构设计

> 原生 iOS 只通过[电脑接力](./iosNativeDesign.md)阅读和操作资讯，不在手机安装资讯模块或启用聚合引擎。

> 状态（2026-12-11）：N0 定稿（`N-D1`～`N-D12`），N1 桌面内置模块 MVP（N1a–N1d）已随 `v0.2.1` 合入 `dev`，云端 `coda-news` Worker（`news.codabot.app`）已部署并迁至 APAC D1（开启全局 Read Replication 与 Cloudflare Workflows `NewsIngestWorkflow`）；双平台桌面 GUI 点测待做，N2 的折叠工具组已接入本地开发分支，签名包按需下载与 `routine` 早晚报仍待实现。
> 权威边界：全仓通用红线服从 [`AGENTS.md`](../AGENTS.md)，客户端单 Rust 宿主、C1–C4 契约与插件规范服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)，产品系列公共规则服从 [`docs/productFamily.md`](./productFamily.md) 第 1–6 节，前端视觉语义 Token 服从 [`docs/designSystem.md`](./designSystem.md)。本文档是 **Coda News**（产品 ID `news`）立项范围、混合聚合架构、双形态界面、Harness 间隙联动与分期路线的唯一设计文档。

---

官方信源与同步见[官方推送设计](./newsOfficialFeedDesign.md)。早晚报冻结前优先抓取两份每日简报，按最新一期去重。客户端每次最多同步三页，每页 100 条，分页失败时保留上次的 ETag。无可见内容时隐藏 X 雷达。

## 1. 产品定位与 N0 关键决策（`N-D1` ～ `N-D12`）

### 1.1 目标场景与定位

**Coda News** 面向正在使用 **Coda Harness**、**Coda for Work** 或 **Coda for Science** 的 vibe coding 与开发者用户，聚焦 AI 编程回合等待（30 秒～数分钟）的碎片间隙：

- 在左侧一级入口胶囊并列于 `Coda → Work → Harness → Science → News`，提供克制刊物式全页 `/news`；
- 同时作为宿主级全局伴随抽屉（`Cmd/Ctrl+Shift+N`），允许在不离开 Harness / Work / Coda 的情况下贴边速刷，**一边守望 Agent 运行与权限审批状态、一边逛两分钟科技与 AI 圈大事**。

### 1.2 N0 已定决策

| 编号 | 议题 | 决定 | 落实章节 |
| --- | --- | --- | --- |
| `N-D1` | 双形态入口与侧边栏关系 | 左侧一级入口全页 `/news` + 宿主级全局悬浮抽屉（`Cmd/Ctrl+Shift+N` 与边缘轻触发柄）。抽屉挂于桌面宿主顶层，不挤占 Harness 的文件/Diff/远程右栏与 Science 的文稿右栏；宽屏可选并排停靠，收起保活阅读位置，支持一键「展开全页」 | §3.1 |
| `N-D2` | 混合数据架构 | 仓库新增轻量 Cloudflare Worker（`apps/news` + D1 + Cron）负责定时抓取公开源、去重聚类与 AI 预加工；客户端新增原生 Rust crate（`crates/codaNews` + `<data>/news/news.db` SQLite）负责本地离线镜像、自定义 RSS/Atom、已读收藏、正文清洗与按需深度伴读 | §2、§4 |
| `N-D3` | 云端鉴权与成本控制 | `apps/news` 公开只读 + CDN 边缘缓存；AI 预加工仅在云端 Cron 批处理中执行，全网只算一次并设每日上限熔断；未登录与离线模型用户开箱秒看，个人自选源、已读收藏与按需锐评全部留在本机 | §4.2 |
| `N-D4` | 内容定位与默认/自选双轨 | 首期聚焦科技与 AI 新闻，开箱启用「Coda 官方每日默认新闻流」（覆盖国际开源开发、AI 模型与实验室、中文科技社区、海外社区热议、云端精选 X 热点与今日好玩开源玩具/科技梗）；支持用户自由开关官方频道及添加本地 RSS/Atom/JSON Feed 与 OPML 导入导出 | §4.1 |
| `N-D5` | X（Twitter）合规红线 | 严禁爬虫破解反爬、绕过验证码或提取 Cookie。X 圈 AI 热点**仅走云端合规渠道统一入库**并下发至官方默认流，客户端本地不做直连 X 账号 | §4.1、§4.2 |
| `N-D6` | 「间隙的乐趣」四大核心体验 | ① 30 秒高密度快讯卡 + 三口吻按需 AI 锐评（一句话吃瓜 / 极客毒舌 / 技术深挖）；② 反无限下滑的「今日 AI 早晚报」刊物感（定量 8–12 条、进度与收尾卡 + 好玩开源玩具/科技梗栏目）；③ Harness 间隙守望脉搏条 + 双向联动；④ 干净正文阅读器（原文 / 双语对照 / 划词问 Coda / 稍后看收藏与沉淀记忆） | §3.1、§3.2 |
| `N-D7` | 算力与缓存纪律 | 列表中文标题、一句话导语与早晚报编排由云端预生成（客户端零消耗）；点击触发的多口吻 AI 锐评与双语全文译文走客户端当前模型（`ModelAuthority`），按 `(itemId, kind, tone)` 持久化至本地 SQLite 缓存避免重复计费 | §4.3、§5.2 |
| `N-D8` | 不可信外部内容安全与防 SSRF | 所有新闻标题、摘要、RSS 与网页正文统一视作不可信外部输入（`untrusted`）。「发给 Coda 聊聊」与「发给 Harness 调研/试玩」**只跳转并预填输入框草稿（附不可信引用边界），绝不静默自动发送或执行**；本地 RSS 与正文抽取复用 `coda_core::origin::resolvePublicAddresses` 锁定公网 IP、仅限 `https://`、禁凭据 URL、手工限跳并封顶体积 | §3.2、§4.3 |
| `N-D9` | 标准产品模块与零互导边界 | 前端独立包 `packages/news`（`@coda/news`，`newsHostVersion = 2`），原生后端 `crates/codaNews`（`coda-news`，`news` feature），边缘聚合 `apps/news`，共享契约 `@coda/contracts/news`。前端模块包不导入 `apps/*` 或其他模块包，一切跨模块联动经 `NewsHost` 与 `/api/news/*` 完成 | §2、§5 |
| `N-D10` | N1 交付范围 | N1 聚焦 Coda Bot 桌面内置模块（源码随桌面开发/内置模式加载），不进入线上 Web（`--mode web`）、手机端与独立桌面 App | §6 |
| `N-D11` | N2 完整模块生态 | 补齐 Ed25519 按需下载签名包链路（`packNews.ts`、`BundleKind::News`、`lib/newsInstalled.ts`）、设置页完整 `Missing / Installed / Enabled` 三态管理、`@coda/bot` 的 `"news"` 折叠工具组（对外 MCP 同构且标注 `untrusted`）及 `routine` 每日早晚报推送 | §6 |
| `N-D12` | N3 后续演进 | N2 稳定后评估跨设备加密同步、Android 轻量早晚报卡片入口、扩展泛科技/播客源包及独立桌面 App 必要性 | §6 |

---

## 2. 总体架构

```mermaid
flowchart TB
  subgraph cloud["云端聚合层 apps/news（Cloudflare Worker + D1 + Cron）"]
    cron["Cron 抓取器（30m）<br/>公开科技/AI 源 + 合规 X 精选库"]
    llm["快模型预加工<br/>去重聚类 · 中文标题 · 一句话导语 · 早晚报"]
    cdn["公开只读 API + Edge Cache<br/>/v1/edition/latest · /v1/feed · /v1/channels"]
    cron --> llm --> cdn
  end

  subgraph rust["本机 Rust 宿主（crates/codaNews + codaRuntime）"]
    sync["云端增量同步与离线回退"]
    rss["本地 RSS / Atom / OPML<br/>NewsOutbound（防 SSRF）"]
    reader["HTML 原文清洗转 Clean Markdown"]
    db["SQLite（<data>/news/news.db）"]
    ai["按需伴读流（ModelAuthority）"]
    pulse["Agent 脉搏聚合（只读）<br/>codacli · interactions · AcpHub · RemoteHub"]
    mem["MemoryStore 沉淀"]
    sync --> db
    rss --> db
    reader --> db
    ai --> db
  end

  subgraph host["桌面宿主 apps/desktop/web"]
    nav["modeSwitch.vue 一级入口第 5 格"]
    drawer["App.vue 全局抽屉（Cmd/Ctrl+Shift+N）"]
    bridge["lib/news.ts（NewsHost v1）"]
  end

  subgraph pkg["独立前端包 packages/news（@coda/news）"]
    store["共享 News Store"]
    page["/news 单栏全屏刊物台"]
    panel["伴随侧边栏速刷面板"]
    store --- page
    store --- panel
  end

  cdn --> sync
  db --> bridge
  pulse --> bridge
  mem --> bridge
  bridge --> pkg
  nav --> page
  drawer --> panel
```

---

## 3. 双形态交互与 Harness 间隙联动

### 3.1 双形态布局

1. **宿主级全局伴随抽屉（`newsDrawerHost.vue` + `@coda/news` `newsDrawer.vue`）**：
   - 挂在 `apps/desktop/web/src/App.vue` 顶层；快捷键（默认 `Cmd/Ctrl+Shift+N`，可在「设置 → 通用 → 快捷键」改）切换展开/收起，`Esc` 关闭；非 `/news` 桌面页默认在右侧中部提供极简玻璃边缘触发柄（有新早晚报时亮 5px 品牌微光点，不做数字红点）。
   - 拖动边缘入口可调整高度，松手吸附到最近的左右边缘；左侧避开一级导航轨与账号入口，抽屉从同侧展开、向内调宽。位置按窗口高度比例记忆。「设置 → 模块 → Coda News → 设置 → 显示 News 边栏」默认开启，关闭时收起抽屉、隐藏入口并停用边栏快捷键，保留全页与订阅。位置和开关与宽度一样保存在本机前端存储。
   - 在本机开启边栏且模块尚未成功初始化时，宿主启动后及每 30 分钟静默同步一次云端并读取最新一期；关闭边栏或卸载时停止宿主探测并取消在途请求。首次进入全页或打开抽屉后，`@coda/news` 启动定时同步并首次回报未读状态（含无未读）才接管；首次加载失败或挂载前切走时保留宿主探测。接管后，模块每 10 分钟检查一次，距上次同步超过 30 分钟即后台同步（只刷新期次与未读数，不重载快讯列表）。
   - 宽 `420px`（支持 `360px–560px` 拖宽记忆）；宽屏（`≥ 1560px`）支持切换悬浮覆盖或停靠模式；关闭时 `v-show` 保活阅读位置与详情栈；进入 `/news` 全页自动隐藏抽屉，确保同一时刻只有一个活跃视图。
   - 顶栏 44px：`[ 早晚报 | 快讯 | 收藏 ]` + 刷新 / 展开全页 `/news` / 收起；悬浮态顶栏为单行圆角工具条，选中项用短线标识，独立卡片下方从窗口内侧向贴边方向渐进虚化并覆盖窗口顶边。两层背景模糊与面板进出同步淡入淡出。点击抽屉外部收起，抽屉自己的弹出菜单和划词工具栏除外。停靠态保留底板且点击外部不收起。点击卡片时列表淡出，底板从卡片当前矩形按[设计规范](./designSystem.md) §9.3 的 Gentle 曲线上下展开，阅读器独立淡入。标题和首屏原文或摘要按实际字位自上而下、逐行从左往右由 ASCII 跳码渐变为原文。返回时底板收回卡片位置，保留列表滚动位置。减少动态效果时直接切换，减少透明度时关闭背景虚化。
2. **一级入口全页 `/news`（`newsPage.vue`）**：
   - 左栏（频道与订阅，默认收起并记住展开状态，展开宽 224px 可调宽，窄屏自动切为左抽屉）：今日早晚报、实时快讯流、稍后看与收藏、6 个官方精选频道开关、我的本地 RSS 源、底部「管理信源 / 导入 OPML」。自定义信源可在宽窄布局下管理、刷新和导入导出。
   - 单栏全屏主舞台（列表浏览态）：占满整个工作区底板，顶部为视图标题、早晚报期次切换 / 快讯搜索排序 / 收藏筛选与刷新；滚动内容区居中排版，包含按需浮现的 **Agent 脉搏条**，早晚报按「今日头条 / 模型与工具 / 今日好玩开源玩具 / 社区热议与科技梗」固定 8–12 条组织（顶部展示已逛进度，刷完给出克制收尾卡），快讯流支持按热度/最新排序、关键词搜索与未读筛选。
   - 单栏全屏阅读态：点击任意资讯卡片即在当前工作区全屏进入正文阅读与 AI 伴读（顶部提供「返回列表」与左栏展开入口，按 `Esc` 也可返回；打开后焦点落在正文滚动区，可直接用键盘滚动；返回时保留列表滚动位置与卡片焦点；从抽屉详情点「展开全页」直接打开同一篇，从导航进入不自动打开；全页仅首屏正文或摘要使用逐字 ASCII 渐显，减少动态效果时直接显示内容）。内容列与底部联动条居中对齐，包含中英标题与跨源折叠列表、三口吻流式 AI 锐评卡（`一句话吃瓜` / `极客毒舌` / `技术深挖`）、干净正文阅读器（`原文` / `双语对照` / `中文精读` 切换与划词伴读浮窗）、底部联动条（`发给 Coda 聊聊` / `发给 Harness 调研` / `收藏` / `沉淀到记忆` / `浏览器打开`）；快捷键 `Cmd/Ctrl+Shift+M` 可在阅读与列表视图间快速切换。

### 3.2 Harness 间隙守望与双向转接

- **Agent 脉搏条**：后端路由 `GET /api/news/pulse` 与 `GET /api/news/pulse/stream`（2 秒轮询快照、`StreamKind::Persistent` 20 秒心跳、后端保留 25 秒 `settled` 状态）只读汇总本机 `codacli` 活跃回合、`interactions` 待审批卡、`AcpHub` 活跃/待审批会话、`RemoteHub` 活跃终端/待批卡与运行中 Coda Bot。前端 `agentPulseBar.vue` 按优先级排序 `waitingApproval`（琥珀脉冲）> `running`（呼吸光点 + 耗时）> `settled`（短暂完成提醒，12–15 秒渐隐退场），在 `/harness` 拉出抽屉时隐藏当前工程自身的 `running` 态以避免冗余；点击一键跳至目标 Coda 会话、Harness 工程会话（`codacli` / `acp:agy`）或远程终端/外部审批面板并收起伴随抽屉。
- **反向生产力转接**：
  - **发给 Coda 聊聊**：将新闻摘要或划词片段写入宿主中转草稿 `pendingBotNewsDraft`，路由切至 `/coda`、选中目标 Coda 并调用 `fillPrompt(..., { append: true })` 追加预填进输入框（不覆盖既有草稿、不自动发送）；
  - **发给 Harness 调研/试玩**：选择目标工程（在 `/harness` 外默认最近打开的 Harness 工程），写入 `pendingHarnessNewsDraft`，路由切至 `/harness` 并经 `HarnessHost.pendingNewsDraft` 将带不可信引用边界的结构化草稿追加预填进当前内核输入框（`codacli` 若正忙则新建空白草稿会话再预填，不自动发送）；
  - **沉淀到记忆**：调用 `POST /api/news/items/:id/remember` 写入 `MemoryStore`（`"owner"` 作用域）并附带来源 URL 溯源，按后端 `created` 标志提示新写入或命中已存在条目。

---

## 4. 信源架构与安全边界

### 4.1 开箱官方精选频道

信源只收有官方公开订阅地址或公开 API 的来源，不绕反爬、风控或登录墙；云端只保存标题、≤360 字摘要与原文链接，卡片与阅读器显示来源名与「在浏览器中打开原文」。具体清单以 `apps/news/src/sources.ts` 的 `initialSources` 为准：

- `ai_frontier`（AI 模型与前沿）：每日 AI 简报（橘鸦 AI 早报、TLDR AI；标题只有日期的日报按「来源 月-日｜第一条要闻」展示）、OpenAI / Google DeepMind / Hugging Face 博客、Simon Willison、Hugging Face Daily Papers 公开 API；
- `dev_oss`（开源与开发）：Hacker News 公开 API、GitHub 高星开源趋势、Product Hunt 公开 Feed、Lobsters JSON；
- `cn_tech`（中文科技与开发）：V2EX 公开接口、少数派 / 量子位公开 RSS（36Kr 公开 RSS 以财经快讯为主，不接入）；
- `global_buzz`（海外社区热议）：Latent Space、Interconnects、One Useful Thing 等海外 AI 博主 Newsletter RSS（Reddit 对未授权请求返回 403/429，不接入）；
- `x_radar`（X 圈 AI 热点）：严格遵守 `N-D5`，仅由云端合规渠道写入 D1 `curated_x_items` 下发；
- `fun_toys`（今日玩具与梗）：云端编排器从 Show HN、GitHub 趣味小项目与社区热帖精选 2–3 条低门槛好玩项目或轻松科技梗。

### 4.2 云端轻量聚合服务 `apps/news`

- Cloudflare Worker + APAC D1（`coda-news-apac`，开启全局 Read Replication，公开只读接口统一经 `withSession("first-unconstrained")` 命中就近读副本）+ Cloudflare Workflows（`NewsIngestWorkflow`）+ Cache API + Rate Limits + Cron Triggers，零 `@coda/*` 依赖，已绑定自定义域名 `news.codabot.app`，显式启用 Observability（Logs + Traces）与 `limits.cpu_ms: 30000`。
- Cron + Workflows：每 30 分钟触发 `coda-news-ingest` 持久化工作流，按步骤指数退避重试完成并发抓取到期源（每轮最多 24 源、4 路并发、预算 120 子请求，支持 `ETag` / `If-Modified-Since` 与失败退避）、规范化 URL 去重与标题聚类、对 Top N（默认单批 20 条）新增条目调低成本快模型生成 `{ zhTitle, oneLiner, tags, funScore }`（含每日硬上限熔断与失败配额退回）；每日 02:15 UTC（北京时间 10:15）与 10:15 UTC（北京时间 18:15）冻结早晚报快照。
- 公开只读接口：`GET /v1/health`、`GET /v1/channels`、`GET /v1/edition/latest`、`GET /v1/edition/:id`、`GET /v1/feed`。
- 受秘钥保护的运营写入接口：`POST /admin/x/ingest`、`POST /admin/edition/trigger`。

### 4.3 本地原生引擎 `crates/codaNews` 与安全守卫

- 数据落地：`<data>/news/news.db`（`rusqlite` bundled + WAL），存储云端离线镜像、用户自定义源、本地抓取条目、已读/收藏/笔记、正文清洗缓存与 AI 锐评/译文缓存。
- 安全出站（`NewsOutbound`）：复用 `coda_core::origin::resolvePublicAddresses` 锁定公网 IP 防 SSRF，强制 `https://`，禁凭据 URL，手工处理最多 5 跳重定向（每跳重验），单响应封顶 4 MiB，全程支持 `CancellationToken`。
- 路由守卫（`crates/codaRuntime/src/routes/guard.rs`）：采用精确前缀与路径段匹配，将 `/api/news/pulse`（覆盖 `/pulse` 与 `/pulse/stream`）、`/api/news/sources`（覆盖源增删改与 OPML 导入导出）、`/api/news/items/:id/remember`（路径段精确判定 `isNewsRememberPath`）纳入 `pairedLocalOnly` / `relayLocalOnly` 限权策略（`/api/news/install` / `/api/news/remove` 将在 N2 时一并纳入），并经 `guard::strictLocalWith` 限制为电脑本机主人操作（其余读取、正文抽取、已读收藏与伴读流路由通过 `guard::appRequest` 且禁止移动端访问）。

---

## 5. 原生路由与宿主契约摘要

### 5.1 `/api/news/*` 原生路由（登记于 `packages/contracts/frontendApi.json`）

| 方法 | 路径 | 职责 |
| --- | --- | --- |
| `GET` | `/api/news/bootstrap` | 一次返回频道配置、本地源、最新早晚报与未读统计 |
| `GET` | `/api/news/editions/latest` | 获取最新一期早晚报（可选 `?slot=am\|pm`）与历史期次列表 |
| `GET` | `/api/news/editions/:id` | 获取指定期次早晚报 |
| `GET` | `/api/news/feed` | 合并云端镜像与本地订阅的快讯流（支持频道/关键词/收藏/未读筛选与分页） |
| `POST` | `/api/news/refresh` | 触发云端增量同步与本地 RSS 并发刷新（带短冷却防抖） |
| `GET` | `/api/news/items/:id/article` | 抓取并清洗正文为 Clean Markdown（带本地缓存与不可抽取体面降级） |
| `POST` | `/api/news/items/:id/readState` | 更新已读、收藏、稍后看、降权与个人笔记 |
| `POST` | `/api/news/items/:id/commentary` | NDJSON 流式生成三口吻 AI 锐评或双语译文（复用 `ModelAuthority` 并落盘缓存） |
| `POST` | `/api/news/items/:id/remember` | 沉淀文章要点或划词摘录至 `MemoryStore` |
| `GET` | `/api/news/sources` | 列出官方频道状态与本地自定义 RSS 源 |
| `POST` | `/api/news/sources` | 新增本地 RSS/Atom/JSON Feed 源（即时验证安全出站与格式） |
| `PATCH` | `/api/news/sources/:id` | 更新本地源名称、分组或启停状态 |
| `DELETE` | `/api/news/sources/:id` | 删除本地源及其本地条目 |
| `POST` | `/api/news/sources/opml/import` | 导入 OPML 订阅清单并批量校验安全出站 |
| `GET` | `/api/news/sources/opml/export` | 导出当前本地订阅源为 OPML 2.0 XML |
| `GET` | `/api/news/pulse` | 只读获取当前本机 Harness / Bot Agent 脉搏快照 |
| `GET` | `/api/news/pulse/stream` | NDJSON 实时脉搏推送流（20 秒心跳） |

### 5.2 宿主契约 `NewsHost`（`newsHostVersion = 2`）

由 `apps/desktop/web/src/lib/news.ts` 注入 `@coda/news`：包含设置与模型列表、深浅主题、窗口状态与断点（`hasInsetTitlebar`、`isStandaloneApp`、`narrowScreen`、`appMode`、`locale`）、模块可用状态与工程列表（`harnessAvailable`、`harnessProjects`、`activeHarnessDirectory`）、`setHasUnread`、`openExternal`、跨模块动作（`askCoda`、`sendToHarness`、`jumpToAgentTarget`、`openFullPage`、`closeDrawer`）、提示与确认对话（`toast`、`confirmDialog`）和共享 UI 原语（`messageMarkdown`、`actionButton`、`modalDialog`、`popoverPanel`、`dropdownMenu`、`dropdownItem`、`selectBox`、`selectOption`、`textInput`、`toggleSwitch`、`spinnerIcon`、`glowField`、`thinkingOrb`、`newsMark`）。

锐评与译文的默认模型（`defaultModelId`）沿用 Coda 上次所选模型，旧的 `<模型>@<uuid>` 分组模型 ID 经 `resolveModelChoice` 解析到当前条目，解析不到时回落到列表第一项。宿主模型桥 `crates/codaRuntime/src/routes/news/modelBridge.rs` 把内核与网关错误映射为 News 错误：模型已下线返回 `404 MODEL_OFFLINE`、协议不支持返回 `400 ENDPOINT_NOT_SUPPORTED`，网关失败沿用账号网关的统一提示文案并按状态码给出 `UNAUTHORIZED` / `PAYMENT_REQUIRED` / `RATE_LIMITED` 等错误码，未扣费时注明「本次未扣费，可重试」。

---

### 5.1 Bot 与 MCP

[资讯工具](../crates/codaRuntime/src/registry/operations/news.rs)在有 News 的桌面构建注册到共享工具目录。Coda 通过 `news` 折叠组使用，外部内核按[模块调用](./botLocalKernelsDesign.md#模块调用)检索，对外 MCP 使用相同参数校验和执行器。支持检索快讯、最新或指定期刊、读取文章、更新收藏等阅读状态与笔记、刷新。文章只接受登记的条目 ID。外部资料带不可信标记，刷新错误只统计失败数。改阅读状态及刷新走写操作审查。未开放订阅凭据和用户账号操作。

## 6. 分期实施路线（N0 → N1 → N2 → N3）

| 阶段 | 内容 | 完成标准 |
| --- | --- | --- |
| **N0** | 立项定稿：本文档与文档索引同步（`docs/docMap.md`、`docs/readme.md`、`docs/productFamily.md`） | 决策 `N-D1`～`N-D12` 固化并独立提交 |
| **N1a** | 契约（`@coda/contracts/news`、`productModules`、`settingsSave`、`frontendApi.json`）+ `crates/codaNews` + `/api/news/*` 原生路由与 `agentPulse` | 已合入（`v0.2.1`） |
| **N1b** | 云端轻量聚合服务 `apps/news`（CF Worker + APAC D1 Read Replication + Workflows + Cron + 首批公开源 + 合规 X 入库 + AI 预加工与早晚报编排） | 已合入（`v0.2.1`）并已部署上线 `news.codabot.app`，部署与运维见 [`apps/news/readme.md`](../apps/news/readme.md) |
| **N1c** | `@coda/news` 前端双形态（`/news` 三栏刊物台 + 全局抽屉 + 早晚报/快讯/双语阅读器/三口吻锐评/信源管理）与桌面宿主接线 | 已合入（`v0.2.1`），`--mode web` 不打包 `@coda/news` |
| **N1d** | Harness 间隙联动（脉搏条、`askCoda`、`sendToHarness`、`remember`）、安全边界核验与文档同步 | 已合入（`v0.2.1`），本地 Worker 与桌面开发态 `/api/news/*` 端到端已联调；双平台 GUI 点测待做 |
| **N2** | Ed25519 按需下载签名包（`packNews.ts`、`BundleKind::News`、`lib/newsInstalled.ts`）、设置页三态下载删除、`@coda/bot` `"news"` 折叠工具组与 `routine` 每日早晚报 | 模块可按需下载/关闭/删除，Coda Bot 与对外 MCP 可安全调用 `"news"` 工具 |
| **N3** | 跨设备同步、Android 轻量阅读、更多频道扩展与独立 App 必要性评估 | 待 N2 稳定后单独立项评估 |
