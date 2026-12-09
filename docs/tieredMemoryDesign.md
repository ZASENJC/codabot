# Coda Bot 分层记忆、周期整理与遗忘系统立项设计

> 状态（2026-12-09）：
> - **M0–M3（已落地）**：M0 立项定稿（决策 `M-D1`～`M-D9`）；M1–M3 全链路代码已在 `dev` 落地，落地时（2026-12-04）通过全仓 `typecheck`、`frontendApi.json`（当时 326 条路由）校验、Web 构建、`cargo check --workspace`、`cargo clippy` 及本机原生宿主端到端链路实测；连接真实在线网关向量模型与线上大模型长周期睡眠整理效果随日常使用持续观察。现行基线总览见 [`docs/memoryAndContext.md`](./memoryAndContext.md)。
> - **M4（M4a 与 M4b 均已合入 `dev` · 2026-12-08）**：在保留 M1–M3 双库分层、混合检索、遗忘曲线与每周大模型 `Memory → SKILL.md` 蒸馏的基础上，新增 **「主对话 / 旁路提取 / 周期整理」三脑分工** 设计（决策 `M-D10`～`M-D14`，见 §4.4、§6.1 与 §7 `M4a–M4b`）；第一轮独立评审与第二轮源码复核的处理记录、维护者拍板结论见 §8。设计已于 2026-12-07 合入 `dev`（`d1f0fe94`）；M4a 与 M4b 已随 `6b63d369`（`merge(core4)`）合入 `dev` 并完成后续旁路密钥/事务/污点加固。
> 权威边界：全仓通用红线服从 [`AGENTS.md`](../AGENTS.md)，客户端单 Rust 宿主、C1–C4 契约、钥匙串凭据隔离与工作区写队列服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)，Coda Bot 会话与专属目录规则服从 [`docs/botMode.md`](./botMode.md)，前端视觉与弹窗/表单交互服从 [`docs/designSystem.md`](./designSystem.md)。本文档是 **Coda Bot 分层记忆、高低熵评分、旁路轻量决策提取、会话记忆档案、独立临时库遗忘机制与「设置 → 记忆」独立面板** 的唯一立项设计文档。

---

## 1. 立项背景与已拍板决策（M0）

### 1.1 立项前记忆体系的痛点（M1–M3 已解决）

立项前的记忆系统（`crates/codaRuntime/src/memory/`）虽已完成单库 SQLite FTS5、基础向量混合检索与上下文压缩顺带提取，但在长期重度使用下存在五处明显短板：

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
| `M-D10` | 三脑职责与权限隔离（M4） | 将记忆链路拆为主对话模型（读 + 显式指令同步写）、旁路提取 `SidecarExtractor`（会话空闲或攒满回合后后台单飞，负责噪音过滤、日常隐式入库与重复/改口判定）与周期整理大模型 `MemoryConsolidator`（M2 现行，不变）；旁路模式下由 Rust 在 `applyExtraction` 强制：**不产生 `S` 级（`add` 与 `update` 两条路径都降级）、不 `update` / `invalidate` 已有 `S` 条目、不改 `memory.md`、不生成 `SKILL.md`**；压缩提取按 `extractorModelId` 绑定模型时同样套用前两条降级（`M-D13`） | §2.1、§4.4.1、§4.4.3 |
| `M-D11` | 显式同步 + 隐式异步双通道与防双写（M4） | 用户明确要求“记住 / 忘掉 / 改称呼”时仍由主对话同步调用 `memory` 工具落盘并即时确认；日常隐式偏好与事实交给旁路异步处理。防双写以切片中标注主模型已写入记录为主防线，另由 M4b **新增**旁路落盘前的向量新颖度拦截（锁外算向量、加锁后比对 `≥ 0.92`）；无向量时只有现行同作用域原文完全相同去重 | §4.4.2 |
| `M-D12` | 单一触发与按会话游标（M4） | 只保留一种触发：会话空闲满 3 分钟或未提取回合数达到 6（首期固定，不开放设置项），同会话单飞；游标按会话文件存入 `memory.db` 独立表 `extractionCursors`（不放按作用域成行的 `sessionDigests`）；游标不在当前分支上时重置到当前叶子；只有 `applyExtraction` 返回 `Applied` 才推进游标，模型失败与 `Skipped`（租约失效、`generation` 变化等）都保留游标待下次触发；污点回合直接推过游标 | §3.3、§4.4.2 |
| `M-D13` | 独立日常提取模型与零感知降级（M4） | 新增 `settings.memory.extractorModelId`（独立于 `consolidationModelId`）；留空时旁路不启动、压缩提取 100% 保持现行行为；配置后压缩提取也改用它并**降级**（不产 S、S 条目只读）；主会话用离线自定义模型而提取模型在线时，旁路跳过（不设放行开关），压缩提取回退主会话模型并保持现行语义 | §4.4.1、§4.4.4、§6.1 |
| `M-D14` | 多端与受限连接边界（M4） | 首期只在桌面 Coda Bot 与 Harness 的主人交互回合启用；群聊（服从 `M-D1`）、Science（后续单议）、例行任务与转达、受限配对设备与 Android 不启用；同账号接力回合遇 `custom:` 提取模型只跳过、不改路由；工具结果与宿主生成的续跑提示不进切片，带污点的回合不进旁路；含真实密钥形态的条目整条丢弃（专用规则，不复用外传闸门的指纹判定） | §4.4.2、§4.4.3、§4.4.4 |

---

## 2. 总体架构与存储拓扑

### 2.1 数据流与分层全景

```mermaid
flowchart TB
  subgraph turn["日常对话与三脑写入通道（快通道）"]
    chat["主对话模型：常驻便利贴/L0/S级 + 按需 search<br/>仅显式“记住/忘掉/改称呼”同步写"]
    sidecar["旁路提取 SidecarExtractor（M4 · 后台单飞）<br/>会话空闲或攒满回合 · 筛噪音 · 判重与改口（禁产 S / 禁改 S / 禁生 SKILL）"]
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
| **QQ 会话记忆**（IM 连接 IC4） | `<botHome>/<主 Coda 的 cd-<uuid>>/QQ记忆/<会话目录>/.memory/`（信息文件 `chat.json` 与独立的 `memory.db`、`ephemeral.db`） | 白名单里的每个 QQ 群聊、私聊各一套独立库，作用域固定为 `qq:chat`；群聊只从群里公开发言与主人明确让记的内容提炼 | 与主记忆库、其他 QQ 会话互不可见；拒绝符号链接；只经 `crates/codaRuntime/src/qqChatMemory.rs` 读写，详见 [`imConnectorDesign.md`](./imConnectorDesign.md) §7 |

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
     - `botFile text primary key`、`botName text not null`、`l0Abstract text not null`、`fileSha256 text not null`、`dirtySince text`、`consolidatedAt text`、`embedding blob`、`embeddingModel text`
2. **独立临时库 `<data>/memories/ephemeral.db`**（全新独立库）：
   - `ephemeralMemories` 表 + 配套 `ephemeralFts`（`unicode61` 双字滑窗全文索引）：
     - `id text primary key`、`scope text not null`（`owner` 或 `agent:<botFile>`）、`content text not null`、`terms text not null`
     - `initialScore real not null default 0.4`、`hitCount integer not null default 0`
     - `createdAt text not null`、`lastHitAt text`、`expiresAt text not null`
     - `embedding blob`、`embeddingModel text`
3. **M4 新增旁路提取游标表 `extractionCursors`**（建在旁路实际写入的那个 `MemoryStore` 的 `memory.db` 中，首期即全局库）：
   - `sessionKey text primary key`（会话文件的规范化路径：Bot 为 `.agent/sessions/<botFile>`，Harness 为对应会话文件）、`scopeKey text not null`（该会话的记忆作用域，用于按作用域批量清理）、`leafId text not null`（已提取到的叶子消息 ID）、`updatedAt text not null`
   - 清理规则见 §4.4.2 第 4 条。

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

临时记忆在时刻 $t$ 的有效留存度 $R(t)$ 定义为：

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
   - **Coda Harness** 按规范化目录派生稳定作用域 `workspace:<wsId>`，档案直接位于工程目录 `<workspace>/.memory/MEMORY.md`（沉淀技能位于 `<workspace>/.memory/skill/<slug>/SKILL.md`）；若工程处于 Git 仓库、linked worktree 或 submodule 中，经双向工作树关联校验后将 `/.memory/` 写入公共 `$GIT_COMMON_DIR/info/exclude`（默认不追踪，且绝不改动用户仓库的 `.gitignore`）。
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
4. **QQ 会话记忆（白名单制，一会话一独立库）**：QQ 插件设置里加入白名单的群聊、私聊，各自由 `MemoryStore::openQqChat()` 打开独立库、经 `MemoryContext::forQqChat()` 隔离（`isolated`，只读写本会话的 `qq:chat` 作用域，群友回合只读），不读写主记忆库与其他 QQ 会话；主人回合可按问话最多带 3 个会话的记忆做跨会话查询。定期整理在主记忆库之后逐个处理开了「定期整理」的会话；旁路提取器不处理 QQ 会话。白名单、各项开关、群聊攒批提炼与旧版 `.agent/qqMemories/` 迁移见 [`imConnectorDesign.md`](./imConnectorDesign.md) §7。

---

### 4.4 旁路提取器（`SidecarExtractor` · M4 立项设计，已按评审修订）

**要解决的问题（已对照源码核实）**：

- 主模型 `memory` 工具指引（`crates/codaRuntime/src/memory/toolDescriptor.json` 的 `promptGuidelines`）只要求按需 `search`、写入前先查重，不要求主动记录对话中自然流露的隐式偏好与事实；
- 隐式提取目前只有一条路径：`desktop/execution/output.rs` 在 `CompactEvent::Saved`（压缩摘要**保存之后**）调用 `desktop/memory.rs` 的 `afterCompaction`，用主会话模型对摘要提取一次（超时 60 s、输出上限 `min(模型上限, 1200)` Token）。短会话从不压缩，也就从不提取。

M4 不改 M1–M3 的任何已有语义，只补一条旁路：会话空闲或攒满回合后，用独立的提取模型对游标之后的原文切片做一次提取。旁路**复用**现有 `buildMemoryExtraction`（`packages/bot/src/memory.ts`）→ `prepareExtraction` → `applyExtraction`（`crates/codaRuntime/src/memory/extraction.rs`）链路，只把输入从压缩摘要换成原文切片，并给 `applyExtraction` 加模式参数（现行 / 降级 / 旁路，见 §4.4.3）与区分 `Applied` / `Skipped` 的返回值，不新建平行实现。

#### 4.4.1 权限矩阵

| 能力 | 主对话模型 | 压缩提取（M4a：留空或回退主会话模型时现行；按 `extractorModelId` 绑定时降级） | 旁路提取（M4b） | 周期整理（`MemoryConsolidator`） |
| --- | --- | --- | --- | --- |
| 检索 `memory.search` | ✅ 按需调用 | — | — | 仅读本会话高熵清单 |
| 改全局置顶 `memory.md` / 称呼 | ✅ 用户明确要求时 | ❌ | ❌ | ❌ |
| 产生 **S 级** | ✅ 需附 `why` | 现行：✅ `explicit` + `why` 的 `add` 与 `update` 可升 S；降级：❌ 与旁路同样降为 `A` | ❌ `add`、`update`（含临时条目转高熵）两条路径都强制降为 `A` | ✅ 仅保留或显式替换已有 S 级 |
| 改动已有 **S 条目** | ✅ | 现行：✅；降级：❌ 只读，指向 S 条目的 `update` / `invalidate` 丢弃 | ❌ S 条目只作只读上下文，指向 S 条目的 `update` / `invalidate` 一律丢弃 | ✅ |
| 写 **A / B 级** | ✅（现行指引本就不要求主动记隐式琐事） | ✅ | ✅ 日常主力写入方 | ✅ 跨周合并 / 晋升 `B → A` |
| `invalidate` | ✅ 用户要求忘掉时 | ✅ 限本批 `shown`（降级时不含 S） | ✅ 限本批 `shown`、非 S 且候选 `updatedAt` 未变 | ✅ |
| 重写 L0 摘要 / 蒸馏 `SKILL.md` | ❌ | ❌ | ❌ | ✅ 唯一生成方（单会话上限 5 个） |

降级只看本次实际绑定的模型：压缩提取按 `extractorModelId` 绑定时降级；`extractorModelId` 留空、或按 §4.4.4 回退主会话模型时保持现行语义（降级的理由是较弱的提取模型不应产生 S 级，回退到主会话模型时该理由不成立）。

回归红线：压缩提取以现行模式调用时，行为必须与现有代码一致（S 级语义、条数与字数上限、`shown` 白名单、租约与 `generation` 校验、60 s / 1200 Token 都不变）；以降级模式调用时只多出 §4.4.3 第 3、4 道校验，其余同上。`applyExtraction` 返回值改为 `ExtractionOutcome` 后，压缩提取调用方只记录 `Skipped` 原因，不改行为。

#### 4.4.2 触发、游标与防双写

1. **显式同步 + 隐式异步双通道（`M-D11`）**：
   - 用户当面提出「记住 / 别再犯 / 忘掉 / 改称呼」时，仍由主对话模型同步调用 `memory` 工具，落盘后再回复确认；
   - 日常对话中自然流露的偏好、项目事实、近期背景与改口信息，交给旁路在后台提取，主回复不受影响。
2. **登记**：只有 `OutputHost.extraction` 已装配（`desktop/execution.rs` 中 `resource.memory` 有值）的主人交互回合，在回合结束时登记为待提取；不满足 §4.4.4 启用范围的回合不登记。回合中出现过污点（`approval` 回合状态 `tainted`，见 `approval/guard.rs` 的污点来源；含由 `InitialTurnGuard::remoteOrigin()` 从第一步起带污点的远程联调来信回合，登记时以审批护栏状态与分支内工具结果扫描取或）时，该回合不进旁路，并把游标直接推到该回合末尾（该回合之前尚未提取的回合随之放弃，由压缩提取兜底；已拍板接受）。登记之外，切片构建时按分支内工具结果行再判一次污点（与审批护栏同一判定 `approval::remoteTaintedRow`），读过污点来源的回合整轮丢弃、不进切片也不作前文锚点，覆盖功能关闭期间未登记、或污点推进因失效未执行的回合。会话目标续跑轮（`sessionGoal`）与分叉子回合（`subagentFork`）按各自立项不装配 `OutputHost.extraction`，自然不登记、不计入回合阈值。
3. **单一触发（`M-D12`）**：回合结束后若未提取回合数达到 6 立即触发；否则为该会话（重新）设一个 3 分钟空闲延时，期间有新回合开始即取消，到点触发。两项参数首期固定，不开放设置项。同一会话单飞，运行中到达的新回合留给下一批。**不设**「切换会话」与「关闭窗口前收尾」触发：页面断开后回复照常继续，进程退出时未执行的批次直接丢弃，游标未推进，下次触发时自然补上（受切片上限约束只取最近内容）。
4. **游标（`extractionCursors`，见 §3.3）**：
   - 不放在 `sessionDigests`：该表虽以 `botFile` 为主键，实际按作用域成行（`store.rs` 的 `markDirtyForScope` 把 `workspace:*` 整个工作区写成一行，`owner` 与 `science:workspace` 分别写成 `__shared__` 与 `__science__`），Harness 同一工作区多个会话共用一行必然串位；
   - 每次只读当前分支 `(leafId, 当前叶子]` 的消息；`leafId` 不在当前分支祖先链上（切分支、重发）时重置为当前叶子，本次不提取；删消息只把消息与关联行改写为占位（`history/work/delete.rs`），不影响游标，占位行不进切片；首次启用（无行）从启用后的第一个回合开始，不回扫历史；
   - **推进条件**：只有 `applyExtraction` 返回 `Applied(n)`（含 `n = 0`：模型判为噪音输出空数组、各条均被校验丢弃）或本地预过滤直接跳过时，才推进到本批末尾叶子；模型调用失败（超时、非法 JSON、模型报错）、按 §4.4.4 跳过、以及 `applyExtraction` 返回 `Skipped(reason)`（存储实例已切换、记忆已关闭、`generation` 变化、工作区写租约失效、库未打开）都不推进，只记录最近一次失败或跳过原因，等下一次触发。现行 `applyExtraction` 在这些情况下返回 `Ok(0)`，与「成功但无变更」无法区分，据此推进会把未落盘的批次误判为已提取，因此返回值改为 `ExtractionOutcome::{Applied(usize), Skipped(reason)}`（M4a 随降级模式一并改签名）；旁路批次的游标经 `applyExtractionWithVectors` 的 `cursor` 参数与本批记忆写入在同一 `memory.db` 事务内提交（零条变更同样提交游标），提交前在状态锁内核对会话 epoch（与 `invalidateAll` / `invalidateScopes` 同一把锁），删会话、清库、关闭旁路或有污点回合登记导致会话已失效时整批回滚、记忆与游标都不写（返回 `Skipped(GenerationChanged)`，本批静默结束），返回 `Applied` 即游标已推进，不存在记忆已写而游标未动、下批重复提取同一切片的窗口；
   - **清理**：Bot 会话删除时，`DELETE /api/bot/remove` 经 `store.rs` 的 `removeBotScopesOnly` 在删除 `sessionDigests` 行的同一事务内删除对应游标行；Harness 没有删除会话的路由（`management/mod.rs` 的 `/api/agent/*` 只有 `archive` 归档标记，会话文件保留），不在路由里清游标；清空记忆库时整表清空；会话文件已不存在的孤儿行（磁盘上被删的 Harness 会话、工程移动后的旧路径等）由 `MemoryConsolidator` 每次运行时顺带清理。
5. **本地预过滤**：切片只取用户原话与助手最终正文，丢弃思维链、工具调用参数与**全部工具结果**（网页、命令、远端终端输出都不进切片）、图片与长代码块；读过污点来源工具结果的回合，其用户原话与助手正文一并丢弃；并过滤 `codaGoalRound` 标注的续跑用户消息（宿主生成的续跑提示）及标注行本身，续跑轮的助手正文同样不进切片（续跑轮由工具驱动、旁路不登记，拿不到其污点状态）；转达（`codaRelay`）与远程联调来信（`codaLinkMessage`）标注的用户消息连同该轮助手正文同样整轮过滤，也不作前文锚点；被过滤内容不占 2500 字预算；整批只剩极短确认词（如“好 / 嗯 / 收到”）时不调模型，直接推进游标。
6. **防双写**：
   - **切片标记（主防线）**：某回合含主模型成功执行的 `memory`（`add` / `update` / `invalidate` / `save` / `nickname`）结果时，在切片中附注 `[该回合已由主模型同步写入记忆：<摘要>]`，要求跳过已覆盖事项；
   - **向量新颖度拦截（M4b 新增，现行提取路径没有）**：现行 `≥ 0.92` 拦截只存在于工具 `add`（`memory/tool.rs` 约 376–381 行），依赖锁外先算好的探测向量；`applyExtraction` 的 `add` 直接调 `store::addWithMeta`，没有新颖度检查。旁路在解析出 `operations` 后、调用 `applyExtraction` 前，于锁外为每条 `add` 内容算向量，`applyExtraction` 加锁后用 `search::maxSimilarityInScope` 在同作用域比对，`≥ 0.92` 即丢弃该条（不强化旧条，避免误判推高命中）；未配置向量模型或向量模型与当前设置不一致时跳过这一道；
   - **无向量时**：只有 `store::addWithMeta` 现有的同作用域原文完全相同去重，不存在「FTS5 高重叠检测」，M4 也不新增。
7. **并发与丢失更新**：沿用两段式锁（`prepareExtraction` 在同一临界区取候选与 `generation` → 释放锁发请求 → `applyExtraction` 重新加锁校验 `generation`、`shown` 与工作区租约）。`generation` 只在改设置、清库时递增，防不住同一条目被并发修改，因此旁路模式下候选快照额外记录每条的 `updatedAt`，`update` / `invalidate` 落盘前比对，不一致即丢弃该条。已核实：高熵 `update` 本就写时复制（`store::updateWithMeta` 新建行，旧行写 `invalidAt` 与 `supersededBy`），主模型改过的旧 ID 已失效，旁路再改会因查不到有效行被跳过；需要这道比对的是原地修改的路径——`.memory/MEMORY.md` 双向同步与界面编辑（`memory/archive.rs` 原地 `update memories set content`）以及临时库 `ephemeral::updateContent`。检索命中也会刷新临时条目的 `updatedAt`，少数批次会因此保守丢弃，可以接受。
8. **超时与上限**：旁路单次超时由压缩提取的 60 s 改为 **25 s**，输出上限由 `min(模型上限, 1200)` 改为 **`min(模型上限, 512)`** Token；压缩提取保持 60 s / 1200 不变。25 s 只覆盖提取模型推理与锁外向量探测，落盘（不可取消的阻塞写入）在超时之外完成，避免写入已提交却按超时处理。

#### 4.4.3 输入输出契约与 Rust 校验

- **输入拼装**：`buildMemoryExtraction` 增加两个标志：`restricted`（M4a，降级模式与旁路共用）打开时说明文字加上“不得输出 `explicit`”“标注为只读的 S 条目不得修改或作废”，示例 JSON 去掉 `explicit`；`slice`（M4b，仅旁路）打开时改为“资料是对话原文切片而非摘要”。`prepareExtraction` 在降级与旁路模式下给 S 候选加只读标注，旁路模式另用切片文本代替摘要做关键词候选检索，候选条数沿用现行上限（高熵两轮各 Top-8、临时 Top-4）。
  1. 前文锚点（≤ 300 字）：游标前 1 回合的精简上下文，防止“那就按第二种来”这类代词断章取义；
  2. 待提取切片（≤ 2500 字，超出时只保留最近的部分）：用户原话 + 助手最终正文 + 主模型同步记忆标记；
  3. 候选集：`prepareExtraction` 返回的候选（`id / scope / tier / content`）。
- **输出**：沿用 `parseMemoryExtraction` 的 `{"operations": [...]}` 格式与现行单批最多 5 条（`add` / `update` / `invalidate`）；`update` 用于叠加型偏好合并或事实修正，明确反转时 `invalidate` 旧条并 `add` 新条。
- **Rust 校验（`applyExtraction`）**：模式参数 `ExtractionMode` 取三值——`Current`（现行，第 1、2、8 道）、`Restricted`（压缩提取按 `extractorModelId` 绑定时，加第 3、4 道）、`Sidecar`（旁路，第 1–8 道全部生效）；返回 `ExtractionOutcome::{Applied(usize), Skipped(reason)}`（§4.4.2 第 4 条）。
  1. `scope` 必须属于本回合可写作用域（`MemoryContext.write`，来源为 `packages/bot/src/index.ts` 的 `memoryAccess()`）——现行；
  2. `update` / `invalidate` 的 `id` 必须在本批 `shown` 白名单内——现行；
  3. `explicit` 一律降为 `durable`，`add` 与 `update`（含临时条目转高熵）两条路径都降——新增（`Restricted`、`Sidecar`）；
  4. 指向 S 条目的 `update` / `invalidate` 丢弃——新增（`Restricted`、`Sidecar`）；
  5. 候选 `updatedAt` 不一致的 `update` / `invalidate` 丢弃——新增（`Sidecar`）；
  6. 向量新颖度 `≥ 0.92` 的 `add` 丢弃——新增（`Sidecar`）；
  7. 密钥拦截——新增（`Sidecar`）。现有 `approval/redact.rs` 的 `redactSecrets` 只按 JSON 键名脱敏，不能当内容拦截；也**不复用** `approval/guard.rs` 的 `secretLike`：其 `tokenChar` 把 `/ . - _ +` 都算作词内字符，只判「长度 ≥ 20、含字母与数字、不同字符 ≥ 10 种」，在外传闸门里只是指纹提取器（同一 token 须既出现在已读本机内容中、又出现在外传请求中才触发），单独用作拦截会误杀带数字的路径、模型 ID（如 `claude-sonnet-4-5-20250929`）、URL、UUID 与带日期的分支名。M4b 在 `memory` 模块内单独实现面向真实密钥的判定，对 `content` / `why` 与 `invalidate` 的 `reason` 生效，命中只丢弃该条（同批其他条目照常处理，游标照常推进）：
     - 已知前缀：`sk-`、`ghp_` / `github_pat_`、`AIza`、`xoxb-` / `xoxp-`、`AKIA`、`Bearer ` 后接 token、PEM `-----BEGIN … PRIVATE KEY-----`；
     - JWT：`eyJ` 起头、三段 base64url 组成的 token；
     - 网址内嵌口令：`scheme://user:password@host`，口令为空、`password` 等占位词、全 `*` / `x` 或以 `<` `$` `{` 起头的模板变量不拦；
     - 赋值语境：`=`、`:`、`：` 前的键名按分隔符、空格与大小写切词，先去掉末尾的纯数字与环境限定词（`prod` / `test` / `dev` / `staging` / `live` / `ro` / `rw` / `local` / `ci` / `base` 等，如 `API_KEY_PROD`、`GITHUB_TOKEN_RO`、`SECRET_KEY_BASE`），再只看末词（及其前一词）分三档；键名含 `public` / `id` / `hash` / `sha` / `fingerprint` / `gpg` / `commit` 等表示公开指纹、哈希或标识的词时不判：
       - 口令类（末词 `password` / `passwd` / `passphrase` / `pwd`，或中文「密码 / 口令」）：值为长度 ≥ 8、无空白的可见 ASCII，含大写、小写、数字、符号（`-` `_` `.` 不计）中至少三类即拦（如 `Xk9#mP2$vL8@qR5!`、`P@ssw0rd`，以及 `GuestNetwork2024Spring` 这类好记口令）；占位（`<…>`、`${…}`、`{{…}}`、全 `*` / `x`、含 `your` / `example` / `placeholder` / `changeme` 等）、环境变量引用、路径（含 `C:\` / `D:/` 盘符）与网址、代码写法（`body.password`、`getPassword()`，以及字母起头的标识符后紧跟 `<`、`[`、`|`、`::` 的类型写法，如 `Option<String>`、`Optional[str]`、`string|null`、`Self::Password`）不拦；
       - 强凭据类（末词 `secret` / `token` / `credential` / `apikey` 等，`api` / `access` / `secret` / `private` / `hmac` / `signing` / `webhook` 等后接 `key`，或中文「密钥 / 令牌 / 凭据」）：值为 ≥ 32 位十六进制（`0x` 前缀除外）、≥ 20 位字母数字混合的随机值（纯小写加数字时取不含 `-` `_` 的最长一段判定数字散布），或含 `/` 的大小写混合 base64（如 AWS 私密访问密钥）即拦，随机值判定排除驼峰标识符；
       - 弱键名（末词单独的 `key` / `pass` / `auth` / `cookie` 等，如 `bundle key`、`CI pass`）：只按随机值判定（同样排除驼峰标识符），不拦十六进制；
     - 高熵长 token：只在不含 `/`、`.` 的连续 token 上判定（路径、URL、域名、文件名与版本号由此排除），并排除 UUID、日期与时间戳、纯十六进制哈希（如提交 SHA）与驼峰标识符（至少两个大写字母，且成词片段覆盖 ≥ 70% 的字母；成词片段指含元音的「大写后接至少两个小写」或「至少三个连续小写」，连写缩写整段计入（`HTTPResponse`、`OAuth`），两侧为 `_` `-` 或边界的全大写缩写（`_JSON_`）也计入；如 `applyExtractionWithVectors2024Version3`、`K8sClusterProdEuWest1Node3`、`getHTTPResponseCodeFromURLParser2024v3XYZ`）等常见非密钥形态；长度、字符种类与熵的具体阈值由实现确定，以实测核对上述误杀样例（不拦）与各前缀正例（拦）为准（按 `AGENTS.md` 不新增测试模块，样例只作验收清单）；
     - 已知限制：键名只看去掉环境限定词后的末词，凭据词在中间的写法（如 `token for prod`）不判，`DB_PASS` 归弱键名，短口令不拦；弱键名后的长十六进制（如 `key: <64 位十六进制>`）不拦；口令类要求三类字符，只含两类的口令不拦，如纯小写加数字（`correcthorsebatterystaple42x`）、只有大小写（`CorrectHorseBattery`）、小写加符号（`p@ssword`）；口令类键名后的 UNC / WSL 路径（`\\NAS\Backup2024`）、相对路径（`Projects/Coda2024`）与带 `*` 的说明（`Required*`）满足三类字符时会被当作口令丢弃；少于 8 位的口令、不带键名的口令与纯小写或含 `/` 的随机值仍会漏判；口令里字母数字后紧跟 `<` `[` `|` `::` 或写成成员访问形式（`Pass.word1`）时按代码写法放过；三类字符的标识符或产品名（`Uint8Array`、`1Password`、`OWASP-ASVS-v4`、`NSString*`）写在口令类键名后会被当作口令丢弃；少数缩写密集、元音少的型号或日志串（如 `DDR5RDIMM4800MTs64GBx8ECCRegistered`），以及由无元音缩写（`Http`、`Tls`、`Grpc`、`Ctx`、`Cfg`、`Btn` 等）拼成的驼峰标识符（如 `GrpcHttp2TransportTls13ConfigBuilder`），带数字的占位值（如 `YOUR_API_KEY_1234567890`）以及公钥、主机密钥指纹这类公开的高熵串仍会被当作密钥丢弃；
  8. 落盘后的标脏、档案同步与向量补齐沿用 `applyExtraction` 现行逻辑；旁路写入的来源标注由现行「（压缩时整理）」改为「（旁路提取）」。

#### 4.4.4 多端边界、离线模型与成本（`M-D13`、`M-D14`）

- **启用范围**：首期只在桌面 Coda Bot 与 Coda Harness 的主人交互回合（本机主人与同账号接力）启用，作用域按现行 `memoryAccess()`。
- **不启用**：
  - 群聊（`room:*` 与外部连接器群）：服从 `M-D1`，群聊不在本次改造范围；
  - Coda for Science：研讨走 `routes/science/chat.rs` 的独立链路，不经 `OutputHost` 的压缩提取，现在也没有隐式提取；是否接入及其游标载体后续单议，不在 M4 范围；
  - 例行任务与转达（无主人在场）、受限配对设备（本就没有记忆写入）、Android。
- **离线自定义模型**：
  - 设置保存：`extractorModelId` 加入 `routes/settings/mod.rs` 中「远端连接不能新选择本机离线自定义模型」的字段清单（与 `memory.embeddingModelId`、`memory.consolidationModelId` 同列），接力保存新选 `custom:` 时返回 `403`；
  - 同账号接力回合遇 `custom:` 提取模型：旁路跳过该批并记录原因，**不改走在线账号模型**；压缩提取退回主会话模型（即现行行为与现行 S 级语义，数据去向与本轮对话相同）；
  - 主会话用离线自定义模型、提取模型为在线模型时：旁路跳过（不把只留在本机的对话原文发给在线模型），不设放行开关；压缩提取退回主会话模型并保持现行语义；设置页在提取模型下拉旁提示“离线模型会话不做旁路提取”。
- **零感知降级**：`extractorModelId` 默认留空；留空时旁路调度器不启动，压缩提取用主会话模型，与 M1–M3 现行行为一致。配置后压缩提取改用该模型并以降级模式运行（§4.4.1）。
- **成本（按上限估算，未实测）**：触发参数首期固定为 3 分钟 / 6 回合，触发次数约等于「对话段数 + 段内每满 6 回合一次」，相邻回合停顿超过 3 分钟即分段；实际使用中回合间停顿常较长，最坏情况（每两回合之间都超过空闲时长）触发次数等于回合数。单批输入为锚点 ≤ 300 字 + 切片 ≤ 2500 字 + 候选与提示词，输出 ≤ 512 Token；以日均 50 回合计最坏约 50 批。主对话不受影响，不破坏主会话前缀缓存。

#### 4.4.5 典型场景端到端流转对照

| 场景 | 用户输入示例 | 主对话行为 | 旁路提取 | 周期整理 / 遗忘曲线 |
| --- | --- | --- | --- | --- |
| **一次性噪音 ×3** | “把这段翻译一下” 重复 3 次 | 直接翻译，0 写入 | 本地预过滤或模型判噪音输出空数组，推进游标 | 0 变动、0 Token |
| **叠加型偏好** | 先说“喜欢吃西瓜”，后说“也喜欢胡萝卜” | 不中断回复 | 候选含旧条，判不冲突 → `update` 合并为“喜欢吃西瓜和胡萝卜” | 长期保留 |
| **偏好反转/冲突** | “我现在戒糖不吃西瓜了” | 不中断回复 | 候选含旧条 → `invalidate` 旧条 + `add` 新条 | 检索只出新条，旧条留作审计 |
| **显式锁定指令** | “记住，客户端严禁新增 Bun API” | 当场同步调 `memory(add, explicit)` 落盘确认 | 见主模型已写入标记 → 空数组；即便误输出 `add`，也被降为 A 级并经新颖度拦截（有向量时） | S 级永不淘汰，删会话默认保留 |
| **改动锁定规则** | 闲聊中提到与某条 S 级规则相近的说法 | 不中断回复 | 该 S 条目只读，旁路的 `update` / `invalidate` 被 Rust 丢弃 | 由主人显式修改或周期整理处理 |
| **短期阶段背景** | “这两周在准备 Q4 汇报” | 不中断回复 | `add(ephemeral)` 写入 `ephemeral.db` | 30 天未命中衰减清理；命中 ≥ 3 次晋升 A 级 |
| **成熟套路变技能** | 多周沉淀出 4 步发布检查流程 | 正常协助执行 | 零散记为 A 级 `procedure`（不写 SKILL） | 周期整理归纳生成 `sopReleaseCheck/SKILL.md` |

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
   - **日常记忆提取模型（M4 新增，`settings.memory.extractorModelId`）**：下拉选择 `不启用旁路提取（默认，沿用主模型工具 + 压缩提取）`、在线账号文本模型或本机自定义供应商文本模型（同账号接力不能新选本机自定义模型，见 §4.4.4）；下拉旁只展示最近一次失败或跳过原因，并提示“离线模型会话不做旁路提取”与“选定后压缩提取也改用此模型，且不再产生 S 级记忆”。触发参数（3 分钟 / 6 回合）首期不开放设置项；批数、噪音数与增删改统计面板不在 M4 范围内。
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
- **三页切换**：Bot 详情顶部的「记忆 / 例行任务 / 资料库」（群聊为「成员 / 例行任务 / 资料库」）采用下划线标签页（形制以设计规范 §11.4 为准，无通栏分隔细线）。
- **记忆小卡片展示**：
  - **顶部工具栏**：单行展示上次整理时间与「整理」「档案」两个操作按钮。
  - **L0 摘要卡与高熵记忆小卡片**：每条记忆以统一 `12px` 圆角无硬框小卡片展示，点击任意高熵或低熵小卡片可直接就地编辑正文、依据与星标档位（支持 `⌘⏎`/`Ctrl+Enter` 保存、`Esc` 取消并同步回写 `.memory/MEMORY.md` 与增量重算向量）。
  - **沉淀技能小卡片**：列出自动提炼或手工创建的 `SKILL.md`，支持点击卡片展开预览；Bot 与 Harness 支持一键「全局」复制至全局共享技能，Science 严格隐藏全局分享入口以维持论文工作区垂直隔离。
  - **关联临时记忆折叠区**：默认折叠展示未过期 B 级临时记忆小卡片，内嵌 `3px` 圆角留存度进度条、命中次数与一键星标提拔。

### 6.3 新增与调整的原生路由及工具契约（C4 / C1）

所有新增路由统一在 `crates/codaRuntime/src/routes/` 原生实现，并同步登记至 `packages/contracts/frontendApi.json`：

| 方法与路径 | 用途 | 权限边界 |
| --- | --- | --- |
| `GET /api/settings/memory/status` | 读取记忆配置、可选日常提取模型（M4）/ 整理模型 / 向量模型列表、双库向量统计、上次周期整理状态及 M4 旁路提取最近一次失败或跳过原因（向后兼容原字段与 `/api/settings/personalization/embeddingModels`） | `appRequest`（本机主人与同账号接力；配对受限设备不可调） |
| `GET /api/settings/memory/archive` / `PUT /api/settings/memory/archive` | 按 `kind`（`"bot" \| "workspace" \| "science"`）统一读取或按 `revision` CAS 保存目标 `.memory/MEMORY.md`、高/低熵卡片列表与沉淀技能（兼容原 `/api/bot/memory`） | 本机主人与同账号接力（`directory` 经 `resolveWorkspace` 授权校验） |
| `POST /api/settings/memory/skillCopy` | 将 Bot 会话或 Harness 工作区沉淀技能复制到全局技能库（拒绝 `kind: "science"` 以保持论文工作区隔离；兼容原 `/api/bot/skill/copyGlobal`） | 本机主人与同账号接力 |
| `POST /api/settings/memory/consolidate` | 手动触发全局、指定 `botFile`、指定 Harness 工作区或指定 Science 论文工作区的立即整理（单飞互斥） | 本机主人与同账号接力 |
| `GET /api/settings/memory/entries` | 分页/搜索读取全局高熵库、各会话与 Harness 工作区摘要或临时低熵库条目（含实时留存度 `retention`） | 本机主人与同账号接力 |
| `POST /api/settings/memory/promote` | 手动切换星标档位（`B → S` 跨库晋升、`A ↔ S` 切换）或单条编辑/失效（支持可选 `kind: "science" \| "workspace"` + `directory`） | 本机主人与同账号接力 |
| `GET /api/bot/memory` / `PUT /api/bot/memory` | Bot 单会话兼容别名路由 | 本机主人与同账号接力 |
| `GET /api/bot/removePreview` | 删除 Coda 前预览待归并的 S 级核心记忆与会话沉淀技能 | 本机主人与同账号接力 |
| `DELETE /api/bot/remove`（扩展参数） | 新增可选 `retainMemoryIds` 与 `retainSkills`，在单次删除事务内完成遗产归并与目录清理 | 本机主人与同账号接力 |

- **对话与对外 MCP 工具对齐（`AGENTS.md`「工具化与 MCP」）**：
  - 升级内置 `memory` 工具参数（保持向后兼容）：`add` 新增可选 `tier`（`"explicit" | "durable" | "ephemeral"`，缺省按规则归 `durable`）、`kind` 与 `why`；`search` 新增可选 `includeCrossSession`（默认 `true`）与 `includeEphemeral`（默认 `true`）。**M4 不改 `toolDescriptor.json`**：现行指引本就不要求主模型主动记录隐式琐事；M4b 实测后若主模型仍频繁写入隐式琐事，再单独评估是否收紧。旁路不是工具，不经对外 MCP 暴露，也不新增工具登记；M4 因此不涉及 `AGENTS.md`「工具化与 MCP」中会话内控制与编排原语的统一例外条文（由新增此类工具的立项负责补入）。
  - 在 `packages/bot` 的 `reviewToolCall()` 中保持现有风险边界：`search` / `read` 为只读；写入与整理仅开放给有可写作用域的主人会话，受限配对设备与访客回合严禁读写主人记忆。

---

## 7. 分阶段实施与验证路线（M1–M4）

| 阶段 | 范围 | 交付与验收标准 |
| --- | --- | --- |
| **M1：存储底座、4 档熵定级与自定义向量打通**（已落地） | 1. 修复 `BoundModel::embedding` 自定义供应商向量调用；<br/>2. 落地 `memory.db` 扩列（`tier / kind / why / hitCount`、`sessionDigests`）与独立 `ephemeral.db`（含 $R(t)$ 衰减计算、检索命中强化与过期清理）；<br/>3. 升级 `memory` 工具与上下文压缩提取提示词支持 S/A/B/0 四档分流及无向量 FTS5 完整降级 | `cargo check --workspace --locked`、`cargo clippy` 与 `bun run typecheck` 通过；在临时副本验证本机自定义向量模型（如 Ollama / LM Studio）对话检索返回 `retrieval: "hybrid"`，无向量模型时正常分流并按 FTS5 召回 |
| **M2：`.memory/MEMORY.md` 双向同步与周期整理器**（已落地） | 1. 实现 `~/.coda/cd-<uuid>/.memory/MEMORY.md` 及 `shared/.memory/MEMORY.md` 的解析、生成、`WriteQueue` CAS 双向同步与内部路径保护；<br/>2. 实现 `MemoryConsolidator` 后台空闲调度、专用整理模型路由、跨会话 L0/L1 向量检索与 `procedure → SKILL.md` 自动沉淀；<br/>3. 实现删会话遗产归并后端（`removePreview` + 扩展 `remove`） | 临时副本实测：修改 `.memory/MEMORY.md` 与库内状态双向一致；手动与到期触发整理可合并同义项、产出符合契约的会话档案与 `SKILL.md`；删会话原子保留勾选的 S 级记忆进入全局共享层 |
| **M3：「设置 → 记忆」独立菜单与会话详情前端闭环**（已落地） | 1. 新增设置一级菜单「记忆」（配置调度 + 记忆库总览）并精简「个性化」面板，平滑迁移旧 `settings.personalization` 字段；<br/>2. 在 `botDetailBody.vue` 新增「记忆」Tab（档案查看编辑、星标切换、沉淀技能展示与立即整理）；<br/>3. 落地单弹窗 `botRemoveDialog.vue` 删除确认与遗产勾选；<br/>4. 同步重生成 `frontendApi.json` 并更新 `memoryAndContext.md`、`botMode.md`、`projectMap.md` | 前端类型检查与构建通过；桌面端实机副本走通设置配置、会话详情编辑星标、单弹窗删会话保留记忆及旧配置升级兼容 |
| **M4a：日常提取模型配置、压缩提取分流与降级**（已合入 `dev`） | 1. `crates/codaRuntime/src/memory/mod.rs` 的 `MemoryConfig` 与 `parseSettingsConfig` 新增 `extractorModel: Option<String>`（`settings.memory.extractorModelId`）；<br/>2. `memory/extraction.rs`：`applyExtraction` 增加 `ExtractionMode`（本阶段实现 `Current` 与 `Restricted`，即 §4.4.3 第 3、4 道），返回值改为 `ExtractionOutcome::{Applied(usize), Skipped(reason)}`；`prepareExtraction` 在 `Restricted` 下给 S 候选加只读标注；<br/>3. `packages/bot/src/memory.ts` 的 `buildMemoryExtraction` 增加 `restricted` 标志，同步 `PolicyInput::BuildMemoryExtraction`；<br/>4. `crates/codaRuntime/src/desktop/memory.rs` 的 `afterCompaction` 优先按 `extractorModelId` 绑定模型并以 `Restricted` 调用；留空、接力回合遇 `custom:`、主会话为 `custom:` 而提取模型在线时回退主会话模型并以 `Current` 调用；60 s 超时与 1200 Token 上限不变，`Skipped` 只记录；<br/>5. `routes/settings/mod.rs` 把 `("memory", "extractorModelId")` 加入远端连接不能新选 `custom:` 的字段清单（返回 `403`）；<br/>6. `routes/settings/memory.rs` 的 `status` 返回该字段，`apps/desktop/web/src/components/settings/panels/memory/config.vue` 新增「日常记忆提取模型」下拉项（默认留空，与周期整理模型独立，附 §6.1 提示） | `cargo check --workspace --locked`、`cargo clippy --locked` 与 `bun run typecheck` 通过；`applyExtraction` 实测核对（不新增测试模块）：`Restricted` 下 `explicit` 的 `add` / `update` 降为 `A`、指向 S 的 `update` / `invalidate` 被丢弃，租约失效与 `generation` 变化返回 `Skipped`；实测：配置后压缩提取走指定模型且不产生 S 级；留空或回退主会话模型时行为与现状一致；接力保存新选 `custom:` 返回 `403` |
| **M4b：旁路提取调度器 `SidecarExtractor`**（已合入 `dev`） | 1. `memory/store.rs` 新建 `extractionCursors` 表；`removeBotScopesOnly`（`DELETE /api/bot/remove`）在删除 `sessionDigests` 行的同一事务内删游标行，清空记忆库时整表清空，`MemoryConsolidator` 每次运行时清理会话文件已不存在的孤儿行（Harness 无删除会话路由，不在路由里清）；<br/>2. `memory/extraction.rs`：实现 `Sidecar` 模式（§4.4.3 第 5–7 道），`prepareExtraction` 接受切片文本并在候选中记录 `updatedAt`；<br/>3. `memory` 模块内新增面向真实密钥的判定（已知前缀、JWT、网址内嵌口令、按口令 / 强 / 弱三档键名的赋值语境 + 不含 `/` `.` 的高熵长 token，排除 UUID、日期、纯十六进制哈希与驼峰标识符），不复用 `approval/guard.rs` 的 `secretLike`；<br/>4. `buildMemoryExtraction` 增加 `slice` 标志（不新建 `buildTurnMemoryExtraction`）；<br/>5. 在 `desktop/` 回合结束处登记待提取回合，接入「空闲满 3 分钟或未提取回合数达 6」单一触发、同会话单飞、25 s 超时与 512 Token 上限、污点回合推过游标、锁外新颖度向量计算；切片过滤工具结果、占位行与 `codaGoalRound` 续跑轮；只有 `Applied` 推进游标；<br/>6. `GET /api/settings/memory/status` 与设置页展示最近一次失败或跳过原因；<br/>7. 同步更新 `docs/memoryAndContext.md`、`crates/codaRuntime/readme.md` 与 `frontendApi.json`（若路由字段有变） | `cargo check --workspace --locked`、`cargo clippy --locked` 与 `bun run typecheck` 通过；实测核对密钥判定（不新增测试模块）（`claude-sonnet-4-5-20250929`、带数字的路径、URL、UUID、日期分支名、提交 SHA 不拦；各已知前缀与 PEM 私钥头拦截）与游标推进（`Skipped` 不推进）；手工实测：① 连续 3 次“把这段翻译一下”后双库 `+0` 条；② “喜欢西瓜 → 也喜欢胡萝卜 → 戒糖不吃西瓜”完成合并与失效，检索不出旧条；③ 显式“记住…”同步写 S 级后旁路不双写；④ 旁路输出 `explicit` 的 `add` 与 `update` 均被降为 `A`；⑤ 旁路对 S 条目的 `update` / `invalidate` 被丢弃；⑥ 同账号接力回合配 `custom:` 提取模型时跳过且不发出在线请求；⑦ 留空 `extractorModelId` 时压缩提取行为与现状一致；⑧ 提取请求在途时改设置或切换工程占用，本批不落盘、游标不动，下次触发补提；⑨ `sessionGoal` 已落地时续跑提示不进切片 |

原草案的 M4c（按 `extractorModelId` 动态收紧主工具描述、旁路统计面板）已取消（维护者 2026-12-07 拍板）：工具描述不改（理由见 §6.3），可观测性只保留最近一次失败或跳过原因并并入 M4b；统计面板延后，需要时另行立项。

### 7.1 落地顺序与其他立项的交叉

- **跨立项落地状态（均已合入 `dev`）**：原规划的三批落地（第一批 M4a + RD1a、第二批 `subagentFork` F1 → `sessionGoal` G1、第三批 M4b + RD1b）现均已合入 `dev`。
- **`sessionGoal`**：续跑轮不装配 `OutputHost.extraction`，旁路不登记；M4b 切片已按 §4.4.2 第 5 条过滤 `codaGoalRound` 续跑轮。
- **`subagentFork`**：分叉子回合不装配 `OutputHost.extraction`，也不是主人交互回合，旁路无需额外处理。
- **对外 MCP**：M4 不新增模型工具，不涉及 `AGENTS.md`「工具化与 MCP」的会话内原语例外条文（§6.3）。
- **共用热文件**：`desktop/execution.rs` 与 `desktop/execution/output.rs`（G1 的续跑循环与 `codaGoalRound` 写入、M4b 的回合登记）、`desktop/memory.rs`、`memory/extraction.rs`、`routes/settings/mod.rs`、`packages/bot/src/memory.ts` 与 `PolicyInput`；每段合入前先同步最新 `dev`。

---

## 8. M4 评审意见处理记录（2026-12-07）

独立只读评审对照 dev `69df553b` 源码给出的结论为**需较大修改**：要解决的问题真实存在（主模型工具指引不要求主动记隐式信息，隐式提取只在压缩成功后跑一次，短会话从不压缩也就从不提取），但原 §4.4 有几处实现前提不成立、触发机制偏重。本次修订前已在立项分支（记忆相关源码与该提交一致）逐条复核了评审引用的文件、函数与行号，下表记录每条意见的处理方式；原草案中被取代的表述已从正文删除。

### 8.1 逐条处理

| # | 级别 | 评审意见 | 处理 | 正文落点 |
| --- | --- | --- | --- | --- |
| 1 | P1 | 提取路径上不存在「沿用 0.92 硬去重」，`applyExtraction` 的 `add` 无新颖度检查，「无向量走 FTS5 高重叠检测」也不存在 | 采纳。复核属实（`memory/tool.rs` 约 376–381 行，`extraction.rs` 直接调 `store::addWithMeta`）。改为 M4b **新增**：锁外算向量、加锁后比对 `≥ 0.92`；无向量时只写现行同作用域原文完全相同去重，删除 FTS5 高重叠表述 | `M-D11`、§4.4.2 第 6 条、§4.4.3 |
| 2 | P1 | 游标放 `sessionDigests` 粒度不对，Harness 同工作区多会话串位，Science 游标落库未写清 | 采纳。复核属实（`store.rs:313` `markDirtyForScope` 按作用域成行）。游标改为 `memory.db` 独立表 `extractionCursors`，以会话文件为键，写明删会话、删消息（游标失效即重置）、清库与孤儿行清理；Science 首期不启用旁路，不再需要其游标（Harness 删会话与删消息两处第二轮更正，见 §8.5） | `M-D12`、§3.3 第 3 项、§4.4.2 第 4 条 |
| 3 | P1 | 只禁「打 S 级」保护不住 S 级，`update` 也会升 S，候选含 S、`invalidate` 可作废 S | 采纳。复核属实（`applyExtraction` 的 `add` 与 `update` 都按 `explicit` + `why` 升 S）。旁路模式下 `add`、`update`（含临时转高熵）都降级，S 条目只读，指向 S 的 `update` / `invalidate` 丢弃 | `M-D10`、§4.4.1、§4.4.3 |
| 4 | P1 | 接力时「改走在线账号模型」是静默改路由；离线会话的原文切片更敏感 | 采纳。复核属实（`consolidate.rs:240` 对远端连接遇 `custom:` 返回 `403`）。改为只跳过；主会话为离线模型而提取模型在线时旁路跳过、压缩提取仍用主会话模型，并在设置页提示；设置保存补 `403` | `M-D13`、`M-D14`、§4.4.4、M4a |
| 5 | P2 | 写作「压缩前」，实际挂在 `CompactEvent::Saved` 之后；M4a 换模型后压缩提取是否降级 S 级，矩阵与 M4a 矛盾 | 采纳。复核属实（`output.rs:93–96`）。旁路不再挂压缩时机；矩阵单列「压缩提取」一栏。S 级语义经维护者拍板改为：按 `extractorModelId` 绑定时降级，留空或回退主会话模型时保持现行（见 §8.4 第 3 项） | §4.4 引言、§4.4.1、M4a |
| 6 | P2 | 成本估算偏乐观，45 s 防抖实际近乎每轮触发 | 采纳。触发改为空闲 N 分钟或攒满回合；按触发上限重估并注明「估算未实测」 | §4.4.4 |
| 7 | P2 | 并发丢更新：`generation` 防不住同条目被主模型并发修改 | 采纳并细化。复核发现高熵 `update` 本就写时复制（`updateWithMeta` 旧行写 `invalidAt` 与 `supersededBy`），主模型改过的旧 ID 会自然被跳过；真正需要防护的是原地修改路径（`archive.rs` 档案同步与界面编辑、`ephemeral::updateContent`）。旁路模式比对候选 `updatedAt`，不一致即丢弃 | §4.4.2 第 7 条 |
| 8 | P2 | 群聊、网页与工具输出会注入记忆，旁路读原文暴露面更大；Harness 污点回合待核实 | 采纳。工具结果一律不进切片；带污点（`approval` 回合状态 `tainted`）的回合不进旁路；群聊不启用（原草案「群聊低频写 `room:*`」与 `M-D1` 冲突，一并删除） | `M-D14`、§4.4.2 第 2、5 条，§4.4.4 |
| 9 | P2 | 超时与输出上限改为 25 s / 512 属新设定 | 采纳。写明由 60 s / `min(模型上限, 1200)` 改为 25 s / `min(模型上限, 512)`，仅旁路适用，压缩提取不变 | §4.4.2 第 8 条 |

### 8.2 收窄建议的处理

| 建议 | 处理 |
| --- | --- |
| M4a 可单独先做，补上「`custom:` 且非本机连接返回 `403`」 | 采纳。`403` 落在 `routes/settings/mod.rs` 现有字段清单（与 `embeddingModelId`、`consolidationModelId` 同列）；维护者已拍板 M4a 先于 M4b 单独合入 `dev` |
| 四种触发合并为一种，去掉「切会话」与「关窗口前收尾」 | 采纳（§4.4.2 第 3 条） |
| 不新建 `buildTurnMemoryExtraction`，复用 `buildMemoryExtraction` 与 `prepareExtraction`，加旁路模式标志 | 采纳（§4.4 引言、§4.4.3、M4b）；原 `prepareTurnExtraction` 同样不新建 |
| 砍掉「分支回滚取最近 4 轮」与「连续失败 3 次跳过整批」，只保留游标失效时重置到当前叶子 | 采纳；失败只记录原因不推进游标，切片上限保证重试不会无限增长（§4.4.2 第 4 条） |
| M4c 统计面板延后、只保留最近失败原因；动态收紧主工具描述必要性存疑 | 采纳。M4c 取消，最近失败或跳过原因并入 M4b，工具描述不改（§6.1、§6.3、§7） |
| 回归风险：降级标志不得改变压缩提取现有 S 级语义 | 写入 §4.4.1 回归红线与 M4b 验收第 ⑦ 项；维护者拍板后改为「`extractorModelId` 留空或回退主会话模型时不改现有 S 级语义」 |

### 8.3 引用复核补充

评审已确认准确的引用（`MemoryConfig.consolidationModel`、两段式锁校验 `generation` 与 `shown`、单批最多 5 条、B 级命中 ≥ 3 次晋升 `consolidate.rs:503`、`memoryAccess()` 与 `buildMemoryExtraction`、`redactSecrets`）复核无误。本次另发现并更正：

- `memoryAccess()` 位于 `packages/bot/src/index.ts`，`buildMemoryExtraction` 位于 `packages/bot/src/memory.ts`；
- `redactSecrets`（`approval/redact.rs`）只按 JSON 键名脱敏，不能识别自由文本里的密钥，原草案「经 `redactSecrets` 检测含凭据条目直接拦截」不成立（第一轮曾改为复用 `approval/guard.rs` 的 `secretLike`，第二轮复核后改为 M4b 专用密钥规则，见 §8.5）；
- Science 研讨走 `routes/science/chat.rs` 独立链路，不经 `OutputHost` 压缩提取，原草案「Science 按 `science:workspace` 启用旁路」缺少落点，首期改为不启用。

### 8.4 已拍板（维护者 2026-12-07）

1. **触发参数**：空闲 3 分钟 / 未提取回合数 6，首期固定，不开放设置项（`M-D12`、§4.4.2 第 3 条、§6.1）。
2. **离线会话与在线提取模型**：主会话用离线自定义模型而提取模型在线时，旁路默认跳过，不加放行开关（`M-D13`、§4.4.4）。
3. **压缩提取换模型后的 S 级语义**：配置 `extractorModelId` 后压缩提取也降级（不产 S、S 条目只读，即 `Restricted` 模式）；降级按实际绑定的模型判定，留空或回退主会话模型时保持现行语义（`M-D10`、`M-D13`、§4.4.1、§4.4.3、M4a）。
4. **污点回合的处理**：污点回合结束即把游标推过该回合，接受（§4.4.2 第 2 条）。
5. **游标载体**：`memory.db` 独立表 `extractionCursors`、以会话文件规范化路径为键，接受（§3.3、§4.4.2 第 4 条）。
6. **启用范围**：首期只做桌面 Coda Bot 与 Harness；Science 后续单议（`M-D14`、§4.4.4）。
7. **阶段与合入**：取消 M4c、统计面板延后；M4a 先于 M4b 单独合入 `dev`（§7、§7.1）。
8. **设计合入 `dev`**：本轮修订后设计即可按立项分支流程合入 `dev`（状态标注「规划中」）；已于 2026-12-07 合入（`d1f0fe94`）。

### 8.5 第二轮评审（源码复核，2026-12-07）处理记录

本轮对照 `origin/dev` 源码逐条复核后落笔，结论均成立，已写入正文；第一轮记录中被取代的表述在 §8.1–§8.3 原位注明。

| # | 评审结论 | 复核依据 | 处理 | 正文落点 |
| --- | --- | --- | --- | --- |
| 1 | 不得复用 `approval/guard.rs` 的 `secretLike` 作独立拦截器 | 属实：`tokenChar` 含 `_ - + / .`，`secretLike` 只判长度 ≥ 20、含字母与数字、不同字符 ≥ 10 种；外传闸门只用它为已读内容提取指纹，命中须同时出现在外传请求中 | 改为 M4b 在 `memory` 模块单独实现：已知前缀 + 不含 `/` `.` 的高熵长 token，排除 UUID、日期、纯十六进制哈希，阈值由实现定（落在 `memory/secret.rs`；按 `AGENTS.md` 不新增测试模块，误杀样例未写单测）；命中只丢弃该条 | `M-D14`、§4.4.3 第 7 道、M4b |
| 2 | 租约失效或 `generation` 变化会误推进游标 | 属实：`applyExtraction` 在存储实例不符、记忆关闭、`generation` 变化、写租约失效、库未打开时均返回 `Ok(0)`，与成功无变更不可区分；唯一调用方 `desktop/memory.rs` 忽略返回值 | 返回值改为 `ExtractionOutcome::{Applied(usize), Skipped(reason)}`，随 M4a 改签名，压缩提取调用方只记录；只有 `Applied` 推进游标 | `M-D12`、§4.4.1、§4.4.2 第 4 条、§4.4.3、M4a、M4b |
| 3 | Harness 无删除会话路由 | 属实：`management/mod.rs` 的 `/api/agent/*` 只有 `list / get / create / rename / archive / message / answer / canvasResult`，`archive` 只是标记；Bot 删除经 `store.rs` 的 `removeBotScopesOnly` 在同一事务内删 `sessionDigests` | 删去「删除 Harness 会话时删游标」；Bot 保留同事务删除；孤儿行由 `MemoryConsolidator` 每次运行时清理。另更正「删消息使游标失效」：`history/work/delete.rs` 只把消息改写为占位，游标不受影响，占位行不进切片 | §3.3、§4.4.2 第 4 条、M4b |
| 4 | 与 `sessionGoal` 交叉 | 属实：`sessionGoal` 立项设计规定续跑轮由宿主模板文本启动、经 `codaGoalRound` 标注、不装配 `OutputHost.extraction` | 切片过滤续跑提示与标注行，不占 2500 字预算；续跑轮助手正文一并不进切片（续跑轮由工具驱动、旁路不登记、拿不到其污点状态） | `M-D14`、§4.4.2 第 2、5 条、§7.1 |
| 5 | §8.4 八项拍板 | — | 逐项写入正文并改写 §8.4 | §8.4 及所列各节 |
| 6 | 跨立项落地顺序 | — | M4a 第一批、M4b 第三批（在 F1 → G1 之后）；对外 MCP 只在交叉处一句话说明 M4 不新增模型工具 | §6.3、§7、§7.1 |
