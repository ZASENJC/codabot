# Coda for Science 立项与架构设计

> 状态（2026-12-10）：S0 定稿、S1a 与 S1b 已合入 `dev`（10 个工具经宿主与对外 MCP 统一注册、`TurnApproval` / `reviewToolCall()` 审查闭环、`coda-science` 可选链接裁剪、签名模块包与 macOS arm64 独立 App 本机共存已验证）。待执行：线上付费多模态 OCR、真实付费模型圆桌与文稿面板端到端桌面手测，Windows / Linux 独立 App 打包验证（三平台独立 App 对外发布归 S3）。
> 权威边界：全仓通用红线服从 [`AGENTS.md`](../AGENTS.md)，客户端单 Rust 宿主、C1–C4 契约与插件规范服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)，产品系列公共规则服从 [`docs/productFamily.md`](./productFamily.md) 第 1–6 节。本文档是 **Coda for Science**（产品 ID `science`）立项范围、模块与独立 App 双形态边界、嵌入 Coda Bot 机制、工作区布局、核心模块与分期路线的唯一设计文档。

---

## 1. 产品定位与已定决策

### 1.1 目标用户与核心形态

Coda for Science 面向**社科/文科研究者**及**重度纯 API 科研用户**（覆盖生医、理工预印本追踪与定量分析场景），仅提供桌面端（Windows x64、macOS arm64、Linux x64），支持**装入 Coda Bot 的按需下载模块**与**独立桌面 App** 两种安装形态。

产品核心围绕**「强对话（异构多模型圆桌） + 本地透明知识库 + 强制论文独立工作区」**构建：优先解决深度学术思辨、多模型交叉纠偏、合规文献获取入库与科研图表可复现留痕，不做重型代码 IDE。

### 1.2 S0 关键立项决策（2026-12-02）

| 编号 | 议题 | 决定 | 落实章节 |
| --- | --- | --- | --- |
| S-D1 | 工作区边界 | **不做无工作区支持**。进入 Science 必须打开或新建一个论文独立工作区（一论文一工作区）；任何无工作区的自由对话与日常泛读均只在 **Coda Bot** 中进行 | §2.1、§2.3、§4 |
| S-D2 | 零 IDE 化边界 | Science **不内置代码编辑器、终端等任何 IDE 功能**。科研绘图仅展示「图表渲染结果 + 只读源码 `diff` + 一键回滚重跑」；复杂代码编辑与调试由宿主转接同工作区的 **Coda Harness** | §2.2、§3.1、§5.3 |
| S-D3 | 异构多模型讨论交互 | **可调流程的结构化圆桌与自由 `@` 插话结合**。支持选定 2–4 个异构模型席位并灵活配置首轮发言方式（并行盲答 / 顺序接力）、交叉评议与主持收束独立开关、1–5 轮多轮共识迭代（支持达成共识即提前停止）与可选自定义流程规则；运行中途用户可随时发全局插话修正方向，或单独 `@模型席位` 打断/追问 | §5.2 |
| S-D4 | PDF（含 OCR）转译引擎 | 首期由本地受限子进程栅格化 PDF 页面后，**直连模型网关 `/v1`（或显式配置的离线自定义供应商）多模态视觉模型**转写为 Markdown（含公式与表格），不内置大体积本地 OCR 权重；专用解析 API 留作后续迭代 | §5.1 |
| S-D5 | 学术信源与每日推送 | 内置 `arXiv`、`bioRxiv / medRxiv`、`PubMed / PMC`、`OpenAlex（配合 Crossref）` 四大免费公开 API 工具（后续补通用期刊 RSS），严禁爬虫破解反爬或绕过人机验证；跨课题日常“bio推送 / 文献早报”在 **Coda Bot** 借力既有 `routine` 例行任务承接，课题定向检索、引文滚雪球与防撞车雷达落在 **Science 论文工作区** | §2.3、§5.1 |
| S-D6 | 联网搜索协同 | 不另建“学术版 Tavily 插件”，统一复用并轻量升级内置 `webSearch`（扩展按次调用的 `includeDomains`、`excludeDomains`、`timeRange`、`depth` 参数及默认黑名单配置，不写外部 `~/.tavily` 文件）；信源权威分级在 Science 提示词策略层约束 | §5.4 |
| S-D7 | Coda Bot 嵌入方式 | 在 Coda Bot 内按 `Missing \| Installed \| Enabled` 三态门控：工具经 `botToolGroups` 的 `"science"` 折叠组按需展开（零常驻 Token 膨胀），后端 100% 由 `crates/codaScience` 原生直调，不依赖前端在后台挂载页面 | §2.3、§6 |
| S-D8 | 文稿编辑器、引文与多格式原生直编 | `manuscript/` 与 `knowledge/*.md` 统一在右栏使用 TipTap 3 所见即所得富文本编辑器（支持 Markdown 源码切换、KaTeX 公式、大纲导航）；支持**分层多格式原生直编与导入分流**：工作区已有文件或导入后的文本类（11 种）与无损可往返原生富文本（`.docx`/`.docm`/`.odt`/`.rtf`/`.html`/`.doc` 等）直接打开即可编辑、AI 改稿与原位保存（其中无损 `.docx`/`.docm`/`.odt`/`.html` 保留原样式、页眉页脚与媒体壳层，首次覆盖自动备份原件至 `.coda/science/backups/`），工作区已有的旧版二进制 `.doc` 或含不可往返元素的原件保持只读并支持一键转为 `.md` 或 `.docx`，而界面「导入文稿」遇到 `.pdf`/`.epub`/`.pptx`/`.xlsx`/`.csv`/`.tsv` 等非直接可编辑格式时直接提取正文并创建为 `manuscript/<slug>.md`；支持将单段 `.docx`/`.docm` 待审 AI 修改建议直接以 Word 原生修订追踪（`<w:del>`/`<w:ins>` + `word/comments.xml`）写回原稿或导出 `docxTrackChanges`（共 8 种导出格式）；引文采用 Pandoc 标准 `[@citeKey]` / `[@citeKey, p. N]`，对齐 `references.bib` 并支持悬停回看原文页 | §3.1、§5.5 |
| S-D9 | 文稿面板位置与一键放大 | 文稿位于右栏「文稿」Tab，支持一键放大为「左大纲 + 居中限宽写作区」，并允许从右上角滑出右侧 Coda 对话/圆桌抽屉（保活流式状态） | §3.1 |
| S-D10 | AI 改稿与权限边界 | 新增统一原生工具 `scienceManuscript`（对接对话、Bot 折叠组与对外 MCP），按「改工作区」登记 `reviewToolCall()`；`proposeEdit` 仅写入 `.coda/science/suggestions/` 账本，由作者在正文内联 diff 逐条接受或拒绝，绝不直接覆写原文 | §5.5、§6 |
| S-D11 | 划词「插入文稿」策略 | 文献/知识卡/回复划词点击「插入文稿」时，默认以 Markdown 引用块插入（文献自动附带 `[@citeKey, p. N]`）；若当前未打开文稿则弹出文稿选择器（可选已有文稿或直接新建） | §3.1 |
| S-D12 | 「让圆桌挑刺」上稿节奏 | 文稿内划词「让圆桌挑刺」先完成多模型盲答、互评与主持收束，不在收束时自动改稿；由用户在主持收束卡手动点击「转为文稿修改建议」后再生成内联 diff | §3.1、§5.2 |

---

## 2. 双安装形态边界与生态协同

### 2.1 「Coda Bot 模块」与「独立桌面 App」边界对照

两种形态共用同一套 Tauri 2 外壳源码、共用 Rust 核心（`codaCore`、`codaRuntime`、`codaKernel`、`codaPluginHost`）、同一份后端 crate（`crates/codaScience`）与同一份前端包（`packages/science`），按构建档组装：

| 维度 | 形态一：作为模块装进 Coda Bot | 形态二：Coda for Science 独立桌面 App |
| --- | --- | --- |
| **二进制链接与前端分发** | `coda-science` 随宿主常驻链接；前端 `@coda/science` 不进安装包，在「设置 → 模块」按需下载同版本 Ed25519 签名包（`kind: "science"`） | 构建档仅链接共用核心 + `coda-science`（不链 Work / Harness 后端）；`@coda/science` 前端直接随安装包内置 |
| **进程、身份与数据目录** | 与 Coda Bot 同进程，共用 SSO 登录态、`settings.json`、系统钥匙串句柄、全局记忆库与插件配置 | 独立进程、独立 Bundle ID（`local.coda.science`）、独立数据目录（`data-science`）与独立钥匙串条目；更新清单与签名绑定 App 身份防互相冒用 |
| **启动落点与一级入口** | 启动默认进 `Coda`；顶部一级入口按可用性依次显示 `Coda · Work · Harness · Science · News` | 无一级入口切换栏，启动直接进入 Science「论文工作区选择 / 新建页」（或恢复上次打开的论文工作区） |
| **周边能力范围** | 享有完整 Coda Bot 本体能力：无工作区对话、多角色卡、`routine` 定时文献早报、QQ/邮箱连接器、手机同账号接力 | **剔除个人伴侣界面**：不含 Coda 闲聊卡牌栏、角色卡、桌宠、QQ/邮箱连接器与聊天定时推送；保留账号、网关/离线供应商、通用工具插件（如 `webSearch`）、对外 MCP 与全部论文工作区能力 |
| **文献推送形态差异** | 跨课题日常“bio推送 / 顶刊早报”由 Coda Bot 卡片 + `routine` 定时任务（及可选 QQ 转发、手机接力）承接 | 聚焦论文工作区内的「本课题文献雷达」（打开工作区或手动刷新拉取关联新稿）及 Science 首页轻量的「信源订阅收件箱」（只读拉取并一键导入目标论文工作区） |
| **同机共存与跨模块联动** | 进程内由宿主直接转接（Coda 一键打开 Science 工作区；Science 图表一键切同目录 Harness） | 与本机 Coda Bot 互为独立进程，不直连私有通道；同时打开同一本地论文文件夹（`.coda.json`）时，依赖 **M6 跨进程工程文件锁**保证单写者占用，他端接管须用户确认 |

### 2.2 与兄弟产品的职责切分

- **Coda Bot（宿主本体）**：负责账号、模型路由、钥匙串凭据、`reviewToolCall()` 审查、无工作区自由探索、跨课题例行文献早报推送，以及 S0 第 4 条要求的**宿主共用前置能力**（见 §7.1）。
- **Coda for Work**：首期与 Science 无直接耦合；后续 S2「可视化研究流程」立项时优先评估复用 Work 画布与节点体系（经宿主桥接），不在 `packages/science` 内重复实现第二套节点流引擎。
- **Coda Harness**：承担完整代码编写、Git 交互与终端调试。Science 内涉及复杂数据处理工程或需手工精修绘图脚本时，当 Harness 可用则显示「在 Harness 中打开」按钮，由宿主在同一论文工作区目录转接。

### 2.3 Science 模块嵌入 Coda Bot 的工作机制

```mermaid
flowchart LR
  subgraph rust["crates/codaScience（常驻宿主原生层）"]
    feed["literatureSearch / Feed<br/>arXiv · bioRxiv · PubMed · OpenAlex"]
    ingest["scienceKnowledge<br/>OA 下载 / Zotero 只读同步 → 网关多模态 OCR"]
    proj["list / createScienceProject"]
  end

  subgraph bot["Coda Bot（/coda 无工作区场景）"]
    group["loadTools('science') 按需展开"]
    timer["routine 每日定时早报 / 手机接力阅读"]
    card["openInScience 跳转卡片"]
  end

  subgraph sci["@coda/science（/science 强制论文工作区）"]
    ws["左栏：文献与知识库 · 中栏：异构多模型圆桌 · 右栏：原文对照与图表留痕"]
  end

  bot --> group
  timer --> feed
  group --> proj & ingest & card
  ingest --> ws
  card -- "路由切入并绑定工作区租约" --> ws
```

装入 Coda Bot 后，宿主严格按 `<data>/science/current.json`（验签通过且版本匹配）与 `settings.science.enabled` 执行**三态门控**（对齐 Work 现有机制）：

| 状态 | 判定条件 | 顶栏入口与 `/science` 路由 | Coda Bot 折叠工具组 `"science"` | `openInScience` 界面跳转 | 对外 MCP 暴露 |
| --- | --- | --- | --- | --- | --- |
| **`Missing`** | 未下载签名包、验签不通过或存在 `removed` 标记 | 隐藏（访问重定向回 `/coda`） | **完全不注册**（提示词不提 Science，零额外 Token） | 停用 | 停用 |
| **`Installed`** | 签名包已就绪，但 `settings.science.enabled === false` | 隐藏（关闭前先经离开守卫保存并释放租约） | **保留可用**（已设好的每日文献早报与后台入库不断流） | 停用 | 保留纯数据工具 |
| **`Enabled`** | 签名包已就绪且开关开启（缺省开启） | 显示 `Science` 入口 | 完整可用 | 可用 | 完整可用 |

嵌入 Coda Bot 的四条交互通道：

1. **`botToolGroups` 折叠按需加载**：在 `@coda/bot` 注册折叠组 `"science"`，默认只占一行组摘要；对话涉及查文献、设推送或建论文库时，模型调用 `loadTools({ groups: ["science"] })` 展开 Science 工具，不抬高日常闲聊的首轮上下文开销。
2. **100% 纯原生进程内直调**：文献检索、OA 下载、Zotero 同步、多模态 OCR 入库与知识库读写全部在 `crates/codaScience` 内经宿主 `Leases` 与 `WriteQueue` 直接完成，**不依赖前端挂载隐藏 WebView 组件**；后台 `routine` 定时轮次与手机同账号接力均可无感调用。若目标论文工作区恰好在前端打开，后端经轻量通知触发目录树刷新。
3. **从漫谈“升舱”至论文工作区**：用户在 Coda Bot 聊出选题后，Coda 可串联 `createScienceProject` → 写入选题种子卡片 `knowledge/topicSeed.md` → 后台调用 `scienceKnowledge` 导入已筛选文献 → 输出 `openInScience` 动作卡，用户点击直接进入准备就绪的论文工作区。
4. **「文献情报员」预设模板**：当处于 `Enabled` 态时，Coda Bot「新建 Coda」预设栏动态提供「文献情报员」预设，首轮通过 `askUser` 多选卡引导用户选定关注信源（如 `bioRxiv` 生信分区、`PubMed` 指定期刊、`arXiv` 分类）、关键词与推送时刻，自动创建 `routine` 每日任务。

---

## 3. 前端 `@coda/science` 界面与宿主契约

### 3.1 页面结构（克制三栏，拒绝 IDE 化）

1. **论文工作区入口页（未绑定当前论文工作区时）**：
   - 展示最近打开的论文工作区卡片列表（标题、摘要标签、文献数、图表数、最近活跃时间），提供「新建论文工作区」（选择本地文件夹并初始化目录）与「打开文件夹」（任意本地文件夹均可，尚未初始化的就地建立工作区）。新建时所选文件夹已有内容则默认直接用作工作区，空文件夹或其下已放着其他工作区时默认新建子文件夹，用户可改勾选。
   - 显示本机 Zotero 连接状态（自动探测只读库路径或本机端口）；工作区入口页的轻量「信源订阅收件箱」侧栏抽屉在 Coda Bot 模块形态与独立 App 形态下均提供。
2. **论文工作区主界面（三栏响应式布局，左右栏均可收起进入沉浸式对话）**：
   - **左栏（文献与知识脉络）**：
     - 顶部切换当前论文工作区，下方分 `文献库 (literature/)`、`知识卡片 (knowledge/)`、`文稿 (manuscript/)` 三个分组树；末尾「其他文件」只读列出工作区内用户自己的文件夹与文件（不含 `.` 开头条目；上述目录只在含有专门分组未列出的内容时补列，每个文件夹最多 300 条），文本与文稿支持的格式可在右栏只读预览，文稿格式可「转为 .md」副本到 `manuscript/`；仅桌面本机可用，接力与 iOS 不提供。
     - 支持勾选若干文献或知识卡固定为当前会话的参考上下文（Pinned References）；提供「导入文献（搜公开信源 / 从 Zotero 同步 / 拖入 PDF）」与「本课题文献雷达」按钮。
   - **中栏（强对话与异构圆桌）**：
     - 单模型研讨在原有正文、思考和工具记录之外用 `partLayout` 保存各块顺序、时间及文本字节长度。历史接口据此还原交错的 `parts`，旧会话或索引不完整时沿用原有聚合字段。单模型、圆桌和追问写入同一会话文件，超过读取上限（16 MiB）或保存失败时保留原件并返回错误。
     - 复用宿主注入的流式 Markdown（含 KaTeX 数学公式）、附件引用、思考强度选择器与工具审查授权卡。单模型研讨每轮最多请求模型 64 次（与 Coda 单聊每回合上限一致），多步任务在一轮内连续做完；用完仍要调用工具时以 `REQUEST_LIMIT` 明确暂停并提示回复「继续」，续聊历史为每条回复附带系统执行附注（工具调用摘要：名称、截断参数与成败；中途停下时的原因），不必重做已完成的步骤。
     - 输入框内提供**「单模型 / 圆桌研讨」模式切换**，开启圆桌时输入框上方展示可折叠异构模型席位与流程配置表（支持一键套用「社科思辨组」「方法论挑刺组」等分层选模组合及自定义保存预设，支持切换并行盲答 / 顺序接力、配置 1–5 轮迭代与共识提前收敛、独立开关交叉互评与主持综合、填写可选流程规则）；会话加载与模型运行期间，输入框正上方展示**情境化五态矢量动画状态条**（`点阵下落` 对应深度思考与多步推理、`书本翻页` 对应文献/Zotero/知识库查阅检索与文稿研读、`像素扫描` 对应科研绘图与多模态视觉 OCR、`地球自转` 对应公开信源拉取/外部联网检索与圆桌并发盲答/修订迭代及匿名互评、`流式文本` 对应回复正文输出、顺序接力发言与文稿修改建议撰写），圆桌运行期间同时内嵌 `@席位名` 快捷插话胶囊；消息区按折叠席位卡片展示流式输出（多轮讨论顶部提供紧凑轮次切换条与弹窗跨轮回看，流式运行中自动跟随最新轮次、手动点击历史轮次后停留对比），支持点击任意席位快捷带出 `@席位名 ` 进行定向打断/追问。
     - 每轮圆桌收束卡片及单条深度回复右上角均带**「沉淀至知识库」**按钮，一键生成带来源溯源的 Markdown 卡片。
   - **右栏（上下文检视、文稿写作与图表留痕抽屉，支持一键放大）**：
     - **文献对照态**：上方或并排对照原 PDF 页与转译后的 Markdown 段落（按页码锚点同步滚动，支持外部 `openPage(page)` 精准定位）。
     - **文稿与知识卡写作态**：统一采用 **TipTap 3 所见即所得富文本编辑器**（保留 YAML frontmatter 无损溯源徽章与「富文本 / Markdown 源码」一键切换），内置 KaTeX 行内/块级公式节点、H1–H4 大纲导航、输入 `[@` 触发工作区文献 Pandoc 引文（`[@citeKey]` / `[@citeKey, p. N]`）并支持悬停回看原文页摘录与编辑页码、AI 修改建议内联 diff 逐条接受/拒绝与防漂移冲突提示、**分层多格式原生直编与壳层保留**（覆盖 36 种扩展名：工作区已有或导入的无损 `.docx`/`.docm`/`.odt`/`.rtf`/`.html`/`.doc` 与文本格式直接可编辑且 `.docx`/`.docm`/`.odt`/`.html` 保留原样式/页眉页脚/媒体壳层，首次保存自动在 `.coda/science/backups/` 留存原件备份；工作区已有的旧版 `.doc` 或含不可往返结构的原件设为只读并支持一键「转为 `.md`」或「升级/转为 `.docx`」；界面导入 `.pdf`/`.epub`/`.pptx`/`.xlsx` 等格式则直接抽取为 `manuscript/<slug>.md`）、无损 `.docx/.docm` 一键「写入 Word 原生修订与批注」，以及含「Word 修订版（`修订.docx`）」在内的 8 种学术/办公格式导出。
     - **一键放大与伴随 Coda 抽屉**：右栏顶栏提供「一键放大 / 还原」（默认 `Cmd/Ctrl+Shift+M`，可在「设置 → 通用 → 快捷键」改），放大态下左栏隐藏、大纲默认展开、写作区居中限宽，同时支持从右上角一键在右侧滑出/收起 Coda 对话与圆桌抽屉（保活同一个会话容器不中断流式生成）。
     - **科研绘图时间轴态**：展示当前图表的 `v001 → v002 → ...` 缩略图时间轴、高清矢量/位图预览、源数据哈希校验徽章（正常 / 源数据已变更告警）、**只读源码 `diff` 视图**、「回滚至此版重跑」按钮，以及（Harness 可用时）「在 Harness 中打开」入口。
     - **论文工作区记忆态（「记忆」Tab）**：复用宿主注入的共享记忆面板 `memoryPanel.vue`，以 `12px` 小卡片展示本论文工作区垂直隔离的 L0 课题摘要、S/A 级高熵研究结论与假设（支持点击卡片就地编辑、星标切换、「整理」与 `.coda/science/memories/MEMORY.md` 档案编辑）、沉淀流程技能及可折叠 B 级临时记忆；记忆完全独立于 Harness `.memory/`、个人全局记忆库与其他论文工作区。
   - **划词多引用与回复绑定（跨栏通用）**：
     - 在右栏文献转译 Markdown、知识卡、文稿及中栏助手回复中选中文字，选区上方/下方浮现**紧凑图标化悬浮工具条**（默认仅显示圆形图标，鼠标悬停或键盘聚焦时向上/下平滑浮现文字标签）：支持「引用提问」「解释」「翻译」「存为知识卡」以及**「插入文稿」**（默认按 Markdown 引用块插入，文献自动附带 `[@citeKey, p. N]`；未打开文稿时弹出文稿选择器支持选用或新建文稿）。
     - 支持在输入框多引用托盘**收集并叠加最多 8 条跨来源引用**（自动去重、单条可删、超过 1 条时带 `#1..#N` 编号与一键清空）；发送单模型研讨、异构圆桌或定向续答时，所附 `quotes` 同步持久化到 `sci-<sessionId>.json` 的用户消息及对应助手/圆桌/续答回复上，回复顶部显式渲染「回复绑定引用」胶囊（点击直接跳回原文献页、原文档或对话中被引用消息并闪烁高亮），单模型回复右上角亦提供「引用」快捷按钮。
     - 在文稿与知识卡富文本编辑态选中文字，选区上方浮现同样风格的紧凑图标悬浮条（悬停显文字）：支持**「润色改写 / 精简 / 自定义改写」**（单模型调用 `scienceManuscript(proposeEdit)` 实时在原处亮出内联 diff）、**「让圆桌挑刺」**（发起异构圆桌研讨，收束后由作者手动点击「转为文稿修改建议」生成内联 diff）与「引用提问」。
     - 公式按 KaTeX 源码还原为 `$...$`，页码徽标等界面标签以 `data-quote-skip` 排除，单次引用上限 4000 字（超出截断并在引用条提示）。暂不支持 PDF 原文 iframe 内选区。

### 3.2 包边界与 `ScienceHost` 契约

- 包位置为 `packages/science`（`@coda/science`），公开入口仅保留 `.`（导出 `installScience(host)`、`loadSciencePage()`、`scienceHostVersion` 与契约类型），不开放深层私有路径，不导入 `apps/*` 或 `@coda/workbench`、`@coda/harness`。
- 在 `@coda/contracts` 登记 `scienceHostVersion = 6`、`scienceFileNames`、`scienceFileLimits` 与 `scienceReleasePayload`（随 M1 产品模块注册表统一管理）。
- 桌面开发模式（`CODA_WEB_SCIENCE=bundled`）由源码动态导入；桌面正式构建（`CODA_WEB_SCIENCE=installed`）把 `lib/scienceSource.ts` 换成 `lib/scienceInstalled.ts`，经共用的 `moduleBundleInstalled.ts`（同时注入 `codaWorkbenchHost`、`codaHarnessHost` 与 `codaScienceHost` 全局共享依赖桥）从 `/api/science/files` 加载 `<data>/science/<ver>-<uuid>/science.{js,css}`（验签 `kind: "science"`，共用官方 Ed25519 更新公钥），并通过 `ScienceHost.pendingDirectory` 承接 `openInScience` 目标工作区跳入。线上 Web（`--mode web`）打包映射 `scienceUnavailable.ts`，绝不打包或提供 `@coda/science`。
- **模型选择与报错**：默认模型沿用 Coda 上次所选模型，旧的 `<模型>@<uuid>` 分组模型 ID 经宿主 `resolveModelChoice` 解析到当前条目，解析不到时回落到列表第一项。宿主模型桥（`crates/codaRuntime/src/science/modelBridge.rs`）把内核与网关错误映射为 Science 错误：模型已下线返回 `404 MODEL_OFFLINE`（提示重选）、协议不支持返回 `400 ENDPOINT_NOT_SUPPORTED`，网关失败沿用账号网关的统一提示文案，未扣费时注明「本次未扣费，可重试」。

---

## 4. 论文工作区磁盘布局与本地索引

### 4.1 “Markdown 原文即真相，SQLite 仅作派生索引”

所有核心科研资产均以人类可读的开放文本格式保存在用户本地文件夹内，不将文献正文或笔记锁入专有数据库，天然兼容 Obsidian、外部编辑器与后续 Git 管理：

```text
<论文工作区根目录>/
  .coda.json                      # 标准工程身份清单（复用跨端接力与工程租约）
  literature/                     # 已入库文献目录
    references.bib                # 汇总 BibTeX 题录（与各篇 meta.json 同步维护）
    <paperSlug>/
      meta.json                   # DOI、PMID/arXivId、标题、作者、年份、期刊、来源类型、PDF 哈希与解析状态
      fulltext.md                 # 多模态 OCR 转译生成的结构化 Markdown（含 <!-- page: N --> 锚点与公式）
      source.pdf                  # 可选：下载的 OA PDF 副本（Zotero 本机大附件可仅在 meta.json 记只读引用路径或按需复制）
  knowledge/                      # 沉淀的研究结论卡、综述片段与阅读笔记（.md）
    topicSeed.md                  # YAML frontmatter 记录 createdAt、sourceSessionId、sourceEntryId、citedPapers
  figures/                        # 科研绘图独立版本留痕目录
    <figId>/
      manifest.json               # 图表标题、当前激活版本与只追加的 versions[] 审计记录
      v001/
        script.py                 # 当次执行的绘图脚本只读快照（或 .r 等）
        output.svg                # 主矢量产物（及可选 output.pdf）
        preview.png               # 界面快速预览位图
  manuscript/                     # 论文正文草稿目录（文本与 .docx/.odt/.rtf/.html/.doc 直接编辑、壳层保留与只读原件转换，共覆盖 36 种格式）
  .coda/
    sessions/
      sci-<sessionId>.json        # 经 WriteQueue 与 Leases::assertWrite 原子落盘单模型与异构多模型圆桌混合历史
    science/
      index.db                    # rusqlite 派生索引库（删除后可从 literature/ 与 knowledge/ 及可编辑 manuscript/ 完整重建）
      memories/                   # 本论文工作区垂直隔离的分层记忆：memory.db（L0 摘要、S/A 条目与向量）+ ephemeral.db（低熵临时库）、MEMORY.md 档案与 skill/（与 Harness .memory/、个人库及其他课题物理隔离；Git 仓库自动写入公共 $GIT_COMMON_DIR/info/exclude；工作区在 Windows 网络共享 / WSL 上时两库用 DELETE 日志并按次进入跨进程锁，见 crates/codaRuntime/readme.md）
      suggestions/                # scienceManuscript 待审修改建议账本（§5.5）
      ocrWorkflows/               # 三阶段 OCR 审校工作流记录
      backups/                    # 首次覆盖非纯文本文稿前自动写入的只读原件原子备份（<sha256[..16]>-<name>.orig）
```

### 4.2 锁并发与轻量混合检索底座

- **研讨会话**　单模型和圆桌共用的 `sci-*.json`、协调器追加轮次和追问所用的 `rt-*.json` 在原有租约和写入队列内按原始文件摘要核对版本。首次创建使用独占写入，版本信息不写入会话 JSON。
- **并发提交**　新消息与元数据修改冲突时，统一会话最多重读一次。只向仍在、未归档且原消息前缀完整的版本追加。若旧圆桌已经迁移本轮，按 `roundId` 补齐用户提问与引用，保留新标题和追问。旧文件损坏、标识不符或读取失败时不创建空历史。
- **已归档会话的席位追问**　在请求模型前读取目标会话并确认轮次。原本已归档的会话随追问成功落盘一起恢复，取消或保存失败不恢复。若生成期间会话版本改变，只允许在仍存在且未归档的目标轮次补入本次追问，保留同时发生的改名与其他回复。
- **保存结果**　历史写入失败通过既有流式 `error` 事件返回，不再发送成功的 `done`。圆桌文件和统一历史仍独立提交，其中一份失败不代表另一份也已回滚。

- **单写者与原子落盘**：工作区内一切写入必须先通过 `coda_core::lease::Leases::assertWrite` 校验工程占用，并经 `coda_core::storage::WriteQueue` 持锁原子落盘（清单与笔记快照走 `WriteMode::Atomic`）。
- **零外部扩展的本地索引（`index.db`）**：抽取并复用 `crates/codaRuntime/src/memory/` 已验证的检索架构——基于内置 `rusqlite` FTS5（中文预切二元组 + `unicode61`）存储 `literature/` 与 `knowledge/` 的章节/页级分块（记录文件相对路径、起止行与页码锚点）；当用户在设置中启用了向量模型时，复用 `/v1/embeddings`（或自定义向量供应商）写入归一化 `Float32` 向量列，检索时以关键词 Top-20 与余弦相似度 Top-20 做 RRF（`k = 60`）混合排序，无需引入 `sqlite-vec`、FAISS 或外部向量库进程。

---

## 5. 核心后端能力设计（`crates/codaScience`）

### 5.1 学术信源获取、Zotero 联动与多模态 OCR 入库

#### 内置公开合规信源适配器

所有外部学术请求均走宿主统一受控出站客户端（强制 HTTPS、核验公网单播 DNS、禁止自动跟随跨源重定向、严格超时与响应体积上限，绝不破解反爬或绕过 CAPTCHA）：

| 信源标识 | 官方公开端点 | 检索与追新能力 | 全文获取策略 |
| --- | --- | --- | --- |
| `arxiv` | `export.arxiv.org/api/query` 及分类 RSS | 按分类（如 `cs.CL`、`q-bio.*`、`econ.*`）、关键词、作者与提交时间拉取 | 直接下载 `arxiv.org/pdf/<id>.pdf` 开放全文 |
| `biorxiv` / `medrxiv` | `api.biorxiv.org/details/{server}/{interval}/{cursor}` | 按日期区间与学科分类（如 `bioinformatics`、`genomics`）拉取增量元数据与摘要 | **不直抓 `biorxiv.org` 网页**（规避 Cloudflare 拦截）；按 DOI 优先经 **Europe PMC** 开放接口获取全文 PDF/XML，未镜像时先存题录摘要 |
| `pubmed` | `eutils.ncbi.nlm.nih.gov/entrez/eutils/` | 按期刊名（如 CNS 及其子刊）、MeSH 主题词、关键词与 `reldate` 天数精准检索 | 含 `PMCID` 的开放获取文献经 PMC OA 服务取全文包；闭源期刊保存完整摘要与 DOI |
| `openalex`（含 `crossref`） | `api.openalex.org/works`、`api.crossref.org/works` | 覆盖人文、社科、经管与理工 2.5 亿+ 文献；支持按期刊 ISSN、概念、年份、被引数检索，**原生支持正向施引（`cited_by`）与反向参考文献（`referenced_works`）滚雪球**，以及拖入 PDF 后的 DOI 题录补全 | 读取 `open_access.oa_url` 合法开放链接下载；无 OA 链接时标记为需经 Zotero 或手动补全文 |

#### 本地 Zotero 零配置只读桥接（兼顾校园网订阅期刊与中文知网）

- 桌面本机自动探测默认 Zotero 数据目录（如 `~/Zotero`）或用户指定路径：
  1. **SQLite 快照只读解析**：读取前以只读方式将 `zotero.sqlite` 拷贝/快照至宿主临时缓存再查询分类（Collections）、条目题录与 `storage/<key>/*.pdf` 附件路径，绝不写锁或修改用户的 Zotero 原库。
  2. **可选本机接口探测**：若本机 Zotero 7 正在运行且开启本地接口（`127.0.0.1:23119`，仅限本机专用客户端校验，不开放给任意插件 `fetch`），可直接读取实时集合。
- 对于知网（CNKI）、Elsevier、Springer 等受机构订阅保护的文献，用户在自己已登录校园网的浏览器中用官方 Zotero Connector 一键抓取后，Science 即可从本地 Zotero 同步该 PDF 并送入 OCR 管线。

#### 网关多模态模型分页 OCR 转译管线

1. **系统 OCR 探测与受监管 PDF 栅格化**：通过 `coda_core::systemOcr` 探测调用 macOS 系统级 Vision 实况文本 + PDFKit 辅助程序，并在 `coda_core::supervisor::processGroup` 受监督进程组（带超时强杀与输出截断）中调用受监管外部 PDF 栅格化工具（`pdftoppm`、`mutool` 或 macOS `PDFKit`）将待入库 PDF 按页渲染为最长边不超过 `2048px` 的 PNG 图像；跨平台内置栅格化内存硬上限作为后续演进项。
2. **并发视觉转写**：经宿主 `ModelAuthority` 核验模型授权并预检积分/配额后，以受控并发度（如 2–4 页并发，支持中途取消与断点续跑）调用用户选定的网关多模态模型（`/v1`）或离线自定义视觉模型，使用固定学术转写系统提示词：保留标题层级、行内与独立公式（`$...$` / `$$...$$`）、Markdown 表格及图表题注，每页头部写入 `<!-- page: N -->`。
3. **原子汇总与建索引**：全部页面完成后原子写入 `literature/<paperSlug>/fulltext.md`，更新 `meta.json` 状态为 `ready`，并增量刷新 `index.db` 分块索引。消耗模型额度的全文转译在首次触发前必须经 `reviewToolCall()` 确认或显示预计页数。

### 5.2 异构多模型圆桌与中途 `@` 插话编排

为避免单一模型“顺着用户胡说”及同系模型同质化，圆桌编排器（`RoundtableCoordinator`）在 `crates/codaScience` 原生实现：

1. **分层席位与流程配置**：
   - 每个圆桌回合包含 `2..=4` 个**研讨席位**（强制要求模型 ID 或自定义供应商组合互异，支持分别指定思考强度档位）与可选的 `1` 个**主持收束席位**（仅在开启主持综合时必填）。
   - 内置三类选模推荐槽位：**深度思辨与风险预判**（高推理档位旗舰模型）、**方法论与反方挑刺**（异构推理模型）、**轻量整理与格式归一**（高性价比快模型），套用内置预设时重置为默认单轮标准流程；自定义圆桌预设（`settings.science.roundtablePresets`）一并持久化全部流程配置，并 100% 向后兼容旧单轮预设。
   - 流程可调项（`POST /api/science/roundtable/start` 均带向后兼容默认值）：
     - **`openingMode`**：`"parallel"`（默认，首轮各席位互不可见独立盲答）或 `"sequential"`（顺序接力，按席位顺序依次发言，后席参考前席内容）。
     - **`enablePeerReview` / `enableSynthesis`**：交叉互评与主持综合独立开关（默认均开启）；关闭主持综合时不强制选择主持模型、跳过主持阶段并在记录中将 `moderator.status` 标为 `"skipped"`，前端展示极简收尾并仍支持汇总各席最终发言沉淀知识卡。
     - **`maxIterations` / `stopOnConsensus`**：最大迭代轮数支持 `1..=5` 轮（默认 `1`），开启「达成共识即停」（默认开启，且在交叉互评开启时生效）后，若全席位有效互评表决均为 `approve` 且无未消费插话则提前收敛退出；若关闭交叉互评且设多轮，则固定跑满设定轮次，每轮基于上一轮各席发言修订。
     - **`workflowInstructions`**：可选自定义流程规则（trim 后 ≤ 2000 字符），注入各阶段系统提示词用于约束每轮侧重点、收敛标准或分工要求。
2. **可调阶段与多轮迭代流转**：
   - **首轮发言（`blind`）**：按 `openingMode` 执行并发独立盲答或顺序接力，基于同一问题与工作区固定文献分块流式输出各自推演，可按需只读查阅工作区（见第 5 条）。
   - **匿名交叉评议与表决（`review`，可按开关跳过）**：将当前轮各席输出隐去真实模型名（标为 `方案 A / B / C`），并发交回各席位挑出事实无据、逻辑跳跃或内生性漏洞，并给出结构化赞成/保留/反对表决（`PeerVoteItem[]`）。
   - **多轮修订迭代（`revise`，`maxIterations > 1` 且未提前收敛时进入第 `2..=N` 轮）**：各席位携带上轮各方观点与互评意见修订自身方案，再按配置进入本轮互评或直接进入下一轮；后端通过 `iterationCompleted` 推送每轮收敛状态并在会话历史中完整保存 `iterations[]`、`completedIterations` 与 `converged`（顶层 `seats` 兼容指向末轮结果，旧单轮历史缺省 `iterations` 时自动按顶层 `seats` 回退渲染）。前端在多轮回合顶部展示紧凑轮次切换条（并在弹窗内支持跨轮翻阅），流式推进中自动跟随最新活跃轮次，用户手动切回历史轮次时停留回看对比。
   - **主持结构化收束（`synthesis`，可按开关跳过）**：全部迭代结束后，主持席位综合多轮演进与互评表决，输出「核心共识」「关键分歧对照表」「待查证文献/数据假设」三段式结论卡片。
3. **中途实时打断与 `@席位` 插话**：
   - 复用宿主 `steering` 插话队列与运行中取消机制：
     - **全局插话**：圆桌运行中用户直接发送普通追加消息时，在当前请求边界同步注入所有未结束席位的上下文（如中途补充限定条件）。
     - **定向 `@席位` 插话 / 打断**：用户输入 `@席位名` 发送时，若该席位仍在运行则在其下一边界优先注入主人原话；若本轮圆桌已进入收束或已结束，则仅唤醒被 `@` 的席位针对刚才的分歧单独续答一轮，不重跑其余无关席位以节省算力。
4. **一键入库溯源**：结论卡与单席位回复通过 `saveKnowledgeCard` 写入 `knowledge/<cardSlug>.md`，YAML frontmatter 自动记录参与席位模型清单、表决摘要、`sessionId`、`entryId` 与引用的 `paperSlug` 列表。
5. **席位只读查阅工作区**：盲答、匿名互评与 `@席位` 续答时，席位模型支持工具调用则开放 `scienceKnowledge`（search / read / list）与 `scienceManuscript`（read / listSuggestions）只读查阅当前论文工作区（宿主 `routes/science/roundtableLookup.rs`），每次请求最多 8 轮、单条结果 2 万字、累计 6 万字（超出截断并提示分段读取），每次调用照常经 `TurnApproval` / `reviewToolCall()` 审查（圆桌无授权卡通道，需确认的调用按拒绝回告模型；审查引擎未启动时席位不查阅、圆桌照常运行），查阅记录与查阅前后的过程文字写进席位思考链，交回圆桌的正文只取最后一步的回答（最后一步没有正文时回退到之前的过程文字）；写入类工具与动作一律拒绝，席位把修改意见（原文、建议改法与理由）写进回答，由研究者决定是否采纳（收束卡「转为文稿修改建议」仍按 S-D12 手动触发），工作区之外的文件读不到，需先导入工作区。席位模型不支持工具调用时只依据本次提供的材料作答，系统提示会如实说明；主持收束不开放查阅。圆桌运行中的 `@席位` 补答与收束后续答没答完时（取消除外）记为失败的补答 / 续答（`FollowUpRecord.error`，界面显示原因、不可沉淀，补答在收束提示中只注明未答完），不拖垮已完成的盲答、互评与收束。

### 5.3 科研绘图版本留痕（零 IDE 化可复现账本）

1. **受审执行与环境隔离**：Agent 根据工作区数据文件生成绘图脚本（如 Python `matplotlib`/`seaborn` 或 R `ggplot2`）后，调用 `runScienceFigure` 工具。该工具等同代码执行风险级别，必须先通过 `reviewToolCall()` 审查；执行时从系统 `PATH` 与各平台常见安装位置按序查找 Python 3 / Rscript（Windows 补 python.org 安装目录、conda / Miniforge 根目录与 CRAN R 各版本 `bin`、`bin\x64`，最后兜底 `py -3` 启动器——这些安装包默认都不加 `PATH`；macOS 补 conda / Miniforge、python.org 框架、Homebrew、R 框架与 `~/.local/bin`，Linux 补 conda / Miniforge 与 `~/.local/bin`，Unix 上插在系统目录之前以贴近终端登录 shell 的顺序，因为从 Dock / Finder 启动的进程 `PATH` 只有系统目录），全部候选排除工作区内部路径（严禁执行工作区内 `.venv` 等不可信二进制或 `uv run`），逐个以 `--version` 实测、取第一个能运行的（跳过 Microsoft Store 占位程序、坏掉的 shim 与 Python 2），找不到时报错列出已查找的位置类别与安装建议；pyenv / asdf 等 shim 管理器、conda 非 base 环境与自定义安装目录暂需自行加入系统 `PATH`（后续可加设置项指定解释器路径）。所选解释器所在目录置于子进程 `PATH` 最前，Python 启用 `PYTHONSAFEPATH=1`、R 强制携带 `--no-init-file`/`--no-site-file` 禁用 `.Rprofile` 启动自动执行，临时目录与缓存（`TMPDIR`/`MPLCONFIGDIR`/`XDG_CACHE_HOME`/`PYTHONPYCACHEPREFIX`）全部隔离至独立 `TempDir` 且保留用户级包库加载（Windows 透传定位用户包库的 `APPDATA`/`LOCALAPPDATA`），并在宿主受监督进程组 / Windows Job Object 中运行（带超时与输出截断保护）。
2. **四位一体快照落盘**：每次成功产出图像后，分配递增版本号 `v001`、`v002`…：
   - **数据锁定**：计算所有声明输入数据文件的 SHA-256 与字节大小（≤ `5 MiB` 的清洗后表格可选复制快照，大体积原始数据只记录工作区内相对路径与 SHA-256；前端打开图表时实时复核原文件哈希，不一致时显式标黄提示「源数据自该版本生成后已发生变更」）。
   - **源码只读归档**：将当次执行的脚本原样锁入 `figures/<figId>/vNNN/`。
   - **环境指纹**：记录解释器路径/版本及核心绘图与统计包版本摘要（如 `uv.lock` 哈希或实际导入包版本）。
   - **对话溯源**：在 `figures/<figId>/manifest.json` 追加记录本版本的 `sessionId`、`entryId`、生成时间与变更简述。
3. **只读对比与无损回滚**：前端仅提供双版本图像对比、脚本只读语法高亮 `diff` 与「基于此版本回滚重跑 / 继续微调」按钮；回滚不会覆写或删除任何历史 `vNNN` 目录，只更新 `currentVersion` 指针或基于旧版脚本派生新版本，确保返修审计链完整可追溯。

### 5.4 内置 `webSearch` 协同升级规格

在现有 `crates/codaRuntime/src/builtinTools/webSearch.rs` 与 `crates/codaRuntime/src/plugins/services/search.rs` 上做向后兼容增强：

1. **工具 Schema 扩展**：`web_search` 参数保留 `query` 必填，新增可选字段：
   - `includeDomains?: string[]`（最多 20 个规范化域名，如 `["stats.gov.cn", "worldbank.org"]`）
   - `excludeDomains?: string[]`（最多 20 个排除域名，与插件全局默认黑名单合并去重）
   - `timeRange?: "day" | "week" | "month" | "year"`
   - `depth?: "basic" | "advanced"`（缺省读取插件配置，默认 `"basic"`）
2. **多引擎适配**：`provider === "tavily"` 时原生映射至请求体 `include_domains`、`exclude_domains`、`time_range`、`search_depth`；`provider === "duckduckgo"` 时自动将少量域名过滤降级拼接为 `site:` / `-site:` 查询修饰并忽略 `depth`。
3. **配置与安全**：插件配置新增可选 `defaultExcludeDomains`、`defaultDepth` 及配置面板「测试连接」动作；`tavilyApiKey` 严格脱敏保管，**不写入 `~/.tavily/config.json` 等任何外部目录**。
4. **Science 信源治理**：在 `crates/codaScience` 的系统提示词中注入信源权威分级准则（统计公报、政府与国际组织、同行评议文献优先；禁止以无原始出处的自媒体或内容农场作为学术论据）。

### 5.5 文稿建议账本、原生多格式直编、Word 修订追踪与引文按页摘录（`crates/codaScience/src/manuscript.rs` & `manuscriptFormat.rs`）

1. **非破坏性修改建议账本与并发串行化**：AI（单模型、Coda Bot 折叠组、对外 MCP 或圆桌收束转建议）对 `manuscript/` 全部直接可编辑格式与 `knowledge/*.md` 提出的所有修订统一经 `scienceManuscript(action: "proposeEdit")` 提交，以 `originalText` + 上下文片段（`contextBefore`/`contextAfter`）+ `replacement` + `rationale` 落盘至 `.coda/science/suggestions/<sha256(path)[..32]>.json`（受进程内路径锁串行化、`WriteMode::Exclusive` / 原文件 SHA-256 CAS、`Leases::assertWrite` 与 `WriteQueue` 保护），**绝不直接改写原文**；账本容量受单文稿最多 200 条待审建议与序列化体积上限 8 MiB 约束，自动清理最旧已结算记录且绝不悄然丢弃待审记录（超限时显式返回 `LEDGER_FULL` / `PAYLOAD_TOO_LARGE`）。多处匹配仅在上下文消歧唯一胜出时定位，同分则拒绝猜测。
2. **正文锚定、冲突防护与状态隔离**：前端通过 ProseMirror Decoration 在不污染真实文档与撤销栈的前提下内联展示删除线与建议块；同时对公式、引文芯片与硬换行等原子节点边界做保护（拒绝跨节点内部子串匹配）。点击接受时按建议 ID 在当前文档重新计算唯一定位并核对原文，先在编辑器内执行替换事务（保留 `Cmd/Ctrl+Z` 撤销）并静默保存正文成功后，再调用 `/api/science/manuscript/suggestions/resolve` 标记 `accepted`；富文本里没有连续对应文字的建议（跨段落、表格、链接、转义字符等）改按 Markdown 源码定位，在建议对照面板逐条或批量接受，接受时按源码替换并重载编辑器；若作者修改了重叠原文导致两种定位都未命中或出现多处同分歧义，自动归入冲突提示面板供人工核对或拒绝。切换文稿或目录时销毁并重建编辑器实例以清空撤销历史；所有新建、导入与升级入口统一使用 `WriteMode::Exclusive` 独占创建（导入遇到同名自动递增候选名，重名新建返回 `409 MANUSCRIPT_EXISTS`）。非 Markdown 纯文本与标记源码（`.txt`/`.tex`/`.rst`/`.adoc`/`.org` 等）以及含图片、脚注、引用定义或原生 HTML 的 `.md` 文稿均以源码模式直编以保留完整内容（源码模式同样支持建议定位、逐条/批量接受与保存，同格式 `.tex`/`.txt` 导出直接输出原始快照不经 Markdown 转换）。
3. **原生多格式直编、无损往返防护与原件备份**：`manuscriptFormat.rs` 内置 Safe ZIP 读写、UTF-16（含代理对）/GB18030 与声明代码页（`\ansicpgN`）解码（页面、建议工具与三审三校工作流共用）及 `.doc` 四变体嗅探；对仅含可无损往返结构的 `.docx`/`.docm`/`.odt`/`.html`/`.rtf` 才允许原位直编（其中 `.docx`/`.docm` 保留未编辑原生段落 XML、样式表、`header*/footer*`、`sectPr` 与归档内媒体文件；`.odt`/`.html` 保留外层壳体并拦截带自定义样式或富标签的原件），首次覆盖非纯文本文稿前自动通过 `WriteMode::Exclusive` 在 `.coda/science/backups/` 留存不可变原件备份；若原稿正文中检测到插图/绘图对象、Word 编号/项目符号列表（`w:numPr`）、既有修订、批注锚点、脚注/尾注、原生公式、超链接/域代码、HTML 上下标/内联样式/复杂标签、ODT 自定义 `style-name`、合并单元格/嵌套表格、复杂表格单元格（含竖线 `|` 或多段落）、RTF 页眉页脚/富样式/未配对代理字符/非标准或混用代码页，或工作区已有的二进制 OLE2 `.doc`，`inspectNativeRoundtripBlockers` 与 `/api/science/knowledge/save` 会拦截原位写回（返回 `409 LOSSY_ROUNDTRIP_BLOCKED`），页面自动设为只读并引导「转为 `.md`」或「转为 `.docx`」副本（只读 `.docx` 仍加载待审建议并支持直接导出 Word 修订副本），防止原位保存丢失原生正文节点。
4. **Word 原生修订追踪（Track Changes）**：`patchDocxWithMarkdown` 支持按唯一匹配（含重叠候选枚举 + `originalText`/`contextBefore/After` 消歧，且跳过跨段落建议留待编辑器内逐条接受，防止合并段落边界导致在 Word 拒绝修订时无法恢复）在 OOXML 正文（含加粗/斜体/删除线/行内代码、表格表头与代码块）精准生成 `<w:del>`/`<w:ins>` 修订节点、在 `word/comments.xml` 写入修改依据批注（附带 `<w:commentRangeStart/End>`），并在 `word/settings.xml`（兼容自闭合 `<w:settings .../>` 根节点）自动开启 `<w:trackRevisions/>`，写回全流程与建议状态结算共用同一文稿账本互斥锁并仅对仍为 `pending` 且实际生成修订节点的建议结算 `accepted`。当前界面对无损直编的 `.docx`/`.docm` 提供原位「写入 Word 修订」（带 `expectedRevision` 哈希 CAS、写入期间只读锁定与提交前文档身份核验），对其余文稿（含只读含图/既有修订 `.docx`、`.md`、`.tex` 等）在导出菜单与建议条均提供「导出 Word 修订」生成 `<stem>-修订版.docx` 副本；从 `.docm` 导出 `.docx`（含修订版）时自动剥离 `vba*`/`activex` 部件并重置主文档内容类型。
5. **引文按页原文摘录**：`/api/science/literature/excerpt` 支持按 `citeKey` 或 `paperSlug` + 页码范围读取 `literature/<slug>/fulltext.md` 对应 `<!-- page: N -->` 分页片段（无全文时回退题录摘要），供文稿中 `[@citeKey, p. N]` 芯片悬停快速回看。

---

## 6. 工具化、MCP 与权限审查清单

遵循 [`AGENTS.md`](../AGENTS.md)“工具化与 MCP”单一实现铁律，以下工具在 `crates/codaScience` 实现并统一注册进宿主 `ToolCatalog`，同时在 `packages/bot/src/index.ts` 的 `reviewToolCall()` 登记权限分级：

| 工具名 | 核心职责 | Coda Bot（`"science"` 折叠组） | Science 工作区内对话 | 对外 MCP | `reviewToolCall()` 风险分级 |
| --- | --- | --- | --- | --- | --- |
| `literatureSearch` | 跨 `arxiv` / `biorxiv` / `pubmed` / `openalex` 关键词检索及正反向引文滚雪球 | 可用（`!= Missing`） | 常驻可用 | 可用 | 只读公开检索（自动放行） |
| `literatureFeed` | 按信源分类/期刊/日期拉取增量新稿，并按本地游标或已读 DOI 集合过滤去重 | 可用（供问答与 `routine` 早报调用） | 常驻可用（课题文献雷达） | 可用 | 只读公开检索 + 更新轻量游标（自动放行） |
| `zoteroLibrary` | 只读列出本机 Zotero 分类、搜索本地题录与关联 PDF 状态 | 可用（`!= Missing`） | 常驻可用 | 可用 | 本机外部应用数据读取（自动/完全访问放行，每次询问弹卡，受限设备禁用） |
| `listScienceProjects` | 列出本机可访问的论文独立工作区摘要 | 可用（`!= Missing`） | — | 可用 | 只读工作区列表（同 `listProjects`） |
| `createScienceProject` | 在指定本地路径初始化标准论文工作区目录与 `.coda.json` | 可用（`!= Missing`） | — | 可用 | 新建本地工程目录（改工作区外路径，需主人明确意图或授权） |
| `scienceKnowledge` | 在目标论文工作区内执行：`search`（混合检索文献与笔记）、`read`（按页精读文献，或按 `relPath` 读工作区内任意 UTF-8 文本文件）、`list`（浏览工作区目录，隐藏 `.` 开头条目，最多 300 条）、`saveCard`（沉淀结论卡）、`importPaper`（下载 OA / 同步 Zotero PDF 并执行网关多模态 OCR 入库）；`relPath` 相对工作区根目录，落在当前工作区内的绝对路径（含 WSL 的 UNC 与发行版内 Linux 写法）自动换成相对路径 | 可用（显式传 `directory`） | 常驻可用（固定当前工作区） | 可用 | `search`/`read`/`list` 只读；`saveCard` 为写工作区；`importPaper` 在 `ocrMode !== "none"` 时可能触发多模态模型计费，归入消耗模型额度与授权规则 |
| `scienceManuscript` | 读写工作区 `manuscript/` 与 `knowledge/` 文档（`path` 同样接受工作区内绝对路径；其他目录的文件报错并指向 `scienceKnowledge` 的 `read`/`list`）：`read`（切片读取）、`listSuggestions`、`proposeEdit`（写入 `.coda/science/suggestions/` 待审阅建议而不覆写原文）、`create`（新建文稿，已存在则拒绝覆盖） | 可用（`!= Missing`，需传 `directory`） | 常驻可用（固定当前工作区） | 可用 | `read`/`listSuggestions` 只读自动放行；`proposeEdit`/`create` 按「改工作区」规则审查（自动模式下当前工作区放行，严格/每次询问与跨工作区弹授权卡） |
| `runScienceFigure` | 执行工作区绘图脚本并写入 `figures/<figId>/` 四元组留痕版本，或回滚激活版本 | —（仅在论文工作区内使用） | 常驻可用 | 可用 | 等同本机脚本执行（严格走进程审查与授权卡，受限设备硬性禁用） |
| `scienceOcrWorkflow` | 执行或查看可编排三阶段系统 OCR / 多模态标黄标红校对 / 三审三校工作流（`status` / `list` / `read` / `run` / `export`） | 可用（`!= Missing`） | 常驻可用 | 可用 | `status`/`list`/`read` 只读；`run` 启用视觉审校或三审三校时按消耗模型额度审查，纯系统 OCR 与 `export` 按写工作区规则审查 |
| `openInScience` | 在对话流展示跳转卡片并让前端切入 `/science` 打开目标论文工作区 | 可用（仅 `Enabled` 且有页面时） | — | 对应 `openScienceProject` | 界面导航操作（仅对本机/同账号接力主人开放） |

Science 工作区内的单模型研讨（`/api/science/chat/stream`）另开放两项宿主工具：论文工作区垂直隔离的 `memory`（见 §3「记忆」Tab），以及宿主内置的受控浏览器 `browser`。`browser` 只在桌面本机主人回合、原生浏览器桥已装配且内置 `browser` 未在设置里停用或卸载时出现，接力与配对设备不出现；描述、参数与操作规范复用内置工具，执行与 Coda 回合共用同一份实现（含外传闸门，主人卡走研讨会话的内联授权卡），审查沿用 `reviewToolCall()` 的 `browser` 分级。研讨循环的每次工具结果都经 `ApprovedCall::finish` 记回合护栏并脱敏：调用过 `browser` 的回合带网页污点，之后 `runScienceFigure` 等非污点安全的工具按污点规则逐次确认（完全访问模式除外），`memory` 结果记入本机内容指纹供外传闸门比对。浏览器不下载文件，找到的论文经 `scienceKnowledge`（`importPaper`，DOI / arXiv 编号）导入；画面在全局常驻浏览器胶囊里查看与接管，细节见 [`browserUseDesign.md`](./browserUseDesign.md) §3.5。

---

## 7. 宿主共用前置与分阶段实施路线

### 7.1 Coda Bot 宿主共用前置项（不在 Science 重复造轮子）

以下四项属于全系列对话底座能力，在宿主（`crates/codaRuntime`、`apps/desktop/web` 与工具插件）统一补齐，Coda Bot 与 Science 直接共享（2026-12-09：第 2、3 项已随 S1b 就绪，第 4 项 [`browserUseDesign.md`](./browserUseDesign.md) B1+B2 与 B4 均已合入 `dev` 并默认开放）：

1. **对话显式指定与切换工作区体验优化**：补齐单次对话或卡片绑定本地工作区目录时的状态展示与一键切换提示。
2. **默认思考强度透明可控**：在输入框与圆桌席位上清晰展示当前模型实际生效的思考档位与预算，杜绝隐式回退不透明。
3. **消除长耗时请求偶发无回复**：加固深度推理模型与多路并发请求在长首包等待期的 SSE/NDJSON 心跳保活、超时精细分类与断流恢复提示。
4. **纯对话功能深度与高速浏览器自动化**：加固本机受控 `browser` CDP 执行器的稳定性与批量提取效率（供后续 S3 投稿状态追踪等场景直接复用）。

### 7.2 分阶段实施路线（S0 → S3）

| 阶段 | 核心交付范围 | 前置依赖与衔接点 | 验收标准 |
| --- | --- | --- | --- |
| **S0** | 立项设计定稿（本文档），明确双形态边界、Coda Bot 嵌入机制、信源方案与 MVP 范围 | — | 本文档与 [`productFamily.md`](./productFamily.md) 同步完成（2026-12-02 已完成） |
| **S1a（底座与骨架）** | ① 完成 §5.4 `webSearch` 参数与配置升级；② 在 `@coda/contracts` 扩展 `scienceHostVersion`（首版 1，现为 5）与 `scienceReleasePayload`，打通 `apps/desktop/web` 三态门控加载、`/science` 路由、`modules.vue` 管理与 `packScience.ts` / `publishRelease.ts` 通用签名包构建；③ 建立 `crates/codaScience` 与 `packages/science` 骨架，接入论文工作区入口页与目录初始化 | 衔接 M1（产品模块注册表与一级入口）与 M2（通用模块签名包管理）；开发态可先用源码直连联调 | 前端宿主契约、三态路由、`@coda/bot` 折叠组、`packScience.ts` 与 `crates/codaScience` 全仓合入、`coda-science` 可选链接裁剪与静态构建签名校验通过（2026-12-02 已完成） |
| **S1b（首期 MVP 闭环）** | ① 四大公开信源（`arXiv / bioRxiv / PubMed / OpenAlex`，含 `arXiv` OpenAlex 镜像与 `PubMed` Europe PMC 抗限流回退）检索与增量订阅工具，打通 Coda Bot `routine` 每日文献推送与「文献情报员」预设（`botPresetIds` 仅在 Science `Enabled` 时可见）；② Zotero 只读联动 + 系统 OCR / 网关多模态模型 PDF 分页转 Markdown 入库 + `index.db` 混合检索 + `scienceOcrWorkflow` 三阶段工作流；③ 异构多模型圆桌（含中途 `@` 打断插话）与结论一键转存 `knowledge/`；④ `runScienceFigure` 可信解释器隔离执行、版本留痕与只读 `diff` 回滚抽屉及顶栏「在 Harness 中打开」交接；⑤ 所见即所得富文本（TipTap 3 + KaTeX + 大纲 + `[@citeKey]` 悬停回看原文页）、右栏一键放大与滑出 Coda 抽屉、以及 `scienceManuscript` 统一工具 + 内联 diff 审阅闭环 | S1a 完成；宿主共用前置第 2（输入框与选模面板已透明展示生效思考档位）、3 项就绪 | 10 工具（含 `scienceOcrWorkflow` 与 `scienceManuscript`）宿主/MCP 统一注册与 `TurnApproval`/`reviewToolCall()` 审查闭环（含 `/api/science/chat/answer` 内联授权卡）、绘图可信解释器与缓存隔离、文稿所见即所得富文本与内联修改建议账本、`cargo check`/`clippy` 与前端构建类型检查已完成；**线上付费多模态 OCR、真实付费模型圆桌生成与文稿面板端到端桌面交互手测待执行** |
| **S2（深度写作与知识流）** | 通用期刊 RSS 订阅源、论文/专著双语对照翻译管理、引文网络可视化滚雪球视图、Obsidian 外部笔记目录双向联动、LaTeX 写作与本机受控编译预览、Git 论文版本快照、可视化研究流程（评估复用 Work 画布并生成阶段简报） | S1b 完成 | LaTeX 编译与跨目录笔记联动均遵守 `Leases` 与受监督子进程约束；课题组外部通知（如飞书 CLI）涉及多人协作时按 `productFamily.md` §4.3 单独评估，不突破本地工程边界 |
| **S3（发表闭环与独立 App）** | 成文多模型模拟同行评审（AI 审稿人报告）、投稿状态追踪（复用高速浏览器自动化）；按 M6 构建档打包发布独立的 **Coda for Science** 桌面安装包 | S1b 与 M6（跨进程工程文件锁、按 App 绑定更新签名）完成，且首次发布前经用户确认 | Windows/Linux 独立 App 打包验证与三个桌面平台独立 App 启动、登录、更新及同机 Coda Bot 跨进程工程占用接管验收通过（macOS arm64 本机共存已验证，Windows/Linux 独立安装包编译验收待执行） |
