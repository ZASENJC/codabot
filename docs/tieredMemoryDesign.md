# Coda Bot 分层记忆、周期整理与遗忘系统立项设计

> 状态（2026-12-04）：
> - **M0–M3（已落地）**：M0 立项定稿（决策 `M-D1`～`M-D9`）；M1–M3 全链路代码已在 `dev` 落地并通过全仓 `typecheck`、`frontendApi.json`（326 条路由）校验、Web 构建、`cargo check --workspace`、`cargo clippy` 及本机原生宿主端到端链路实测；连接真实在线网关向量模型与线上大模型长周期睡眠整理效果随日常使用持续观察。现行基线总览见 [`docs/memoryAndContext.md`](./memoryAndContext.md)。
> - **M4（立项设计草案 · 待实施 · 评审结论：需较大修改，待按 §8 修订）**：在保留 M1–M3 双库分层、混合检索、遗忘曲线与每周大模型 `Memory → SKILL.md` 蒸馏的基础上，新增 **「主对话 / 轻量旁路决策模型 / 周期整理大模型」三脑分工** 设计（决策 `M-D10`～`M-D14`，见 §4.4、§6.1 与 §7 `M4a–M4c`）；本阶段尚未进入编码与实测。
> 权威边界：全仓通用红线服从 [`AGENTS.md`](../AGENTS.md)，客户端单 Rust 宿主、C1–C4 契约、钥匙串凭据隔离与工作区写队列服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)，Coda Bot 会话与专属目录规则服从 [`docs/botMode.md`](./botMode.md)，前端视觉与弹窗/表单交互服从 [`docs/designSystem.md`](./designSystem.md)。本文档是 **Coda Bot 分层记忆、高低熵评分、旁路轻量决策提取、会话记忆档案、独立临时库遗忘机制与「设置 → 记忆」独立面板** 的唯一立项设计文档。

---

## 1. 立项背景与已拍板决策（M0）

### 1.1 现行记忆体系的痛点

现行记忆系统（`crates/codaRuntime/src/memory/`）虽已完成单库 SQLite FTS5、基础向量混合检索与上下文压缩顺带提取，但在长期重度使用下存在五处明显短板：

1. **高低熵不分流、条目完全平权**：缺少量化的信息价值定级与时间衰减，几个月前随口提过一次的边缘情境与反复依赖的核心约束在检索时同权竞争，随时间推移产生上下文干扰（Context Pollution）。
2. **黑盒不可见、缺少独立配置入口**：记忆开关与向量模型挤在「设置 → 个性化」中，无专用记忆整理模型选择，也无法在界面查看、编辑或锁定 SQLite 中的记忆条目。
3. **缺少跨轮周期性深度归并（Consolidation）**：仅在单次上下文压缩时做最多 5 条增量提取，缺少默认按周运行的跨条目去重、冲突消解与结构化沉淀。
4. **删会话即全删，高价值沉淀流失**：删除 `cd-<uuid>` 会话时，`DELETE /api/bot/remove` 直接清空 `agent:<file>` 作用域全部记忆，用户在该会话中明确立下的全局规则与沉淀经验随之丢失。
5. **自定义供应商向量检索存在断点**：`BoundModel::embedding` 尚未接通 `custom:` 离线自定义向量模型，导致本地向量模型在对话检索时退回纯关键词匹配。

### 1.2 设计参考来源（按本仓规范原生重写）

遵循 `AGENTS.md`「外部项目只作参考」原则，吸收以下开源架构思想并在 `crates/codaRuntime`（`rusqlite` + FTS5 + Float32 向量）内原生实现，**不引入外部向量数据库进程或非跨平台动态扩展**：

- **OpenViking（`volcengine/OpenViking`）**：借鉴其 **`L0 / L1 / L2` 渐进式披露分层**（L0 百字摘要供跨会话快速向量初筛、L1 结构化档案供规划决策、L2 原始对话按需精读），以及将日常轻量提取与周期性原位归并（`compile memory`）解耦的双阶段流水线。
- **Magpie（`yetone/magpie` 记忆模块）**：借鉴其按认知性质划分记忆 `kind`（陈述性 `rule / preference / fact`、程序性 `procedure`、情景性 `episode`）、强制记录证据锚点 `why`（用户何时、如何表达），以及后台静默蒸馏合并（Dream / Distill Sweep）。
- **MemoryBank / Letta（Sleep-Time Compute）**：借鉴艾宾浩斯指数遗忘曲线与检索命中强化机制（越用半衰期越长，长期未用自然淡出，高频命中的低熵记忆逆向晋升为长期记忆）。

### 1.3 M0 已拍板关键决策（2026-12-04）

| 编号 | 议题 | 已定方案 | 落实章节 |
| --- | --- | --- | --- |
| `M-D1` | 讨论与作用范围 | 聚焦 **Coda Bot 单会话与跨会话共享记忆治理**；群聊（`room:*` 与外部连接器群记忆）维持现行隔离逻辑不变，不在本次改造范围内扩写 | §2.1 |
| `M-D2` | 设置独立菜单 | 在设置主导航新增独立一级菜单 **「记忆」**（含专用记忆整理模型、专用向量模型、整理周期默认每周一次、低熵遗忘周期默认 30 天及全局记忆总览），原「个性化」中的记忆项平滑迁入并保持 `settings.json` 向后兼容 | §6.1 |
| `M-D3` | 高熵记忆呈现与落盘（兼得方案） | 采用 **「磁盘可读 Markdown + SQLite 向量镜像 + 会话详情可视化」兼得架构**：每个会话的高熵沉淀落地为 `~/.coda/cd-<uuid>/.memory/MEMORY.md`（分 L0 摘要与 L1 分类条目，与 SQLite 双向哈希同步并逐块向量化），在会话详情新增 **「记忆」Tab** 直接展示与编辑；**不将零散事实注册为 Skill** 以免污染技能触发目录，仅当提炼出可复用多步 SOP（`procedure`）时才在 `cd-<uuid>/skill/<slug>/SKILL.md` 生成标准技能并同栏展示 | §3.2、§6.2 |
| `M-D4` | 高熵 / 低熵评分机制 | 不依赖模型自由拍脑袋打浮点数，采用 **「写入时 4 档离散价值定级（S / A / B / 0）+ 向量新颖度校验 + 运行时指数衰减与命中强化公式」** | §3.1、§4.2 |
| `M-D5` | 快慢双通道整理 | **平时对话/压缩走快通道**（实时单条入库打标 + 单条向量化，消除一周内的跨会话检索盲区）；**周期任务走慢通道**（默认每周一次，应用启动或空闲时由专用整理模型对脏会话做去重消解、重写 `.memory/MEMORY.md` 与 `SKILL.md`、执行晋升与遗忘清理） | §4.1 |
| `M-D6` | 低熵独立库与月度遗忘 | 低熵记忆（B 级）物理隔离存入独立的 `<data>/memories/ephemeral.db`，按半衰期公式动态计算留存度 $R(t)$：默认 30 天未命中自动过期物理清理并 `VACUUM`；累计检索命中 $\ge 3$ 次的条目在周期整理时**逆向晋升**入高熵档案 | §3.3、§4.2 |
| `M-D7` | 无向量模型开箱降级 | 未配置向量模型时，高低熵定级、周期整理、`.memory/MEMORY.md` 同步与月度遗忘**全功能照常运行**，检索自动退回 SQLite FTS5（中文双字滑窗 + `unicode61` BM25）；后续选定向量模型后后台单飞自动补齐全部存量条目与档案分块向量 | §5.1、§5.2 |
| `M-D8` | 删会话遗产收口（单弹窗） | 删除会话时**严禁双重弹窗**：改造现有删除确认弹窗，在同一弹窗内预览并默认勾选该会话的 **S 级最高熵记忆**（用户明确要求记住 / 手动星标）及沉淀的 `SKILL.md`；确认删除后原子并入全局共享记忆（`~/.coda/shared/.memory/MEMORY.md` + `owner` 作用域）与全局技能目录，其余私有与临时记忆随会话销毁 | §4.3、§6.3 |
| `M-D9` | 修复自定义向量模型断点 | 在 M1 阶段打通 `BoundModel::embedding` 对本机离线自定义供应商（`custom:<providerId>:<modelId>`）的代理调用，使对话检索、实时入库与周期整理共用同一套安全凭据边界 | §5.1 |
| `M-D10` | 三脑职责与权限隔离（M4 草案） | 将记忆链路按「频率 × 智力需求」拆为主对话模型（读 + 显式指令同步写）、轻量旁路决策模型 `SidecarExtractor`（后台异步微批，负责噪音过滤、日常隐式入库与重复/改口判定）与周期整理大模型 `MemoryConsolidator`（每周深度归并、重绘 L0/L1 与 `Memory → SKILL.md` 蒸馏）；旁路模型**严禁写 `S` 级、严禁改 `memory.md`、严禁生成 `SKILL.md`** | §2.1、§4.4 |
| `M-D11` | 显式同步 + 隐式异步双通道与防双写（M4 草案） | 用户明确要求“记住 / 忘掉 / 改称呼”时仍由主对话同步调用 `memory` 工具落盘并即时确认；日常隐式偏好与事实交给旁路模型异步处理。通过切片中标注主模型已写入记录 + Rust 侧 `≥ 0.92` 新颖度拦截双保险杜绝双写重复 | §4.4 |
| `M-D12` | 防抖微批与会话游标（M4 草案） | 在 `sessionDigests` 新增 `lastExtractedLeafId` 持久化游标；同一会话单飞，按「静默 45s 防抖 / 未提取满 6 轮 / 切会话 / 压缩前」四个时机合并触发，先做本地零 Token 预过滤再调小模型；分支回滚自动回退最近 4 轮，失败退避不阻断前台对话 | §3.3、§4.4 |
| `M-D13` | 独立日常提取模型与零感知降级（M4 草案） | 新增 `settings.memory.extractorModelId`（独立于 `consolidationModelId`，防止用弱小模型拉低每周 `SKILL.md` 蒸馏质量）；留空时 100% 退回 M1–M3 现行行为；`afterCompaction` 优先复用 `extractorModelId` | §4.4、§6.1 |
| `M-D14` | 多端与受限连接边界（M4 草案） | 桌面 Bot、Harness、Science 按各自作用域启用旁路提取（Science 严格锁死 `science:workspace` 不串全局）；群聊低频写 `room:*`；同账号接力禁直调本机离线自定义提取模型；Android 独立本机与受限配对设备默认关闭旁路提取 | §4.4 |

---

## 2. 总体架构与存储拓扑

### 2.1 数据流与分层全景

```mermaid
flowchart TB
  subgraph turn["日常对话与三脑写入通道（快通道）"]
    chat["主对话模型：常驻便利贴/L0/S级 + 按需 search<br/>仅显式“记住/忘掉/改称呼”同步写"]
    sidecar["轻量旁路决策模型 SidecarExtractor（M4 · 异步微批）<br/>45s 防抖 / 满 6 轮 / 压缩前 · 筛噪音 · 判重与改口（禁打 S / 禁生 SKILL）"]
    gate["4 档熵定级门禁（S / A / B / 0）+ why 证据提取"]
  end

  subgraph highTier["高熵长期层（跨会话可读 · 持久保留）"]
    pinned["全局常驻置顶<br/>data/memories/memory.md（≤1500 字）"]
    sessionMd["会话记忆档案（L0 + L1）<br/>~/.coda/cd-uuid/.memory/MEMORY.md"]
    sharedMd["全局共享档案（遗产收口与全局沉淀）<br/>~/.coda/shared/.memory/MEMORY.md"]
    procSkill["程序性流程技能（可选晋升）<br/>~/.coda/cd-uuid/skill/slug/SKILL.md"]
    mainDb["主记忆与向量镜像库<br/>data/memories/memory.db（FTS5 + Float32）"]
  end

  subgraph lowTier["低熵临时层（滑动衰减 · 按月遗忘）"]
    ephDb["独立临时记忆库<br/>data/memories/ephemeral.db（R(t) 衰减 + VACUUM）"]
  end

  subgraph sleep["周期睡眠整理器 MemoryConsolidator（慢通道 · 默认每周）"]
    consolidate["专用整理模型<br/>去重消解 · 重绘 L0/L1 · 提炼 SOP · 清理过期"]
  end

  chat -- "显式指令同步写" --> gate
  chat -. "回合结束异步入队" .-> sidecar
  sidecar -- "隐式 A/B 级与改口消解" --> gate
  gate -- "S / A 级（高信息增量）" --> mainDb
  gate -- "B 级（短期情境 episode）" --> ephDb
  mainDb <-->|"SHA-256 revision 双向同步"| sessionMd & sharedMd
  consolidate -->|"扫描 dirty 会话"| mainDb & ephDb
  consolidate -->|"重写档案 / 产出 SOP"| sessionMd & procSkill
  ephDb -. "hitCount ≥ 3 自动逆向晋升" .-> mainDb
```

### 2.2 磁盘文件与数据库职责边界

| 存储载体 | 路径 | 职责与上限 | 访问与保护规则 |
| --- | --- | --- | --- |
| **全局常驻置顶** | `<data>/memories/memory.md` | 仅存称呼行与最核心全局偏好（Agent 写入上限 `1500` 字），随 `<system-reminder>` 快照按需注入，保住前缀缓存 | 沿用 `WriteQueue` + `revision` CAS |
| **会话高熵档案** | `~/.coda/cd-<uuid>/.memory/MEMORY.md` | 深度绑定对应会话的结构化高熵记忆（含 YAML 元数据、L0 摘要、L1 的 S/A 级分类列表）；即使该 Coda 绑定了外部项目文件夹，档案仍固定落在其 `~/.coda/cd-<uuid>/.memory/` 内，不污染外部业务仓库 | 列入宿主受保护内部目录（与 `.agent/` 同级：禁止受限设备访问，禁止 Agent 用普通 `write`/`bash` 绕过校验直改；允许本机主人在会话详情页编辑或用外部编辑器查看修改） |
| **全局共享档案** | `~/.coda/shared/.memory/MEMORY.md` | 承接跨会话通用高熵事实，以及已删除会话归并而来的 S 级记忆遗产（按需检索，不每轮全量塞入提示词） | 同上，镜像至 `memory.db` 的 `owner` 作用域 |
| **会话沉淀技能** | `~/.coda/cd-<uuid>/skill/<slug>/SKILL.md` | 仅存放周期整理提炼出的**可复用多步工作流 SOP**，遵循现有 `SKILL.md` frontmatter 规范 | 复用现有 `SkillService`，默认仅本会话工作区可见，可一键或删会话时迁入 `<data>/skills/` |
| **高熵主索引库** | `<data>/memories/memory.db` | 存储 S/A 级结构化条目、各会话 L0 摘要块、文件同步哈希与归一化 `Float32` 向量 | `rusqlite` WAL + FTS5 |
| **低熵临时库** | `<data>/memories/ephemeral.db` | 独立单文件存储全部 B 级短期/低熵记忆、命中计数、衰减参数与临时向量 | 独立连接与锁；月度清理大批量向量 blob 后直接执行增量/全量 `VACUUM`，零阻塞主库 |

---

## 3. 高低熵评分模型与双库结构

### 3.1 写入时 4 档离散定级（`S / A / B / 0`）

为消除不同大模型打连续分数的尺度漂移，熵值评估拆分为**「模型输出结构化定性类别 + 原生 Rust 硬规则核验计算初始分 $S_0$」**：

| 档位 | 标识 | 判定条件 | 初始分 $S_0$ | 落库目标 |
| --- | --- | --- | --- | --- |
| **最高熵** | `S`（`explicit`） | 1. 用户原话含显式长期指令（如“记住”、“以后都按这个来”、“别再犯”）、对 Agent 的明确纠偏；或<br/>2. 用户在会话详情/设置界面手动点亮星标。<br/>**硬校验**：模型提取评 `S` 时必须附非空 `why`（摘录用户原话依据，≤ 120 字），缺省自动降为 `A` | `1.0` | `memory.db` + 会话/全局 `.memory/MEMORY.md`（豁免衰减，删会话默认保留） |
| **高熵** | `A`（`durable`） | 跨会话/跨周仍成立的技术架构决策、环境与项目事实（`fact`）、长期偏好（`preference`）、固定职责或已跑通的排障流程（`procedure`）。<br/>**新颖度校验**：启用向量时，若同作用域已有记忆最大余弦相似度 `≥ 0.92` 则视为重复不新增（转为提示 `update`）；相似度在 `[0.75, 0.92)` 提示合并；`< 0.75` 确认为高信息增益新知 | `0.8` | `memory.db` + 周期归并入 `.memory/MEMORY.md`（`procedure` 达标时另生 `SKILL.md`） |
| **低熵** | `B`（`ephemeral`） | 近期对话脉络、尚未定案的讨论倾向、阶段性排期或短期上下文背景（`episode`），未来一两周可能用到但长期留存会造成干扰 | `0.4` | 独立临时库 `ephemeral.db`（参与检索，受遗忘曲线约束） |
| **零价值噪音** | `0`（`noise`） | 社交寒暄、单次工具调用过程日志、一次性指令（如“把上面这段翻译成英文”）、模型未经证实的猜测、网页/命令原始输出及任何疑似密钥/Token | `0.0` | 直接丢弃 |

### 3.2 会话记忆档案 `.memory/MEMORY.md` 格式契约（L0 / L1）

每个 Coda 会话的 `.memory/MEMORY.md` 采用确定性 Markdown 结构，兼顾人类直接阅读编辑与 Rust 解析器无损往返（Round-trip）：

```markdown
---
botFile: <sessionFileId>
updatedAt: 2026-12-04T21:30:00.000Z
consolidatedAt: 2026-12-04T21:30:00.000Z
---

# 会话记忆档案

## L0 摘要
一句话概括本会话的核心职责、绑定工程背景与已沉淀的关键领域结论（控制在 120 字以内，独立生成一条会话级检索向量）。

## 核心规则与纠偏（S 级 · 最高熵）
- [mem_0193xxxx] 编写客户端脚本严禁新增 Bun API，统一走原生 Rust。（依据：用户明确要求）

## 事实与关键决策（A 级 · 高熵）
- [mem_0193yyyy] 向量记忆采用内置 SQLite Float32 余弦加 FTS5 BM25 的 RRF 混合排序，不引入外部扩展。
```

- **双向同步规则**：
  - 系统写入（对话 `memory` 工具或周期整理）时，在同一事务内更新 `memory.db` 并经 `WriteQueue` 原子重写 `.memory/MEMORY.md`，记录文件字节 SHA-256。
  - 用户在会话详情页保存或用外部编辑器直接改了 `.memory/MEMORY.md` 时，读取或下次整理前检测到 SHA-256 变化，自动按 `[mem_<id>]` 锚点对齐更新 `memory.db`：新增无 ID 的列表项自动分配新 ID（列在「核心规则与纠偏」下的默认标为 `S` 级锁定），被用户删掉的行自动在库内标记 `invalidate(reason = "用户编辑档案移除")`，并触发增量向量重算。

### 3.3 数据库表结构演进

1. **主库 `<data>/memories/memory.db`**（在现有 `memories` 表基础上平滑 `ALTER TABLE` 补列，旧数据默认归为 `tier = 'A'`、`score = 0.8`）：
   - `memories` 表新增列：
     - `tier text not null default 'A'`（取值 `'S' | 'A'`；原 `pinned = 1` 自动映射为 `'S'`）
     - `kind text not null default 'fact'`（取值 `'rule' | 'preference' | 'fact' | 'procedure'`）
     - `why text`（S 级用户原话依据或来源说明）
     - `hitCount integer not null default 0`、`lastHitAt text`
   - 新增 `sessionDigests` 表（承载 OpenViking 式跨会话 L0 索引）：
     - `botFile text primary key`、`botName text not null`、`l0Abstract text not null`、`fileSha256 text not null`、`dirtySince text`、`consolidatedAt text`、`embedding blob`、`embeddingModel text`；**M4 新增** `lastExtractedLeafId text`（持久化各会话/工作区旁路提取游标，旧库打开时平滑 `ALTER TABLE` 补列）
2. **独立临时库 `<data>/memories/ephemeral.db`**（全新独立库）：
   - `ephemeralMemories` 表 + 配套 `ephemeralFts`（`unicode61` 双字滑窗全文索引）：
     - `id text primary key`、`scope text not null`（`owner` 或 `agent:<botFile>`）、`content text not null`、`terms text not null`
     - `initialScore real not null default 0.4`、`hitCount integer not null default 0`
     - `createdAt text not null`、`lastHitAt text`、`expiresAt text not null`
     - `embedding blob`、`embeddingModel text`

---

## 4. 生命周期闭环：周期整理、动态遗忘与删会话遗产

### 4.1 周期整理调度器（`MemoryConsolidator`）

- **配置项**（存于 `settings.json` 的 `settings.memory`）：
  - `consolidationModelId`：`""`（默认跟随当前可用主模型）| `<gatewayModelId>` | `custom:<providerId>:<modelId>`
  - `consolidationInterval`：`"daily"` | `"every3d"` | `"weekly"`（**默认一周一次**）| `"biweekly"` | `"manual"`
  - `ephemeralRetentionDays`：`14` | `30`（**默认月度 30 天**）| `90`
- **非侵入式触发时机（Sleep-Time Compute）**：
  - 宿主在 `<data>/memories/consolidatorState.json` 记录 `lastRunAt`、上次整理会话数与失败退避时间。
  - 每 5 分钟轻量检查一次：当满足 `now - lastRunAt >= interval` **且** 当前没有任何正在运行的对话回合、且距最近一次用户消息已空闲 `≥ 10 分钟`（或应用刚启动满 2 分钟空闲）时，在后台单飞启动整理任务；用户在设置页点击「立即整理」时跳过空闲等待直接执行（若某会话正忙则仅跳过该忙会话）。
- **单次周期整理的四步流水线（仅处理 `dirtySince != null` 的有变动会话，空闲会话零 Token 消耗）**：
  1. **逆向晋升检查**：将 `ephemeral.db` 中 `hitCount >= 3` 的高频临时条目提取出来，作为候选升级输入。
  2. **调用专用整理模型归并**：将目标会话当前的 `.memory/MEMORY.md`（L0 + L1）、本周期新增/未归并的 S/A 条目、以及达标晋升的临时条目一并送入整理模型（强制剥离任何疑似密钥，单次输入上限 `16000` 字）：
     - 合并同义重复项、消解前后矛盾（以时间更新或用户明确纠偏为准，旧条目标记 `supersededBy`）；
     - 重新生成精炼的 **L0 一句话摘要** 与 **L1 结构化列表**，写回 `.memory/MEMORY.md` 与 `sessionDigests`；
     - **SOP 技能孵化判定**：若同一领域的操作步骤与排障规律已形成完整可复现的多步闭环（`kind = 'procedure'` 且具备明确触发条件与 3 步以上确定性流程），在 `~/.coda/cd-<uuid>/skill/<slug>/SKILL.md` 生成或更新会话专属技能（单会话最多维护 5 个自动沉淀技能，避免泛滥）。
  3. **增量向量刷新**：对变更过的 L0 摘要、高熵条目及会话沉淀 `SKILL.md` 的摘要头与章节重算向量。
  4. **低熵库月度遗忘清扫**：扫描 `ephemeral.db` 清理衰减过期的记录，并在删除行数占比超过 `20%` 或距上次整理满 30 天时执行 `PRAGMA incremental_vacuum` / `VACUUM`。

### 4.2 低熵临时库的动态遗忘曲线

临时记忆在時刻 $t$ 的有效留存度 $R(t)$ 定义为：

\[
R(t) = S_0 \cdot \exp\!\left(-\frac{\Delta t}{\tau \cdot (1 + 0.5 \ln(1 + \text{hitCount}))}\right)
\]

- 其中 $S_0 = 0.4$，$\Delta t$ 为距最近一次检索命中时间 `lastHitAt`（未命中过则取 `createdAt`）的天数。
- 基础半衰期 $\tau$ 与用户设定的遗忘周期 $D$（默认 $D = 30$ 天）联动：取 $\tau = D / \ln(4) \approx 0.721 D$（当 $D = 30$ 天时 $\tau \approx 21.6$ 天，0 命中条目满 30 天时 $R(30) = 0.4 \times 0.25 = 0.10$ 恰好跌至淘汰线 `0.10`）。
- **强化续命与晋升**：
  - 每当某条临时记忆在 `memory` 工具 `search` 中进入最终返回的 Top-8 结果时，异步原子执行 `hitCount = hitCount + 1, lastHitAt = now`；
  - 命中 1 次有效留存周期延长约 `35%`，命中 2 次延长约 `55%`，命中满 `3` 次直接在下轮整理时迁入主库升级为 `A` 级长期记忆并从临时库移除。

### 4.3 跨会话/跨工作区共享与 Science 论文工作区垂直隔离（统一 `ArchiveTarget` 引擎）

三端（**Coda Bot**、**Coda Harness**、**Coda for Science**）共用同一套原生 Rust `MemoryStore`、`ArchiveTarget`、`.memory/MEMORY.md` 双向 SHA-256 同步、睡眠整理器（`MemoryConsolidator`）、向量索引器与前端共用组件 `apps/desktop/web/src/components/memory/memoryPanel.vue`（经 `HarnessHost` v2 与 `ScienceHost` v2 注入模块包），修改记忆核心引擎或卡片组件时三端同步生效：

1. **Coda Bot 与 Coda Harness（共用 `<data>/memories/{memory.db, ephemeral.db}`，双向互通）**：
   - **Coda Bot** 单会话作用域为 `agent:<botFile>`，档案位于 `<botHome>/cd-<uuid>/.memory/MEMORY.md`。
   - **Coda Harness**（含嵌入 Work 的编程工作区）按规范化目录派生稳定作用域 `workspace:<wsId>`，档案直接位于工程目录 `<workspace>/.memory/MEMORY.md`（沉淀技能位于 `<workspace>/.memory/skill/<slug>/SKILL.md`）；若工程处于 Git 仓库、linked worktree 或 submodule 中，经双向工作树关联校验后将 `/.memory/` 写入公共 `$GIT_COMMON_DIR/info/exclude`（默认不追踪，且绝不改动用户仓库的 `.gitignore`）。
   - **跨会话与跨工作区检索**：`memory` 工具 `search` 在 Bot 与 Harness 中默认开启 `crossSession`（检索 `全局共享 owner ∪ 当前会话/工作区 self ∪ 所有存活 Bot 会话的高熵层（agent:*） ∪ 所有已登记 Harness 工程的高熵层（workspace:*） ∪ sessionDigests L0 摘要与沉淀 SKILL.md ∪ 当前作用域未过期临时层`），返回结果清晰标注来源（如 `跨会话「...」`、`跨工作区「...」`）。
2. **Coda for Science（一论文一独立库，严格垂直隔离）**：
   - 每个论文工作区由 `DesktopHost::scienceMemoryStore` 在 `<paperWorkspace>/.coda/science/memories/{memory.db, ephemeral.db}` 打开完全独立的 `MemoryStore` 实例（仅继承全局记忆开关、向量模型与整理模型配置），档案与沉淀技能隔离位于 `<paperWorkspace>/.coda/science/memories/MEMORY.md` 与 `.coda/science/memories/skill/`（处于 Git 仓库时自动写入公共 `$GIT_COMMON_DIR/info/exclude`，迁移保留旧版 `botFile: __science__` 原件期间同时排除 `/.memory/MEMORY.md` 与 `/.memory/skill/`；与 Harness 的 `.memory/` 物理隔离，且 Harness 禁止登记或导入论文工作区档案）。
   - 作用域锁定为单一 `science:workspace` 且强制关闭 `crossSession`：**绝不读取也不写入个人全局记忆库（`owner` / `memory.md`），不同论文工作区之间物理零共享**；单模型研讨（`/api/science/chat/stream`）与异构圆桌（`/api/science/roundtable/start`）自动注入本课题 L0 摘要与 S 级锁定结论，单模型研讨挂载同一内置 `memory` 工具。
3. **删除 Bot 会话时的遗产收口（合并进单一删除确认弹窗，零双重弹窗）**：
   - 新增预览接口 `GET /api/bot/removePreview?file=<botFile>`（批量删除时支持传 `files` 数组汇总）：统计该会话名下的 **S 级最高熵记忆列表**（用户明确要求记住 + 手动星标）以及 `cd-<uuid>/skill/` 下沉淀的技能包。
   - 改造 `botMode.vue`（及移动端删除入口）确认弹窗为统一组件 `botRemoveDialog.vue`：
     - 若无 S 级记忆与沉淀技能，保持极简的一句话警告确认；
     - 若存在遗产项，在**同一个确认弹窗**中部展示紧凑勾选项（默认全选）：
       - `☑ 保留 N 条核心记忆并入全局共享记忆`（可展开查看每条内容并单独取消勾选）
       - `☑ 保留 M 个会话沉淀技能至全局技能库`（同名冲突时自动加会话前缀或提示跳过）
     - 用户点击「删除」后，`DELETE /api/bot/remove` 在同一把会话锁内先将勾选的 S 级记忆去重归并写入 `owner` 作用域及 `~/.coda/shared/.memory/MEMORY.md`、迁移勾选的 `SKILL.md`，随后干净删除 `cd-<uuid>` 目录、`sessionDigests` 行、`memory.db` 与 `ephemeral.db` 中剩余的 `agent:<botFile>` 记录。

---

### 4.4 旁路轻量决策提取器（`SidecarExtractor` · M4 立项设计草案）

为解决「主模型干活时顺手记笔记质量随模型波动、漏记隐式偏好、等到第 2 层压缩才补记又过于滞后」的问题，同时保留 `MemoryConsolidator` 用大模型做周期归纳与 `Memory → SKILL.md` 蒸馏的能力，M4 将日常记忆提取从主对话解耦为**三脑分工架构**（决策 `M-D10`～`M-D14`）。

#### 4.4.1 三脑权限隔离矩阵（防止越权与双写冲突）

| 能力 | 主对话模型 | 轻量旁路决策模型（`SidecarExtractor`） | 周期整理大模型（`MemoryConsolidator`） |
| --- | --- | --- | --- |
| 检索 `memory.search` | ✅ 按需调用（保住前缀缓存） | ❌ 不参与前台回答 | ❌ 仅读本会话高熵清单 |
| 改全局置顶 `memory.md` / 称呼 | ✅ 用户明确要求时同步执行 | ❌ **严禁** | ❌ **严禁** |
| 写 **S 级（`explicit` 锁定）** | ✅ 需附 `why` 原话依据 | ❌ **严禁直接打 S 级**（Rust 强制降级为 `A`，防小模型误锁死普通话） | ✅ 仅允许保留或显式替换已有 S 级 |
| 写 **A 级（`durable`）** / **B 级（`ephemeral`）** | ⚠️ 启用旁路后默认不主动写隐式琐事 | ✅ **日常主力写入方** | ✅ 跨周合并更新 / 晋升 `B → A` |
| 标记失效 `invalidate` | ✅ 用户要求忘掉时 | ✅ 仅可失效本次预检提供的 `id` | ✅ 跨条去重与复杂矛盾消解 |
| 重写 L0 摘要 & 蒸馏 `SKILL.md` | ❌ | ❌ **严禁** | ✅ **唯一生成方**（单会话上限 5 个） |

#### 4.4.2 触发策略、会话游标与防双写机制

1. **显式同步 + 隐式异步双通道（`M-D11`）**：
   - 用户当面提出「记住 / 别再犯 / 忘掉 / 改称呼」时，仍由主对话模型**同步调用 `memory` 工具**，落盘后再回复确认，避免异步延迟导致的“记没记住”不确定性；
   - 日常对话中自然流露的偏好、项目事实、近期背景与改口信息，主模型无需打断回复，回合结束后交给旁路调度器后台异步提取。
2. **本地零 Token 预过滤 + 防抖微批触发（`M-D12`）**：
   - 在 `memory.db` 的 `sessionDigests` 表新增 `lastExtractedLeafId` 列记录已提取游标，每次仅读取当前会话分支 `(lastExtractedLeafId, currentLeafId]` 区间内的新增消息；
   - **本地预过滤**：剥离思维链、图片 base64、长代码块与超长工具原始输出；若整批均为极短纯确认词（如“好/嗯/收到”）且无有效语义变更，直接推进游标不调用模型；
   - **四个合并触发时机**（同一会话单飞互斥，后到消息并入同一批）：
     1. 本会话静默满 **45 秒**（防抖，连续多轮聊天只跑一次）；
     2. 未提取轮次累计满 **6 轮**；
     3. 用户切换会话或关闭窗口前异步收尾；
     4. 触发第 2 层上下文压缩前兜底（`afterCompaction` 优先走 `extractorModelId`，未配置则回退主模型）。
3. **防双写两道锁**：
   - **切片标记**：若某轮已包含主模型成功执行的 `memory(add/update/invalidate/save/nickname)` 结果，在喂给小模型的对话切片中显式附注 `[该轮已由主模型同步写入记忆：<摘要>]`，要求跳过已覆盖事项；
   - **Rust 硬去重**：落盘沿用 `memory.db` 向量余弦 `≥ 0.92`（无向量时走 FTS5 高重叠检测）新颖度拦截，防止重复新增。
4. **分支回滚、并发锁与失败退避**：
   - 若 `lastExtractedLeafId` 不在当前活动分支祖先链上（如重发旧消息切分支），自动回退以最近 4 轮为提取窗口，不扫描全量历史；
   - 严格遵守 `MemoryStore` 两段式锁契约（`prepareTurnExtraction` 抓取快照与 `generation` → **释放 SQLite 锁**再发起网络请求 → 重新加锁校验 `generation` 与 `shown` 后 `applyExtraction`），请求期间若用户清库或删会话则安全丢弃写入；
   - 单次小模型超时上限 **25 秒**，失败或返回非法 JSON 时静默记录诊断信息并进入 3 分钟退避（不阻断前台对话）；连续失败 3 次跳过该批游标防止死循环。

#### 4.4.3 轻量模型输入输出契约与 Rust 五道硬校验

- **输入拼装（总计硬上限 `4000` 字）**：
  1. **前文锚点（≤ 300 字）**：游标前 1 轮精简上下文，防止“那就按第二种来”这类代词断章取义；
  2. **本次待提取切片（≤ 2500 字）**：用户原话 + 助手精炼结论 + 主模型同步记忆标记；
  3. **Rust 预检候选集（≤ 1200 字）**：用本批切片对当前可写作用域检索出的 Top-8 高熵记忆与 Top-4 临时记忆（仅传 `id / scope / tier / content / updatedAt`）。
- **严格 JSON 输出（`max_output_tokens <= 512`，单批最多 5 条 `operations`）**：
  - `{"operations": []}`：噪音、寒暄、一次性翻译/润色，直接丢弃；
  - `{"op": "add", "scope": "owner|self|room", "tier": "durable|ephemeral", "kind": "...", "content": "...", "why": "..."}`：新知入库；
  - `{"op": "update", "id": "<候选UUID>", "content": "...", "why": "..."}`：**叠加型偏好合并**（如喜欢西瓜 + 喜欢胡萝卜 → 合并保留）或事实修正；
  - `{"op": "invalidate", "id": "<候选UUID>", "reason": "..."}`（可搭配新 `add`）：**明确反转/冲突**（如喜欢西瓜 → 戒糖不吃西瓜），旧条目标记 `invalidAt` 与 `supersededBy` 永久退出检索但保留审计。
- **Rust 落盘前五道硬校验**：
  1. `scope` 必须属于 `packages/bot` 的 `memoryAccess()` 授权可写集合；
  2. 出现 `tier == "explicit"` 一律强制降级为 `"durable"`（A 级）；
  3. `update` / `invalidate` 的 `id` 必须严格命中本次 `MemoryExtraction.shown` 白名单，禁止幻觉越权修改；
  4. 经 `redactSecrets` / 密钥规则检测含凭据或 Token 的条目直接拦截丢弃；
  5. 落盘后标记 `dirtySince` 供每周大模型整理精修，并异步入队补齐向量。

#### 4.4.4 典型场景端到端流转对照

| 场景 | 用户输入示例 | 主对话行为 | 旁路小模型（`SidecarExtractor`） | 周期整理大模型 / 遗忘曲线 |
| --- | --- | --- | --- | --- |
| **一次性噪音 ×3** | “把这段翻译一下” 重复 3 次 | 直接翻译，0 写入 | 判噪音输出 `[]` 并推游标 | 0 变动、0 Token |
| **叠加型偏好** | 先说“喜欢吃西瓜”，后说“也喜欢胡萝卜” | 不中断回复 | 预检出旧条，判不冲突 → `update` 合并为“喜欢吃西瓜和胡萝卜” | 长期保留 |
| **偏好反转/冲突** | “我现在戒糖不吃西瓜了” | 不中断回复 | 预检出旧条 → `invalidate` 旧条 + `add` 新条（写 `supersededBy`） | 检索仅出新条，旧条仅留审计 |
| **显式锁定指令** | “记住，客户端严禁新增 Bun API” | 当场同步调 `memory(add, explicit)` 落盘确认 | 见主模型已写入标记 + 新颖度拦截 → `[]` 不双写 | S 级永不淘汰，删会话默认保留 |
| **短期阶段背景** | “这两周在准备 Q4 汇报” | 不中断回复 | `add(ephemeral)` 写入 `ephemeral.db` | 30 天未命中衰减清理；命中 ≥ 3 次自动晋升 A 级 |
| **成熟套路变技能** | 多周沉淀出 4 步发布检查流程 | 正常协助执行 | 零散记为 A 级 `procedure`（不写 SKILL） | 每周大模型归纳生成 `sopReleaseCheck/SKILL.md` |

#### 4.4.5 多端边界与 Token 成本预期（`M-D13`、`M-D14`）

- **多端边界**：
  - **桌面 Coda Bot / Harness**：按各自授权作用域（`owner` + `agent:*` / `workspace:*`）启用；仅主人在场回合触发，例行任务与转达不写 `owner`。
  - **桌面 Coda for Science**：仅读写独立库 `<paper>/.coda/science/memories/` 的 `science:workspace`，严禁读写个人全局 `owner`。
  - **APP 群聊**：低频写入 `room:<groupFile>`，复用群聊专属提示词，不写入 `owner`。
  - **同账号跨端接力**：在桌面宿主执行；若 `extractorModelId` 指向本机离线自定义供应商，遵循跨端接力安全红线不经接力调用离线模型（自动跳过或改走在线账号模型）。
  - **Android 独立本机 / 受限配对设备**：默认关闭旁路提取，保留压缩兜底与既有安全边界。
- **零感知降级与成本量级**：
  - `settings.memory.extractorModelId` 默认留空；留空时旁路调度器不启动，100% 保持 M1–M3 现行行为；
  - 启用后，以重度用户日均 50 轮对话估算：经 45s 防抖 / 6 轮微批合并后每日约触发 8 次轻量模型（单次输入 ~1500 Token、输出 ~120 Token，日均 ~1.2 万小模型 Token），若配本机免费 3B~8B 模型或低价云端 flash 模型成本极低，同时主对话全程不破坏 KV Prefix Cache。

---

## 5. 向量检索全链路打通与无向量降级

### 5.1 打通自定义向量供应商与多粒度向量化

1. **修复 `BoundModel::embedding` 自定义模型断点（`M-D9`）**：
   - 在 `crates/codaCore/src/offlineProviders.rs` 中新增 `OfflineProviderStore::requestEmbeddings`（沿用凭据不出 Rust、目标 Origin 修订校验与禁止重定向约束），并在 `crates/codaRuntime/src/model/embedding.rs` 中抽取统一的 `buildCustomEmbedder` 直接调用该原生出站接口。
   - 本机主人回合（`DeviceAccess::LocalOwner`）调用 `memory` 工具检索、写入补齐、压缩提炼与周期整理全部无缝走通本地/自定义向量模型；远端配对受限设备仍按安全红线拒绝直调本机自定义供应商，自动退回关键词检索。
2. **三类向量化对象（共用同一向量模型与维度校验）**：
   - 高熵记忆单条记录（`memory.db` 的 `memories.embedding`）；
   - 会话记忆档案 L0 摘要与会话沉淀 `SKILL.md` 概览（`memory.db` 的 `sessionDigests.embedding` 与新增 `skillIndex` 表，支撑跨会话快速定位会话档案与技能）；
   - 低熵临时记忆单条记录（`ephemeral.db` 的 `ephemeralMemories.embedding`）。

### 5.2 无向量模型时的完整降级保证（`M-D7`）

- 当 `settings.memory.embeddingModelId` 为空、所选模型离线或请求超时（8 秒上限）时：
  - 写入定级的新颖度去重自动改用 FTS5 二字滑窗 BM25 相似度粗筛；
  - 跨会话检索中，高熵条目（`memories`）与临时低熵条目（`ephemeralMemories`）走 SQLite FTS5 全文索引并叠加档位权重与 $R(t)$ 衰减系数排序；会话 L0 摘要（`sessionDigests`）与沉淀技能索引（`skillIndex`）当前由 `searchAuxiliary()` 按分词匹配与 Float32 向量余弦召回（后续可按需扩展独立 FTS5 虚表）；
  - 一旦用户在「设置 → 记忆」选定或更换向量模型，后台单飞索引器按优先级依次补齐：`sessionDigests` 与沉淀技能 → `memory.db`（S/A 级） → `ephemeral.db`（未过期 B 级）。

---

## 6. 前端交互与原生接口规划

### 6.1 设置新增一级菜单「记忆」（`apps/desktop/web/src/components/settings/`）

在 `settings/index.vue` 的 `primary` 主导航组（「个性化」下方）新增独立入口 **「记忆」**（桌面与连接电脑的同账号接力可见；原 `personalization.vue` 移除本地记忆与向量检索区块，仅保留 `Coda Bot 说明` 与 `Coda 人设`），内部按顶部下划线分为两个子面板：

1. **「配置与调度」（`panels/memory/config.vue`）**
   - **长期记忆总开关**：关闭后停用自动注入、对话 `memory` 工具、周期整理与跨会话检索（保留已有磁盘数据不误删）。
   - **日常记忆提取模型（M4 新增，`settings.memory.extractorModelId`）**：下拉选择 `不启用旁路提取（默认，沿用主模型工具 + 压缩提取）`、在线账号轻量文本模型或本机自定义供应商小模型；实时展示旁路提取累计批数、跳过噪音数、新增/更新/作废统计与最近降级/失败原因。
   - **专用记忆整理模型（`settings.memory.consolidationModelId`）**：下拉选择 `跟随当前会话模型（默认）`、在线账号文本模型或已启用的自定义供应商文本模型（负责每周深度归并、L0/L1 重绘与 `Memory → SKILL.md` 蒸馏，与日常提取模型独立选模）。
   - **专用向量检索模型**：下拉选择 `不启用（仅关键词检索）`、在线账号向量模型或自定义供应商“向量”类型模型；实时展示 `高熵库 X/Y · 临时库 M/N 已生成向量` 与异常诊断提示。
   - **整理与遗忘周期**：
     - 高熵档案整理周期：`每天` / `每 3 天` / `每周（默认）` / `每两周` / `仅手动`，旁附上次整理时间与 **「立即整理」** 按钮（运行中展示进度状态）。
     - 低熵临时记忆遗忘周期：`14 天` / `30 天（默认，按月度渐进清理）` / `90 天`。
   - **全局常驻置顶记忆（`memory.md`）**：保留现行 1500/20000 字编辑器与冲突保护。
2. **「记忆库总览」（`panels/memory/explorer.vue`）**
   - 顶部提供搜索框与三个筛选视图：`全局共享高熵`、`各会话档案`、`临时低熵池`；
   - 每条记忆展示档位徽标（`S 锁定` / `A 长期` / `B 临时` + 剩余留存度条）、来源会话、`why` 依据与命中次数；
   - 支持单条**点亮/取消星标**（`B` 点星标直接迁入高熵库升为 `S`；`A ↔ S` 一键切换）、单条内联编辑、单条删除，以及带 `revision` 校验的「清空全部记忆」。

### 6.2 三端共用的记忆小卡片面板（`apps/desktop/web/src/components/memory/memoryPanel.vue`）

- **单组件多端复用**：`memoryPanel.vue` 按 `target`（`{ kind: "bot" | "workspace" | "science", ... }`）统一承载 **Coda Bot** 右侧会话详情「记忆」Tab、**Coda Harness** 工程记忆侧栏/弹窗（顶栏大脑按钮切换，宽屏 `>= 1060px` 为右侧 `340px` 无底板竖栏，窄屏回落为 `540px` 弹窗）与 **Coda for Science** 右栏检视器新增的「记忆」Tab（文献 / 文稿 / 图表 / 审校 / 记忆）。
- **布局与响应式回落**：桌面页面右侧空白足够容纳时，Bot 与 Harness 详情均以 `340px` 宽的**无外底板**竖向流直接呈现，窄屏自动回落为 `540px` 宽松弹窗；内部滚动区均隐藏原生滚动条（`scrollbar-width: none` / `::-webkit-scrollbar { display: none }`）。
- **三页切换**：Bot 详情顶部的「记忆 / 例行任务 / 资料库」（群聊为「成员 / 例行任务 / 资料库」）采用设计规范 §11.4 的下划线小横条 Tab（高 `36px`，激活态配 `2px --uiBrand` 圆头短条，无通栏分隔细线）。
- **记忆小卡片展示**：
  - **顶部工具栏**：单行展示上次整理时间与「整理」「档案」两个操作按钮。
  - **L0 摘要卡与高熵记忆小卡片**：每条记忆以统一 `12px` 圆角无硬框小卡片展示，点击任意高熵或低熵小卡片可直接就地编辑正文、依据与星标档位（支持 `⌘⏎`/`Ctrl+Enter` 保存、`Esc` 取消并同步回写 `.memory/MEMORY.md` 与增量重算向量）。
  - **沉淀技能小卡片**：列出自动提炼或手工创建的 `SKILL.md`，支持点击卡片展开预览；Bot 与 Harness 支持一键「全局」复制至全局共享技能，Science 严格隐藏全局分享入口以维持论文工作区垂直隔离。
  - **关联临时记忆折叠区**：默认折叠展示未过期 B 级临时记忆小卡片，内嵌 `3px` 圆角留存度进度条、命中次数与一键星标提拔。

### 6.3 新增与调整的原生路由及工具契约（C4 / C1）

所有新增路由统一在 `crates/codaRuntime/src/routes/` 原生实现，并同步登记至 `packages/contracts/frontendApi.json`：

| 方法与路径 | 用途 | 权限边界 |
| --- | --- | --- |
| `GET /api/settings/memory/status` | 读取记忆配置、可选日常提取模型（M4）/ 整理模型 / 向量模型列表、双库向量统计、上次周期整理状态及 M4 旁路提取统计（向后兼容原字段与 `/api/settings/personalization/embeddingModels`） | `appRequest`（本机主人与同账号接力；配对受限设备不可调） |
| `GET /api/settings/memory/archive` / `PUT /api/settings/memory/archive` | 按 `kind`（`"bot" \| "workspace" \| "science"`）统一读取或按 `revision` CAS 保存目标 `.memory/MEMORY.md`、高/低熵卡片列表与沉淀技能（兼容原 `/api/bot/memory`） | 本机主人与同账号接力（`directory` 经 `resolveWorkspace` 授权校验） |
| `POST /api/settings/memory/skillCopy` | 将 Bot 会话或 Harness 工作区沉淀技能复制到全局技能库（拒绝 `kind: "science"` 以保持论文工作区隔离；兼容原 `/api/bot/skill/copyGlobal`） | 本机主人与同账号接力 |
| `POST /api/settings/memory/consolidate` | 手动触发全局、指定 `botFile`、指定 Harness 工作区或指定 Science 论文工作区的立即整理（单飞互斥） | 本机主人与同账号接力 |
| `GET /api/settings/memory/entries` | 分页/搜索读取全局高熵库、各会话与 Harness 工作区摘要或临时低熵库条目（含实时留存度 `retention`） | 本机主人与同账号接力 |
| `POST /api/settings/memory/promote` | 手动切换星标档位（`B → S` 跨库晋升、`A ↔ S` 切换）或单条编辑/失效（支持可选 `kind: "science" \| "workspace"` + `directory`） | 本机主人与同账号接力 |
| `GET /api/bot/memory` / `PUT /api/bot/memory` | Bot 单会话兼容别名路由 | 本机主人与同账号接力 |
| `GET /api/bot/removePreview` | 删除 Coda 前预览待归并的 S 级核心记忆与会话沉淀技能 | 本机主人与同账号接力 |
| `DELETE /api/bot/remove`（扩展参数） | 新增可选 `retainMemoryIds` 与 `retainSkills`，在单次删除事务内完成遗产归并与目录清理 | 本机主人与同账号接力 |

- **对话与对外 MCP 工具对齐（`AGENTS.md`「工具化与 MCP」）**：
  - 升级内置 `memory` 工具参数（保持向后兼容）：`add` 新增可选 `tier`（`"explicit" | "durable" | "ephemeral"`，缺省按规则归 `durable`）、`kind` 与 `why`；`search` 新增可选 `includeCrossSession`（默认 `true`）与 `includeEphemeral`（默认 `true`）。**M4 增补**：当配置启用 `extractorModelId` 时，动态收紧 `toolDescriptor.json` 对主模型的指引，明确主模型专注按需 `search` 与用户显式“记住 / 忘掉 / 改称呼”同步写入，日常隐式信息交由后台旁路提取，减少对主回复的打断。
  - 在 `packages/bot` 的 `reviewToolCall()` 中保持现有风险边界：`search` / `read` 为只读；写入与整理仅开放给有可写作用域的主人会话，受限配对设备与访客回合严禁读写主人记忆。

---

## 7. 分阶段实施与验证路线（M1–M4）

| 阶段 | 范围 | 交付与验收标准 |
| --- | --- | --- |
| **M1：存储底座、4 档熵定级与自定义向量打通**（已落地） | 1. 修复 `BoundModel::embedding` 自定义供应商向量调用；<br/>2. 落地 `memory.db` 扩列（`tier / kind / why / hitCount`、`sessionDigests`）与独立 `ephemeral.db`（含 $R(t)$ 衰减计算、检索命中强化与过期清理）；<br/>3. 升级 `memory` 工具与上下文压缩提取提示词支持 S/A/B/0 四档分流及无向量 FTS5 完整降级 | `cargo check --workspace --locked`、`cargo clippy` 与 `bun run typecheck` 通过；在临时副本验证本机自定义向量模型（如 Ollama / LM Studio）对话检索返回 `retrieval: "hybrid"`，无向量模型时正常分流并按 FTS5 召回 |
| **M2：`.memory/MEMORY.md` 双向同步与周期整理器**（已落地） | 1. 实现 `~/.coda/cd-<uuid>/.memory/MEMORY.md` 及 `shared/.memory/MEMORY.md` 的解析、生成、`WriteQueue` CAS 双向同步与内部路径保护；<br/>2. 实现 `MemoryConsolidator` 后台空闲调度、专用整理模型路由、跨会话 L0/L1 向量检索与 `procedure → SKILL.md` 自动沉淀；<br/>3. 实现删会话遗产归并后端（`removePreview` + 扩展 `remove`） | 临时副本实测：修改 `.memory/MEMORY.md` 与库内状态双向一致；手动与到期触发整理可合并同义项、产出符合契约的会话档案与 `SKILL.md`；删会话原子保留勾选的 S 级记忆进入全局共享层 |
| **M3：「设置 → 记忆」独立菜单与会话详情前端闭环**（已落地） | 1. 新增设置一级菜单「记忆」（配置调度 + 记忆库总览）并精简「个性化」面板，平滑迁移旧 `settings.personalization` 字段；<br/>2. 在 `botDetailBody.vue` 新增「记忆」Tab（档案查看编辑、星标切换、沉淀技能展示与立即整理）；<br/>3. 落地单弹窗 `botRemoveDialog.vue` 删除确认与遗产勾选；<br/>4. 同步重生成 `frontendApi.json` 并更新 `memoryAndContext.md`、`botMode.md`、`projectMap.md` | 前端类型检查与构建通过；桌面端实机副本走通设置配置、会话详情编辑星标、单弹窗删会话保留记忆及旧配置升级兼容 |
| **M4a：日常提取模型配置与压缩提取分流**（待实施） | 1. `crates/codaRuntime/src/memory/mod.rs` 的 `MemoryConfig` 新增 `extractorModel: Option<String>`（`settings.memory.extractorModelId`）；<br/>2. `crates/codaRuntime/src/desktop/memory.rs` 的 `afterCompaction` 优先走 `extractorModelId`（留空回退主会话模型）；<br/>3. `apps/desktop/web/src/components/settings/panels/memory/config.vue` 新增「日常记忆提取模型」下拉项（默认留空，与周期整理模型独立） | `cargo check --workspace --locked`、`cargo clippy` 与 `bun run typecheck` 通过；配置后压缩提取走指定轻量模型，留空 100% 保持原行为 |
| **M4b：防抖微批旁路调度器 `SidecarExtractor`**（待实施） | 1. `store.rs` 为 `sessionDigests` 平滑补列 `lastExtractedLeafId`；<br/>2. `packages/bot/src/memory.ts` 新增 `buildTurnMemoryExtraction()`（区分叠加合并 vs 反转失效、识别主模型已写标记、禁打 `explicit`）；<br/>3. `extraction.rs` 新增 `prepareTurnExtraction()` 与强制降级 `explicit → durable` 校验；<br/>4. `desktop/memory.rs` 与回合收尾钩子接入 45s 防抖 / 6 轮微批 / 切会话单飞调度与 25s 超时退避 | 手工实测：① 连续 3 次“把这段翻译一下”后双库 `+0` 条；② “喜欢西瓜 → 也喜欢胡萝卜 → 戒糖不吃西瓜”完成合并与软失效且检索不命中旧条；③ 显式“记住…”同步写 S 级后旁路不双写；④ 旁路强输出 `explicit` 被 Rust 降级为 `A`；⑤ Science 会话绝不写入 `owner` |
| **M4c：主工具提示词瘦身与可观测状态**（待实施） | 1. `toolDescriptor.json` / `tool.rs` 在启用 `extractorModelId` 时动态收紧主模型日常隐式写入指引；<br/>2. `GET /api/settings/memory/status` 与设置页展示旁路提取统计与最近降级原因；<br/>3. 同步更新 `docs/memoryAndContext.md` 落地状态表 | 实测：启用旁路后主模型普通闲聊不再中途打断调 `memory.add`，触发「立即整理」仍使用 `consolidationModelId` 正常蒸馏 `SKILL.md`，清空 `extractorModelId` 或模型断网时主对话零卡顿无缝降级 |

---

## 8. M4 评审结论与待修订项（2026-12-07）

独立只读评审对照 dev `69df553b` 源码的结论：**需较大修改**。要解决的问题真实存在：主模型的工具指引不要求主动记隐式信息，隐式提取只在压缩成功后跑一次，短会话从不压缩也就从不提取。但 §4.4 有几处实现前提不成立，触发机制偏重。

| 级别 | 问题 | 证据 | 修订方向 |
| --- | --- | --- | --- |
| P1 | 「Rust 硬去重沿用 0.92」在提取路径上不存在：余弦 ≥ 0.92 拦截只在工具 `add` 里且依赖锁外先算好的探测向量；`applyExtraction` 的 `add` 直接调 `store::addWithMeta`，无新颖度检查；「无向量走 FTS5 高重叠检测」也不存在，工具只返回 `similar` 列表不拦截 | `crates/codaRuntime/src/memory/tool.rs:376-381`、`memory/extraction.rs` | 写成 M4b 新增工作（锁外算向量、加锁后比对），或明确只靠切片标记，不写「沿用」 |
| P1 | 游标粒度不对：`sessionDigests` 以 `botFile` 为主键，但 `markDirtyForScope` 按作用域写行（`workspace:*` 整个工作区一行，`__science__`、`__shared__` 各一行），Harness 同一工作区多个会话共用一个 `lastExtractedLeafId` 必然串位；Science 用独立 `MemoryStore`，游标落库未写清 | `memory/store.rs:313`、`desktop/mod.rs:180` | 游标按会话文件存（会话 JSONL 元数据或以会话路径为键的独立表），写明删会话、删消息时的清理 |
| P1 | 只禁「打 S 级」保护不住 S 级：现有 `applyExtraction` 中 `explicit` + `why` 的 `add` 与 `update` 都会升 S，候选集包含 S 条目，`invalidate` 可作废 S 条目，小模型误判可能改写或作废主人锁定的规则 | `memory/extraction.rs` | 旁路模式下 S 条目一律禁止 `update`/`invalidate`（只读展示），`add` 与 `update` 两条路径都降级 |
| P1 | 接力时「改走在线账号模型」是静默改路由：现有 `resolveConsolidationModelId` 对远端连接遇 `custom:` 直接返回 `403`；用户选离线模型通常是为了不让对话出本机，旁路发出的是原文切片，比压缩摘要更敏感 | `memory/consolidate.rs:240` | 只允许跳过；主会话用离线模型时不得把原文切片发给在线提取模型，至少显式提示 |
| P2 | 触发时机写作「压缩前」，实际挂在 `CompactEvent::Saved` 之后；M4a 只换模型时压缩提取是否同样强制降级 S 级，§4.4.1 与 M4a 表述矛盾 | `desktop/execution/output.rs:93-96` | 统一表述 |
| P2 | 成本估算偏乐观：两轮之间停顿常超过 45 s，静默防抖实际近乎每轮触发 | §4.4.2 | 按实际触发频率重估 |
| P2 | 并发丢更新：`generation` 只在改设置、清库时递增，主模型在提取请求期间 `update` 同一条目时，旁路会用过期内容覆盖 | `memory/extraction.rs` | 落盘时比对 `updatedAt` |
| P2 | 群聊、网页与工具输出会注入记忆，旁路读原文切片，暴露面比读摘要大；Harness 污点回合是否应排除在旁路之外待核实 | §4.4 | 污点回合不进旁路，或单独评估 |
| P2 | 提取超时与输出上限由 60 s / 1200 token 改为 25 s / 512 属新设定 | §4.4 | 注明「由 X 改为 Y」 |

引用核对：0.92 与 FTS5 去重、「压缩前」兜底、把 `sessionDigests` 当作按会话的表三处有误；`MemoryConfig.consolidationModel`、两段式锁 `prepareExtraction` → `applyExtraction` 校验 `generation` 与 `shown`、单批最多 5 条、B 级命中 ≥ 3 次晋升（`memory/consolidate.rs:503`）、`memoryAccess()` 与 `buildMemoryExtraction`、`redactSecrets`（`approval/redact.rs`）均准确。

建议的收窄：

- M4a 合理，可单独先做，补上「`custom:` 且非本机连接返回 `403`」。
- M4b 的四种触发合并为一种：会话空闲 N 分钟或未提取轮数达到阈值，单飞；去掉「切会话」与「关窗口前异步收尾」（进程退出时异步任务跑不完，页面断开后回复也照常继续）。
- 不新建 `buildTurnMemoryExtraction`，复用 `buildMemoryExtraction` 与 `prepareExtraction`，把摘要换成游标后的原文切片，再加一个旁路模式标志控制 S 级降级与禁止改动 S 条目。
- 「分支回滚取最近 4 轮」与「连续失败 3 次跳过整批」先砍，只保留游标失效时重置到当前叶子。
- M4c 统计面板延后，只保留「最近失败原因」；动态收紧主工具描述的必要性存疑（现行指引本就不要求主模型主动记隐式琐事）。

回归风险：留空 `extractorModelId` 时风险低；主要风险点是 `applyExtraction` 增加降级标志时不得改变压缩提取现有的 S 级语义。
