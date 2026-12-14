# Coda 架构优化与解耦实施方案

2026-12-13 · 已合入 dev，待实机验收 · 立项分支 `plan/runtimeDecoupling` · [Runtime 依赖索引与源码位置](./codaRuntimeDependencies.md)

下文统计保留解耦阶段的对照基线。原生 iOS 与单聊内核合入后，当前源码出现了新的跨模块互引。定位时先查[现有依赖边界](./codaRuntimeDependencies.md#当前依赖边界)。

**分支累计收益集中在会话列表、历史定位和工具列举。** [开发分支与计划分支对照](#开发分支与计划分支对照) 使用同步后的同一开发基线。第八批修复回合收尾、会话乱序和研讨保存问题，单批影响见[列表计算](#列表计算)和[本批性能对照](#本批性能对照)。启动与内存按各自的基线解读。

| 要做的决定 | 建议 | 验收依据 |
|---|---|---|
| 优先验收 | 宿主所有权和 Harness 导航可并行验证。双读优化单独收口 | 同进程重启没有旧任务回写，连续点项目不串会话，工具回执顺序不变 |
| 何时拆 crate | 先在 `codaRuntime` 内划清依赖。独立编译确有收益再搬出 | 候选模块不引用上层对象，已有两个独立使用者或明确构建收益 |
| 保留哪些设计 | 产品 feature、前端宿主注入、内嵌 codacli、C1–C4、项目租约和单一写队列 | 独立产品可编译，旧会话、插件、工程能直接使用 |
| 暂缓什么 | 大规模目录搬迁、通用事件总线、统一服务容器、整仓异步框架改造 | 每次变更能说清删掉了哪个反向依赖或哪个重复写入点 |

### 当前进度

[PR #110](https://github.com/ZASENJC/codabot/pull/110) 已通过 [51c10bcb](https://github.com/ZASENJC/codabot/commit/51c10bcb65114279d99f7184fcf3c358ff29aefd) 合入 `dev`。合入前修正了[归档圆桌追问](https://github.com/ZASENJC/codabot/commit/7693f2b7a9dae9615a06f603a527a7ff117c2a3c)、[初次载入时创建草稿](https://github.com/ZASENJC/codabot/commit/60ad25cb95e88ee6fd8edfef98d245d432b69d9c)、[列表失败后的单独打开](https://github.com/ZASENJC/codabot/commit/aba3ac47de7ba36ecc0c81ad481ce9a7278571e5)和[终端续接后会话号变化](https://github.com/ZASENJC/codabot/commit/972627caaa6e687e5ff352804b271e4d85528c64)。四项均已定向复审，下文的性能数据仍对应各自标明的提交。

| 项目 | 分支上的实现 | 仍需验收 |
|---|---|---|
| A1 | [6f2e7bd0](https://github.com/ZASENJC/codabot/commit/6f2e7bd0e5e6251a169b31af426900c8851c6f64) 将端口与切换回调改成实例级弱引用 | 两端重启、真实工具包端口与切换电脑 |
| A2 | [012704c3](https://github.com/ZASENJC/codabot/commit/012704c374991ea078c04458af57b10d0440dc14) 调用时短暂取得路由与准入守卫。无控制面构造与已停服明确区分 | 停服时的在途工具和待审工作区。后续再缩小调用接口 |
| A3 | [b2a4b00f](https://github.com/ZASENJC/codabot/commit/b2a4b00f818cecc56c88fa71ffd5b784dcf7aaaa) 分派器持有惰性群聊注册表，排空后释放，退出时永久关闭旧日志写者 | 群聊在途写入、强制超时、更新换包和 Android 重启 |
| B1 | [导航修正](https://github.com/ZASENJC/codabot/commit/80ebbc7ed7b636d8a5930ff3e058e97bdce90066) 与 [逻辑提取](https://github.com/ZASENJC/codabot/commit/5c8e9ff0acd2367eac181a724b2ef209b47fc63e) 分开提交。函数级重放中，第二次选择返回忙碌，第一项目标只选中一次 | 分屏、真实外部内核、未保存编辑和跨窗口导航 |
| D1 | 提前抽出 [请求类型](../crates/codaRuntime/src/request.rs)，消除群聊注册表迁入分派器后产生的直接双向引用，保留旧导出 | 本机、配对、接力与后台调用的设备矩阵 |
| A4 | [a37c6a97](https://github.com/ZASENJC/codabot/commit/a37c6a9742aeb846ffec39b124c8be6e67cf8cd6)、[582ff25d](https://github.com/ZASENJC/codabot/commit/582ff25d3f4ddcf4ce9582b806c0189d06f591ab)。每个宿主独立绑定媒体引擎。关准入后保留已受理的磁盘提交与批次回滚，三秒只提醒，继续等写入退出 | Android 同进程重启、真实大文件和长时间磁盘阻塞 |
| B2 | [1624c3f9](https://github.com/ZASENJC/codabot/commit/1624c3f920f2dda469de4e6726ff3765eadf8dfc)、[3e07eecd](https://github.com/ZASENJC/codabot/commit/3e07eecd7fed7133ff417120762c23a47c6642d8)。[会话投影](../packages/harness/src/useSessionProjection.ts)、[归档与删除](../packages/harness/src/useSessionActions.ts)、[三栏布局](../packages/harness/src/useHarnessColumns.ts)、[远端历史](../packages/harness/src/useRemoteHistory.ts)、[远端面板](../packages/harness/src/useRemotePanel.ts)、[终端选择](../packages/harness/src/useSessionTerminals.ts) 从页面移出 | 快捷键仍由页面绑定。分屏、窄屏和外部终端待实机验证 |
| B3 | [a75ab63d](https://github.com/ZASENJC/codabot/commit/a75ab63d462544cc8586ff6223cf31afbc62d431)。Agy 共用有界转录解析，Dsh 单批读取活动会话标题，拆出时间戳、附件和供应商设置 | 真实供应商断连、历史分页与进程退出。Hub 仍有连接和部分差异分派 |
| K2 | [a84c98a0](https://github.com/ZASENJC/codabot/commit/a84c98a03c3ce99044fa49dc4635bb7e75ebfb71)。五类保留名共用一份[静态快照](../packages/bot/data/builtinNames.json)。旧同名自定义工具可由主人卸载，保留名不构成发行或授权凭据 | 各独立产品的旧安装与更新，冲突名称需另取名 |
| K3、K4 | [031ecd14](https://github.com/ZASENJC/codabot/commit/031ecd142317d37d1138de585c0bcab025bc90ea)、[5fd475c2](https://github.com/ZASENJC/codabot/commit/5fd475c22ea0e000248ad37aab6f44bf5afbedab)。策略只定义传输类型，安装确认凭据由审批模块内部签发 | 第三方插件换版本与撤回授权 |
| D2、D5 | [51c4b702](https://github.com/ZASENJC/codabot/commit/51c4b70258b90f840127a1539a6ed3dd2bfba53e)、[171993cb](https://github.com/ZASENJC/codabot/commit/171993cb421c9c9603cf0e68444f2d03030f6a1a)。提取存储标识、产品启用状态和远控设备能力 | 历史目录、远控换屏与主机身份一致性 |
| D3、D4 | [b2246623](https://github.com/ZASENJC/codabot/commit/b224662346615fae4574ab2d466514aaa80764fd)、[ec0c9e72](https://github.com/ZASENJC/codabot/commit/ec0c9e72c50c0a12ab7aad31b9136471f1f4f3d8)。用量账本独立校验并排队写入。设置采用单一事务，节点菜单和配置同步清理 | 跨日实机计量、真实节点卸载及并发变更 |
| D6 | [6dc14794](https://github.com/ZASENJC/codabot/commit/6dc14794431c47b23aa8e23c7b27520db8dfa194)、[a1eeac70](https://github.com/ZASENJC/codabot/commit/a1eeac705e11ea8d8c1087cfff9f975ea40a579c)。记忆层负责索引与降级，模型层只提供受限绑定。页面和内部读取共享模型目录，不再反向挂载页面源码 | 自定义向量模型、账号切换、缓存与失租 |
| D7 | [f5a6ca07](https://github.com/ZASENJC/codabot/commit/f5a6ca077c15b8df0a83d6bbd2dcced48861a1c1)。安装器与管理路由共用[清单解析](../crates/codaRuntime/src/plugins/metadata.rs)，以前的两次配置树遍历合并为一次 | 对照已有第三方包的安装和更新 |

**K1 合流**　成对读取已随 [0.2.9 整合](./integration029.md) 进入 `dev`。`localDesktopPage` 由请求类型持有，普通构造和后台请求保持 false，仅由已验证的桌面入口按原条件赋值。此标志不赋予权限。

### 开发分支与计划分支对照

本节估计整个分支的累计变化。两端都包含同一批上游更新。开发分支固定为 [e2fa8ad4](https://github.com/ZASENJC/codabot/commit/e2fa8ad4d0da73ad84246df90167bbe670097945)，计划分支固定为 [5151b9bb](https://github.com/ZASENJC/codabot/commit/5151b9bb2141b07e115959433413946238f170ea)。下方[第八批单独对照](#本批性能对照) 比较的是相邻两批，不能把两个百分比相加。

| Runtime 源码 | dev | 计划分支 |
|---|---:|---:|
| Rust 文件 | 413 | 500 |
| 顶层模块 | 42 | 56 |
| 显式有向依赖 | 278 | 285 |
| 直接双向引用对 | 40 | 0 |
| 最大强连通分量的模块数 | 35 | 1 |
| 超过 200 行的函数 | 77 | 59 |
| 超过 400 行的函数 | 15 | 0 |
| 最长函数行数 | 1,333 | 375 |

**主流程变短，维护范围扩大。** 按[依赖索引](./codaRuntimeDependencies.md) 和下文语法树的口径统计。Runtime 的 Rust 源码净增 956 行。全分支 275 个 Rust、TypeScript 或 Vue 文件净增 1,489 行。顶层引用已没有跨模块循环，运行时仍需检查关闭、替换和延迟完成时的对象持有关系。

#### 累计性能实测

每格为中位数 / P95。P95 采用最近秩法，百分比按显示前的中位数计算。计时范围不同的行不能直接求和。

| 场景 | dev | 计划分支 | 中位数变化 | 每版次数 |
|---|---:|---:|---:|---:|
| 会话标题更新（ms） | 0.16540 / 0.27380 | 0.02340 / 0.03880 | -85.85% | 960 |
| 单行改名（ms） | 0.17350 / 0.25570 | 0.03140 / 0.05080 | -81.90% | 960 |
| 刷新后改名（ms） | 0.21975 / 0.35150 | 0.04620 / 0.09250 | -78.98% | 960 |
| 进程启动至宿主就绪（ms） | 141.38 / 154.63 | 139.88 / 151.10 | -1.06% | 30 |
| 首次工具列举（ms） | 73.41 / 83.08 | 70.24 / 78.16 | -4.33% | 30 |
| 就绪工作集（MiB） | 29.31 / 29.41 | 28.31 / 28.45 | -3.43% | 30 |
| 就绪私有内存（MiB） | 10.04 / 10.30 | 9.81 / 10.01 | -2.33% | 30 |
| 就绪前峰值工作集（MiB） | 30.12 / 30.23 | 28.66 / 28.76 | -4.83% | 30 |
| MCP 列举，空设置（ms） | 19.51 / 22.79 | 16.48 / 19.23 | -15.55% | 180 |
| MCP 列举，大设置（ms） | 22.90 / 26.69 | 18.40 / 22.76 | -19.65% | 180 |
| MCP 读取，空设置（ms） | 92.51 / 103.09 | 88.92 / 98.27 | -3.88% | 180 |
| MCP 读取，大设置（ms） | 99.56 / 114.25 | 93.25 / 108.42 | -6.34% | 180 |
| DSH 新会话定位（ms） | 100.72 / 112.94 | 16.82 / 18.94 | -83.30% | 48 |
| DSH 已命中路径（ms） | 9.17 / 10.71 | 9.30 / 12.22 | +1.40% | 180 |
| DSH 全部缺失（ms） | 171.39 / 188.57 | 4.79 / 5.66 | -97.21% | 60 |

- **启动与内存**　Windows x64、Rust 1.100.0、开发档关闭调试符号、应用版本 0.2.7，轮换顺序，每版启动 30 个独立新进程。起点为创建进程，终点为初始化临时目录、记忆库和宿主并列出第一份工具清单。两版关闭媒体生成插件，核对相同的 91 个工具和顺序。计划分支只在 16 对启动样本中更快，暂按持平解读。就绪工作集在 30 对中均较小。该关闭场景里，开发分支的插件和记忆库各保留一份强引用，计划分支的宿主、分派器、插件和记忆库均归零。这里没有测量完整桌面进程或 WebView。
- **历史和工具**　按[前一轮的采样方法](#性能对照) 交替执行 12 轮。新会话定位、全部缺失、两种设置下的 MCP 列举在 12 轮中均较快。DSH 缓存已命中时只有 5 轮较快。中位数增加 1.4%，P95 从 10.71 ms 升至 12.22 ms，仍需关注尾部延迟。
- **侧栏**　Bun 1.4.0 和 Vue 3.5.42，每次输入 1,000 条可见会话。取开发分支页面内的投影函数和计划分支的投影模块，使用相同的响应式行、空外部内核列表和本地列表响应。每版每轮预热 24 次、计时 80 次，共 12 轮，轮换顺序。仅计从收到宿主通知到同步读出左栏和标题的时间，核对行数、目标行及标题。刷新在计时前完成。三项在 12 轮中均较快，不含网络、页面绘制和模型响应。前端计时保留各场景的样本数和统计量，逐次结果未能写出。

**编译与链接**　两版同在独立工作树内，均使用 Windows x64、8 个构建任务、开发档无调试符号并启用增量编译。预热第三方依赖，按[原命令](#性能对照) 构建独立 Harness 桌面版。切换这两个版本时插件宿主可能被重新编译，因此每次均先清理 `coda-plugin-host`、`coda-runtime`、`coda-harness` 和 `coda-desktop`，检查日志只重建这四个包。工作树切换和清理不计时。下文的第八批对照只重建三个包，两组不能直接相减。

| 轮次 | 先构建 | dev（秒） | 计划分支（秒） |
|---|---|---:|---:|
| 1 | 计划分支 | 154.52 | 129.87 |
| 2 | dev | 163.98 | 148.39 |
| 3 | 计划分支 | 链接失败，退出码 1102 | 139.81 |

第 3 轮开发分支的 `link.exe` 失败后停止，第 4 轮未跑。原计划四轮，只有前两轮可配对。仅统计两对完整样本，开发分支中位数为 159.25 秒，计划分支为 139.13 秒，减少 12.6%。样本太少，不能认定编译会稳定提速。这里未测首次下载依赖、完整打包或单文件修改。

### 第八批同步开发分支

[同步提交 e819ec24](https://github.com/ZASENJC/codabot/commit/e819ec242c61613cd4620904d341218723b585cd) 将 [dev 的 e2fa8ad4](https://github.com/ZASENJC/codabot/commit/e2fa8ad4d0da73ad84246df90167bbe670097945) 合入立项分支，保留两边提交历史。此处记录同步后的状态。下方的函数对照和性能数据保留同步前的固定版本，未把开发分支的 18 笔提交算入本批优化收益。

- ACP 复用已有的回合开始广播返回请求 ID。只有同一请求、同一会话的开始事件可以确认一次超时发送已被接受。左栏保留刷新接手、关闭失效与重开的处理。
- 研讨按块保存顺序、工具轨道和时间。合并后的存储层在同一处核对 16 MiB 上限和文件版本。冲突或超限保留旧文件并发送 `SESSION_SAVE_FAILED`。通用回合错误仍在 [turnError.rs](../crates/codaRuntime/src/turnError.rs) 映射。
- 按原口径复扫 500 个 Runtime Rust 文件和 6,946 个函数，最长 375 行，仍有 59 个超过 200 行。三个核心对象的字段和固有函数数量未变。[历史消息](../crates/codaRuntime/src/history/work/messages.rs) 复用[实时工具轨迹分类](../crates/codaRuntime/src/events/lane.rs)，顶层显式依赖增至 285 条，未检出循环。
- 合并适配分项首审各一次，未发现阻断问题。Windows 工作区及独立产品检查、Clippy、Harness、Science、共享契约与桌面 Web 类型检查通过，工作区仍排除仅适用 Linux 的 `coda-harness-agent`。本地复核 42 项 ACP 时序、24 组多字节轨迹和 48 组无效布局回退。超限时旧文件逐字节不变。重跑清单、MCP 调用、临时会话和宿主释放，结果与同步前一致。

### 第八批　处理乱序回执和失败收尾，拆开长流程

本批从 [cee913f7](https://github.com/ZASENJC/codabot/commit/cee913f7364a9159ae63c7a09bce845a724da092) 开始，Rust 代码截至 [0e6ec747](https://github.com/ZASENJC/codabot/commit/0e6ec7475317e05632df6068b22ff70351f2e02d)，Harness 列表优化截至 [ade91751](https://github.com/ZASENJC/codabot/commit/ade91751258a2d2a800fb3c7f84c74944585a072)。以下按问题和入口列出 14 笔代码提交。合计改动 51 个 Rust、TypeScript 或 Vue 文件，新增 9,629 行、删除 9,680 行。

| 用户会遇到的情况 | 处理方式 | 回退位置 |
|---|---|---|
| 普通回合收尾失败，委派仍持有父执行 | [父执行引用](../crates/codaRuntime/src/desktop/children.rs) 在普通回合中采用弱引用，仅在调用时取得强引用。最后一个调用完成后即可释放。独立 MCP 与 A2A 团队保留自己的执行上下文 | [384a68ba](https://github.com/ZASENJC/codabot/commit/384a68ba68ee84ff3fa36cf60326109f2b4f33a1) |
| 宿主旧快照把侧栏新增、删除或改名覆盖掉 | [列表投影](../packages/harness/src/useSessionProjection.ts) 只应用宿主相对上次发布的变动。宿主与侧栏共用历史读取和改名的成功顺序。等长列表只复制变化行，宿主可继续原地修改自己的行 | [8d55db18](https://github.com/ZASENJC/codabot/commit/8d55db18122f404ccd0a48634075b59104a35eca)、[ade91751](https://github.com/ZASENJC/codabot/commit/ade91751258a2d2a800fb3c7f84c74944585a072) |
| ACP 展开被刷新替代后一直加载，已关闭的会话被迟到的列表重新显示 | [ACP 会话状态](../packages/harness/src/acp/acpSession.ts) 由当前请求接管展开范围与结束状态。关闭撤销旧列表项、详情和排队补载，之后主动重开仍生效 | [c98447d8](https://github.com/ZASENJC/codabot/commit/c98447d8111365797229c1408ee2ae57c43b0268) |
| 研讨结束时覆盖更新的标题、消息或归档状态，保存失败却显示成功 | [会话保存](../crates/codaRuntime/src/routes/science/sessions.rs) 按原始文件版本提交。冲突时只向原消息前缀仍完整、未归档的现存会话接续一次。迁移和追问按 ID 合并，损坏的旧文件返回错误。保存失败发出流式错误 | [1823caf1](https://github.com/ZASENJC/codabot/commit/1823caf1a56061e2a9ba1db93311ff61f1c7557a) |

**实现边界**　研讨的圆桌记录和统一历史仍分别写入，第二份失败时第一份可能已经落盘。见[研讨存储说明](./scienceDesign.md)。普通回合、群成员和临时会话在[工具目录](../crates/codaRuntime/src/desktop/catalog.rs) 共用宿主目录、插件和文档查询，`CatalogInput` 顶层字段从 26 个减到 20 个。群成员沿用房间固定的 Bot 根，临时预览不生成运行目标，创建流程负责停服清理。该项对应 [0e6ec747](https://github.com/ZASENJC/codabot/commit/0e6ec7475317e05632df6068b22ff70351f2e02d)。

#### 长函数与模块边界

用 Rust 语法树统计 `crates/codaRuntime/src` 中的函数、实现方法和带默认实现的 trait 方法。排除 `lib.rs`，未展开宏。行数从 `fn` 所在行算到对应结束花括号，包含注释和空行。

| 入口 | 函数 | 批前行数 | 批后行数 | 拆分提交 |
|---|---|---:|---:|---|
| [QQ 工具分派](../crates/codaRuntime/src/builtinTools/qqOfficial.rs) | `execute` | 1,328 | 35 | [37909dc7](https://github.com/ZASENJC/codabot/commit/37909dc7dafb6272e3ff61391d1511132a346a1d) |
| [B 站工具分派](../crates/codaRuntime/src/builtinTools/biliEyes.rs) | `executeToolCall` | 1,019 | 48 | [c013514a](https://github.com/ZASENJC/codabot/commit/c013514a209859c6a73f8c65fab6526a1005175f) |
| [远控进程事件](../crates/codaRuntime/src/remoteDesktop/manager/messages.rs) | `handleWorkerMessage` | 695 | 125 | [fb114197](https://github.com/ZASENJC/codabot/commit/fb1141976b0fdaf5aa021e997d488252a3a45457) |
| [科研圆桌启动](../crates/codaRuntime/src/routes/science/roundtable.rs) | `start` | 630 | 102 | [a89b8991](https://github.com/ZASENJC/codabot/commit/a89b89912dfb6d6417cdfc12497c34b6daebdb88) |
| [科研单模型流](../crates/codaRuntime/src/routes/science/chat.rs) | `stream` | 595 | 59 | [a89b8991](https://github.com/ZASENJC/codabot/commit/a89b89912dfb6d6417cdfc12497c34b6daebdb88) |
| [QQ 单次连接](../crates/codaRuntime/src/plugins/background/qqOfficial/gateway.rs) | `runOneGatewaySession` | 580 | 108 | [7253f21f](https://github.com/ZASENJC/codabot/commit/7253f21fa348873c929bc4329ed29539b54ec988) |
| [桌面操作路由](../crates/codaRuntime/src/routes/desktop.rs) | `handle` | 546 | 106 | [1da8a6a3](https://github.com/ZASENJC/codabot/commit/1da8a6a36fd3d72fb36e75086da709337e08e8a8) |
| [远控会话申请](../crates/codaRuntime/src/remoteDesktop/manager/admission.rs) | `createSession` | 450 | 102 | [fb114197](https://github.com/ZASENJC/codabot/commit/fb1141976b0fdaf5aa021e997d488252a3a45457) |
| [远控确认](../crates/codaRuntime/src/remoteDesktop/manager/confirmation.rs) | `hostConfirm` | 429 | 75 | [fb114197](https://github.com/ZASENJC/codabot/commit/fb1141976b0fdaf5aa021e997d488252a3a45457) |
| [本地媒体任务](../crates/codaRuntime/src/media/tasks/execution.rs) | `runLocalTask` | 426 | 34 | [e900aa4c](https://github.com/ZASENJC/codabot/commit/e900aa4cfda1417abacb8886f57f8fc1913e8c7e) |
| [工具与技能构建](../crates/codaRuntime/src/plugins/services/builder.rs) | `buildAction` | 402 | 58 | [acf8b2ea](https://github.com/ZASENJC/codabot/commit/acf8b2eade12738e3d0bdbc053292776861c4b88) |

Runtime 的 Rust 源码净减 264 行。原先 11 个超过 400 行的函数已拆开，最长函数由 1,328 行降到 375 行。超过 200 行的函数从 70 个降至 59 个。拆分也增加了导航成本，文件从 477 个增加到 498 个，函数从 6,761 个增加到 6,938 个。[依赖索引](./codaRuntimeDependencies.md) 的 56 个顶层模块和 284 条显式依赖不变，未检出静态循环。仍需重点关注 [QQ 消息回合](../crates/codaRuntime/src/plugins/background/qqOfficial.rs)、[设置校验](../crates/codaRuntime/src/routes/settings/validate.rs) 和[资讯快照](../crates/codaRuntime/src/routes/news/pulse.rs)。

**三个核心对象仍承担多项职责。** 在 `desktop`、`routes`、`acp` 各自的源码目录内，用语法树分别统计结构体字段和固有实现中的函数。后者含关联函数与私有方法，排除 trait 实现，未按平台和特性去重。拆分函数也会改变方法数量，需结合职责判断。

| 对象 | 治理前 `0888f355` 字段 / 函数 | 批前字段 / 函数 | 批后字段 / 函数 | 当前边界 |
|---|---:|---:|---:|---|
| [DesktopHost](../crates/codaRuntime/src/desktop/mod.rs) | 26 / 83 | 27 / 93 | 27 / 89 | 工具目录统一装配后，宿主删去四个方法。执行、页面和工具资源仍有共享入口 |
| [Control](../crates/codaRuntime/src/routes/mod.rs) | 52 / 49 | 46 / 43 | 46 / 43 | 本批拆开桌面操作分派，控制对象仍负责多个产品的路由与准入 |
| [AcpHub](../crates/codaHarness/src/acp/hub.rs) | 24 / 83 | 24 / 90 | 24 / 90 | 本批改善的是前端会话状态。后端仍集中管理连接、会话和部分供应商差异 |

后续应优先减少跨模块调用需要的资源范围。新增工具按需传入本次所需的目录和操作接口。调整供应商接入时，把供应商差异留在对应适配器。继续用失败、取消和重开场景验证边界。

#### 列表计算

**在 1,000 条会话中改一行，前端需要新复制的会话行从 1,000 条减至 1 条。** 会话增删仍取完整快照。下表按桌面宿主的实际传参方式传递响应式行，每格为中位数 / P95，单位为毫秒。

| 场景 | 批前 `cee913f7` | 整表复制 `0e6ec747` | 按行复制 `ade91751` | 批前至最终中位数变化 |
|---|---:|---:|---:|---:|
| 只更新当前标题 | 0.0330 / 0.0594 | 0.0300 / 0.0455 | 0.0256 / 0.0420 | -22.4% |
| 改名一行 | 0.0524 / 0.0802 | 0.0569 / 0.0996 | 0.0319 / 0.0557 | -39.1% |
| 独立刷新后改名一行 | 0.1277 / 0.2342 | 0.0734 / 0.1342 | 0.0490 / 0.0971 | -61.7% |

Bun 1.4.0、Vue 3.5.42，每个版本各用 1,000 条会话。轮换三版的六种顺序，共 12 轮，每轮预热 24 次、计时 80 次，每场景每版 960 次。计时从收到宿主通知开始，到同步读出列表和标题为止。独立刷新在计时前完成。列表示例不接外部内核，未计入网络、宿主深度监听和界面绘制。最终版相对批前在三种场景的 12 轮中位数均较低。最初整表复制版的普通改名有回退，改为复用独立副本后消除。

#### 本批性能对照

原生部分比较 [cee913f7](https://github.com/ZASENJC/codabot/commit/cee913f7364a9159ae63c7a09bce845a724da092) 与 [0e6ec747](https://github.com/ZASENJC/codabot/commit/0e6ec7475317e05632df6068b22ff70351f2e02d)，之后的 [ade91751](https://github.com/ZASENJC/codabot/commit/ade91751258a2d2a800fb3c7f84c74944585a072) 只改 Harness 前端和说明。每格为中位数 / P95，单位见左栏。P95 用最近秩法，百分比按未取整的中位数计算。

| 场景 | 批前 | 批后 | 中位数变化 | 每版次数 |
|---|---:|---:|---:|---:|
| 进程启动至宿主就绪（ms） | 140.12 / 157.96 | 138.44 / 151.08 | -1.20% | 30 |
| 首次工具列举（ms） | 69.20 / 82.15 | 69.66 / 77.62 | +0.66% | 30 |
| 就绪工作集（MiB） | 28.19 / 28.26 | 28.41 / 28.73 | +0.76% | 30 |
| 就绪私有内存（MiB） | 9.79 / 9.93 | 9.80 / 10.06 | +0.14% | 30 |
| 就绪前峰值工作集（MiB） | 28.51 / 28.62 | 28.74 / 28.82 | +0.81% | 30 |
| MCP 列举，空设置（ms） | 16.56 / 19.78 | 16.53 / 19.32 | -0.19% | 180 |
| MCP 列举，大设置（ms） | 18.33 / 22.31 | 18.35 / 20.76 | +0.15% | 180 |
| MCP 读取，空设置（ms） | 89.71 / 99.48 | 89.31 / 97.36 | -0.45% | 180 |
| MCP 读取，大设置（ms） | 92.88 / 102.59 | 93.11 / 101.70 | +0.25% | 180 |
| DSH 新会话定位（ms） | 17.16 / 21.14 | 16.50 / 19.92 | -3.87% | 48 |
| DSH 已命中路径（ms） | 9.43 / 12.11 | 9.37 / 11.42 | -0.62% | 180 |
| DSH 全部缺失（ms） | 4.60 / 6.10 | 4.59 / 6.17 | -0.09% | 60 |

**就绪工作集略增，启动和 MCP 延迟没有稳定的大幅改善。** 30 对样本中，批后就绪工作集和就绪前峰值都更高。私有内存中位数增加约 0.014 MiB。启动在 19 对样本中较快，首次列举在 15 对中较快。MCP 四种操作的中位数变化均小于 0.5%。DSH 定位代码这一批没有改动，保留结果作为对照。

两版使用同一台 Windows x64 机器、Rust 1.100.0、关闭调试符号的开发构建和相同锁文件。每版预热后交替执行，启动采样分别用 30 个新进程，按[上一批计时范围](#性能对照) 初始化临时目录、记忆库和原生宿主，以出现第一份清单为就绪。两版均关闭媒体生成插件，核对相同的 91 个工具和顺序。每次退出后宿主、分派器、插件和记忆库的强引用计数均归零。上述内存只测原生进程，未测 WebView、完整桌面或模型首字。

MCP 和 DSH 各 12 轮，轮换版本顺序。每轮用 2 字节、72,000 字节两种设置，预热后各列举和读取 15 次。DSH 每批从 32 个工程、128 个候选中选取 10 条，每轮测 4 批新会话、15 次已定位查询和 5 次全部缺失。

**独立 Harness 桌面编译与链接**　同一工作树先预热第三方依赖，每次仅清理并重建 `coda-runtime`、`coda-harness` 和 `coda-desktop` 三个包。8 个构建任务，开发档关闭调试符号并开启增量编译。按上一批的离线锁定命令执行，计时不含清理和切换。四对样本交替先后顺序。

| 版本 | 第 1 对（秒） | 第 2 对（秒） | 第 3 对（秒） | 第 4 对（秒） | 中位数（秒） | 范围（秒） |
|---|---:|---:|---:|---:|---:|---:|
| 批前 | 131.22 | 154.43 | 139.22 | 130.54 | 135.22 | 130.54–154.43 |
| 批后 | 125.65 | 130.94 | 129.86 | 126.43 | 128.15 | 125.65–130.94 |

第 1、3 对先测批后，第 2、4 对先测批前。4 对样本中批后构建均较快，中位数降低 5.2%。每版仅 4 个样本，两版范围有重叠，不足以认定日常编译会稳定提速。这里未测全产品打包、Web 构建或单文件修改后的增量构建。

#### 本批验证范围

- Windows 工作区检查排除仅适用 Linux 的 `coda-harness-agent`。Runtime 默认、最小、仅 Bot 和科研配置，以及独立 Harness、Work、Science 桌面配置均通过检查。Clippy 完成，Runtime 仍有 13 条警告。Harness 和桌面 Web 类型检查通过。前端 API 清单 525 条，工作区工具 35 项、路由 63 条。
- 256 组隔离引用关系对照验证普通回合释放与独立团队存活。9 组工具清单规范化 JSON 对象键序后逐字段一致，56 组本地 MCP 调用和 16 组临时会话创建与批前一致。31 个隔离宿主完成释放，24 次创建期间停服均返回 409 并清理私有目录。
- 侧栏乱序重放 166 项，定向验证 47 项。按行复制另与整表复制版对照 1,152 个状态点。三种 ACP 供应商共 99 项重放和 57 项停流定向验证。圆桌流对照 192 批、6,387 个有序事件和 384 份中断快照。临时目录覆盖同 ID 创建、并行追加、前缀冲突、归档、删除、旧格式迁移和错误回传。
- QQ 工具、网关、B 站、媒体和构建动作使用隔离输入与本地替代的外部响应。桌面操作和远控核对分支及事件顺序，未控制真实设备。未联调外部账号、供应商 CLI、真实科研推理或付费生成。其他平台和 GUI 仍待实机验收。
- 各代码项首审一次。Harness 和科研保存各针对两项阻断问题复审一次，分别修正初次列表与跨入口改名竞态、已迁移轮次重复和无效旧文件被当作缺失。其余非阻断意见在修正后自查，包括 ACP 停流、科研类型兼容和临时会话停服清理。文档自行校验。

### 第七批　会话一致性、回合拆分和实测

本轮从 [0ccacf13](https://github.com/ZASENJC/codabot/commit/0ccacf13440979615531f6a3ad9467ec8bdc3c38) 到 [c53c93e8](https://github.com/ZASENJC/codabot/commit/c53c93e8240374cf19250cf2c9b925f44869f90b)。下表的行数按函数签名至同缩进结束括号计，包含注释和空行。改动涉及 46 份 Rust 或 TypeScript 源文件，新增 3,471 行、删除 3,247 行，净增 224 行。拆分后仍需维护新增模块。

| 入口 | 本轮前 | 本轮后 | 新的职责边界 |
|---|---:|---:|---|
| `Execution::driveWith` | 470 | 54 | [主循环](../crates/codaRuntime/src/desktop/execution.rs) 管理登记、启动、事件和收尾。[准备阶段](../crates/codaRuntime/src/desktop/execution/preparation.rs) 的 `openTurn` 仍有 234 行，主要用于装配工具目录和驱动。 |
| `DesktopHost::resources` | 266 | 72 | [入口和记忆](../crates/codaRuntime/src/desktop/resources.rs) 复用本次会话视图和设置。[活动执行表](../crates/codaRuntime/src/desktop/runs.rs) 按登记身份回收，旧任务退出不能删除后继任务。 |
| `ControlRoutes::serve` | 180 | 63 | [路由](../crates/codaRuntime/src/routes/mod.rs) 分开准入、专用返回与 JSON 分派。外部内核与工具包自行管理实例，`Control` 字段由 52 个减至 46 个。 |
| `McpCatalog::assembleListing` | 130 | 77 | [筛选后的注册项](../crates/codaRuntime/src/registry/mcpSource.rs) 同时服务列举与执行。单次调用只生成命中项的参数结构，等待执行前释放无关插件。 |
| `AcpHub::listSessions` | 132 | 26 | [列表查询](../crates/codaHarness/src/acp/dshLog.rs) 按批次定位，按输入位置保序，未命中不写入负缓存。 |
| `AcpHub::handleSessionUpdate` | 315 | 48 | [单会话投影](../crates/codaHarness/src/acp/hub/session.rs) 处理消息和配置。[Hub](../crates/codaHarness/src/acp/hub.rs) 校验接收连接并排序广播。 |
| `AcpHub::promptSession` | 233 | 100 | 同一轮追加输入共享回合标识，旧回执不能结算重开后的同名会话。 |

`DesktopHost` 和 `AcpHub` 的字段数分别保持在 27 和 24。ACP 主文件从 4,856 行减至 4,023 行，同时增加了 822 行的单会话模块。为了在载入前绑定接收连接，并在回复时核实其身份，`loadSessionOnConn` 从 168 行增至 201 行。Runtime 的 56 个顶层模块间仍是原有 284 条显式引用，未形成环。详见[依赖索引](./codaRuntimeDependencies.md)。

**关键行为**

- [Harness 历史列表](../packages/harness/src/useSessionProjection.ts) 按项目实例和成功的编辑顺序处理异步结果。旧列表只补齐没有冲突的进度，不能恢复已删行。下一次正常刷新允许剪枝后计数降低。标题和运行状态变化可复用原投影。
- 回合装配、文件策略和工具执行前审查各自复用一次读取的设置。在新的授权、展开或执行时重新核对。打开文档的路径只去重一次，临时会话仍比较工具名称、说明和参数。
- 普通回合独占的历史视图可复用，目标续跑允许并发写入，每次重新加锁后重新核对。模型或推理参数写入后验证新叶。统计事件直接[汇总选中分支](../crates/codaRuntime/src/history/work/mod.rs)，无需生成所有消息。仓内未再使用的 `WorkHistory::loadedToolGroups` 已移除，工具组统一由 `tools::loadedToolGroups` 解析。

#### 性能对照

在同一台 Windows x64 机器比较三个固定版本。**治理前**采用分支对应的 dev 提交 [0888f355](https://github.com/ZASENJC/codabot/commit/0888f3552fcdc4c3df57eafd5c5ed92e8cce9244)。**本轮前**为第六批末尾的 [0ccacf13](https://github.com/ZASENJC/codabot/commit/0ccacf13440979615531f6a3ad9467ec8bdc3c38)。**本轮后**为 [c53c93e8](https://github.com/ZASENJC/codabot/commit/c53c93e8240374cf19250cf2c9b925f44869f90b)。变化率按本轮前后未经四舍五入的中位数计算。表中每格为中位数 / P95，数值越低越好。P95 采用最近秩法，样本数为每个版本的样本数。

| 场景 | 治理前 | 本轮前 | 本轮后 | 中位数变化 | 次数 |
|---|---:|---:|---:|---:|---:|
| 启动至原生宿主就绪（ms） | 136.14 / 172.97 | 136.00 / 144.98 | 134.98 / 140.60 | -0.7% | 30 |
| 首次工具列举（ms） | 71.13 / 74.14 | 71.63 / 74.36 | 68.29 / 72.03 | -4.7% | 30 |
| 就绪工作集（MiB） | 29.27 / 29.48 | 28.23 / 28.35 | 28.18 / 28.29 | -0.2% | 30 |
| 就绪私有内存（MiB） | 10.17 / 10.39 | 9.90 / 10.20 | 9.81 / 9.91 | -1.0% | 30 |
| 就绪前峰值工作集（MiB） | 30.07 / 30.23 | 29.05 / 29.23 | 28.48 / 28.61 | -2.0% | 30 |
| DSH 首次定位（ms） | 101.65 / 108.76 | 103.61 / 112.62 | 16.44 / 18.79 | -84.1% | 48 |
| DSH 已命中路径（ms） | 9.37 / 10.56 | 9.40 / 11.47 | 9.22 / 11.90 | -2.0% | 180 |
| DSH 全部缺失（ms） | 173.22 / 183.15 | 171.71 / 181.91 | 4.80 / 5.79 | -97.2% | 60 |
| MCP 列举，空设置（ms） | 19.60 / 21.49 | 19.33 / 21.04 | 16.55 / 17.70 | -14.4% | 180 |
| MCP 列举，大设置（ms） | 23.03 / 24.59 | 23.06 / 24.91 | 18.29 / 20.02 | -20.7% | 180 |
| MCP 读取，空设置（ms） | 94.24 / 99.38 | 97.25 / 103.07 | 89.85 / 95.51 | -7.6% | 180 |
| MCP 读取，大设置（ms） | 100.49 / 107.22 | 105.06 / 111.11 | 93.23 / 97.63 | -11.3% | 180 |
| 分支统计，20 条消息（ms） | 未测 | 0.501 / 0.631 | 0.044 / 0.048 | -91.3% | 300 |
| 分支统计，1,000 条消息（ms） | 未测 | 24.519 / 26.125 | 1.825 / 2.142 | -92.6% | 300 |

**如何解读**　最明显的改善发生在批量找日志与历史统计。12 轮中，新 ID 查询、缺失查询和四种 MCP 列举或读取场景的轮内中位数均低于本轮前。已命中路径只在 7 轮中更快，合并样本的 P95 从 11.47 ms 增至 11.90 ms。该路径暂按持平看待。原生宿主启动和就绪工作集的变化很小。没有测量 WebView 可交互时间、完整 GUI 内存或真实模型首字延迟。

**编译与链接**　Windows x64、Rust 1.100.0、8 个构建任务。第三方依赖已预热，开发档关闭调试符号、启用增量编译。每次仅清理 `coda-runtime`、`coda-harness` 和 `coda-desktop`，计时执行 `cargo build --locked --offline -p coda-desktop --bin coda-desktop --no-default-features --features product-harness`。每版 3 次成功样本，中位数与范围分别为治理前 152.75 秒（151.85–161.29）、本轮前 129.37 秒（129.06–129.65）、本轮后 128.17 秒（128.17–135.13）。本轮中位数减少 0.9%。各版在不同时间段测量，样本有限，不能据此认定编译提速。dev 额外重建第四个包的预热样本未入表。交替复核时，旧版本一次额外构建在链接阶段返回 1318，未计入耗时。该项只覆盖独立 Harness 桌面构建。

**计时范围**

- 运行时使用 Windows 开发构建、关闭调试符号。三个版本各预热一次，之后轮换六种执行顺序。启动采样使用独立新进程和临时数据目录，从创建进程到初始化宿主、打开记忆库并列出首份工具清单。为对齐功能集，三版都关闭媒体生成插件，核对相同的 91 个工具名和顺序。该时段包含临时设置与工作区的初始化。内存为就绪时刻的单进程计数。在这个关闭场景中，治理前的插件和记忆库各剩一份强引用。本轮前和本轮后，宿主、分派器、插件和记忆库的强引用计数都归零。这项改善已在前六批实现。
- MCP 与 DSH 分 12 轮执行，每轮使用新进程。MCP 先预热，再各列举和读取本地小文件 15 次，设置分别为 2 字节和 72,000 字节。DSH 每次从 32 个工程、128 个候选里取前 10 条并核对标题、顺序和分页。每轮用 4 批新 ID、15 次已定位查询、5 次全部缺失查询。文件创建不计时。首次定位指本进程没有该 ID 的路径缓存，系统文件缓存仍可能命中。
- 第一版 [50af3f03](https://github.com/ZASENJC/codabot/commit/50af3f032e5d3ae71a3eea611a25aa6b6c50ad65) 的缓存命中中位数从 9.16 ms 升至 9.39 ms，12 轮中有 10 轮变慢。改为按目录隔离缓存、按位置回填后，重新运行三版本整组测量，主表只使用这次完整复测。独立三版本合并回放因离线依赖版本冲突未运行，当前测量没有覆盖真实 CLI 活跃会话合并。
- 分支统计使用事先建立索引的相同历史，核对选中叶、空分支、模型选择和旁支统计。前后版本交替 10 轮，每轮预热 4 次、计时 30 次。不含读盘、消息绘制或推理。
- 前端在 Bun 1.4.0、Vue 3.5.42 中以 1,000 条会话交替测 12 轮，每版每场景 960 次。只更新标题时，同步计算列表的中位数 / P95 从 0.3035 / 0.5003 ms 降到 0.0242 / 0.0421 ms。改名一行时从 0.3422 / 0.5484 ms 降到 0.0427 / 0.0726 ms。统计范围是收到状态变化到读出显示列表，未计网络与渲染。

#### 验证与回退

- Windows 工作区按现有规范排除 Linux 远端助手。默认、最小、仅 Bot 和独立 Harness、Work、Science 编译检查通过。Runtime、Harness 和桌面 Clippy 完成，Runtime 仍有 16 条已有警告。Harness 的 Vue 类型检查使用现有依赖。临时工作树的冻结安装无法完成依赖链接。默认 Bot 桌面链接缺少 `delayimp.lib`，未计入构建对照。清单核对覆盖 525 条接口、35 个协作工具及其 63 条路由。
- [50af3f03](https://github.com/ZASENJC/codabot/commit/50af3f032e5d3ae71a3eea611a25aa6b6c50ad65) 的 56 组 MCP 调用与 16 组临时会话结果均与本轮起点一致。路径按临时根归一化。9 组工具清单仅规范化 JSON 对象键序后逐字段一致，31 个隔离宿主按预期释放。216 组历史对照覆盖模型切换、推理档、组恢复、统计、上下文更新与续跑期间插入记录。
- 前端完成 65 项乱序重放。隔离运行真实的状态投影和登记代码，使用进程内连接标记，覆盖 300 次开始与断连竞争、128 组同名连接替换和 128 组活动登记替换。真实供应商流、外部账号、跨设备中断、实际渲染及非 Windows 平台仍待验收。
- Harness 和 ACP 各首审一次、定向复审一次。三项阻断问题已修复，分别为首轮消息数丢失、断连早于开始广播、旧连接的增量覆盖新会话。其余代码分项首审一次。未选中插件的持有时间、重复遍历分支、重复的工具组读取和迟到缓存写入已修复并自查。
- 控制路由与内核装配分别见 [c9cb597c](https://github.com/ZASENJC/codabot/commit/c9cb597c30fce64c4fecfd20a1e39e6c074bf10c)、[90fd643a](https://github.com/ZASENJC/codabot/commit/90fd643aed3f19f4e604be52f9f8e1d23117915a)。桌面资源与文件策略分别见 [63b6de1f](https://github.com/ZASENJC/codabot/commit/63b6de1f100954ebe50b71631c7f0c2945e38890)、[1bf050d6](https://github.com/ZASENJC/codabot/commit/1bf050d65756633ee73cbc3df186f448f975fa8f)。
- 缓存优化可先回退 [c53c93e8](https://github.com/ZASENJC/codabot/commit/c53c93e8240374cf19250cf2c9b925f44869f90b)，保留 [123bf20f](https://github.com/ZASENJC/codabot/commit/123bf20f921b98dfb2d70fc7db055b1227ab348e) 的批量查找。执行流程依次回退 [50af3f03](https://github.com/ZASENJC/codabot/commit/50af3f032e5d3ae71a3eea611a25aa6b6c50ad65)、[6ad9d818](https://github.com/ZASENJC/codabot/commit/6ad9d818dcaa7ba82e03644a996f8fcf4805860b)、[b11a483a](https://github.com/ZASENJC/codabot/commit/b11a483a1efb763ffdf699f679c79622217406df)。MCP 工具选择和设置读取对应 [43b94fed](https://github.com/ZASENJC/codabot/commit/43b94fed12fbe6ca853aa823ad8fe80f26a0a575) 与 [9684ccd1](https://github.com/ZASENJC/codabot/commit/9684ccd12813e8d29c75c50da5bf69f596b80741)。回退 [9ad36ddf](https://github.com/ZASENJC/codabot/commit/9ad36ddffde102aa29749acc393aeedcbcb8caed)、[b358c29f](https://github.com/ZASENJC/codabot/commit/b358c29f7a0f62f9288d070d99c43d6d6fd5b036) 或 [2ccb4b1d](https://github.com/ZASENJC/codabot/commit/2ccb4b1d967b401cfaaac6269fa328962d7e121d) 时，重点核对迟到回执、同名重开与取消。

### 第六批　简化工具装配与调用

本批以 [493a1de2](https://github.com/ZASENJC/codabot/commit/493a1de2e095fb4df921481b4e5faee2e500ca1d) 为起点，代码截至 [5ed27b90](https://github.com/ZASENJC/codabot/commit/5ed27b904c68296f47a1dd97c59703bae896df20)。原来新增一个工具需要同时关注声明、同名执行器、展示字段和权限入口。现在按下表定位改动。

| 要改什么 | 先看哪里 | 需要保留的行为 |
|---|---|---|
| 文件工具可见的路径和技能 | [777501d5](https://github.com/ZASENJC/codabot/commit/777501d5d7ef1dbf75e060c664ae9d17c3ecd11d) · [文件策略快照](../crates/codaRuntime/src/files/mod.rs) | 13 处字段拼装收敛为 `asPolicy()`。各入口在原来的执行时点取新快照，内置与第三方的主目录授权仍有区别。 |
| MCP 调用、页面目标和写租约 | [b0250487](https://github.com/ZASENJC/codabot/commit/b02504871132224c44c5b47d875f66f3ed92f759) · [分派](../crates/codaRuntime/src/desktop/mcpSource.rs)、[目标](../crates/codaRuntime/src/registry/mcpTarget.rs) | 工具按筛选后的插件来源绑定。需要工作区时取得确定的目录，协作空间允许没有工程。团队和工具共用一次性审批，产品状态分别传入。 |
| 选择本回合的工具 | [7faedb89](https://github.com/ZASENJC/codabot/commit/7faedb8937272976e43f7292c8dc3e94c884b704) · [装配顺序](../crates/codaRuntime/src/desktop/catalog.rs)、[可见范围](../crates/codaRuntime/src/desktop/catalog/selection.rs) | 普通回合可以展开分组，团队成员受白名单限制，临时会话单独选择。群聊固定使用房间打开时的 Bot 根。画布调用保留页面实例绑定。 |
| 工具标签与执行模式 | [5ed27b90](https://github.com/ZASENJC/codabot/commit/5ed27b904c68296f47a1dd97c59703bae896df20) · [登记](../crates/codaRuntime/src/desktop/catalog/register.rs)、[激活](../crates/codaRuntime/src/desktop/catalog/active.rs) | 每个名称只有一条执行器绑定，保留两个展示字段。动态展开时使用当前获准的声明。重名拒绝，原绑定不被替换。 |

**规模变化**　按函数签名起始行到结束花括号计，含空行和注释。回合目录的 `assemble` 从 770 行缩至 36 行，桌面 MCP 的 `executeListed` 从 426 行缩至 70 行。将新增文件一起计入，Runtime 源目录净减少 172 行。两种扫描方法对 472 个 Rust 文件给出了相同的 284 条顶层引用，和上批逐条一致。函数行数只能反映主流程的阅读范围，不能推断运行速度。

**本地验证**

- Windows 工作区按规范排除 Linux 专用远端助手，另检查 Runtime 最小特性、仅 Bot 以及独立 Harness、Work 和 Science。Runtime 与桌面 Clippy 完成，Runtime 的 16 条警告都在本批未改动的文件中。契约清单核对 525 条路由、35 个协作空间工具和 63 条相关路由。
- 在有、无插件运行时下各核对 28 个 MCP 调用。临时根路径归一化后，文件读写与建目录、只读拒绝、无效参数、页面切换、画布不符和取消后复用等返回结果与本批起点一致。另复核上批的 9 组工具清单和 31 个宿主实例释放场景。
- 16 个临时会话场景覆盖创建、关闭、选用页面工具与文件工具、重复声明和不可用插件。20 组展示字段与重名处理对照覆盖缺省值、空值、执行模式和原绑定保留。
- 独立审查指出群聊路径应沿用房间规范化后的目录。已按原语义修正并自查。未在运行中切换真实目录链接，未使用真实模型验证团队委派、群成员打断或动态展开。其他平台和外部客户端仍需实机验收。

**回退**　按上述四笔提交的逆序撤销，先还原执行器绑定，再还原目录装配。工作区目标解析和文件策略各自与调用方在同一笔提交中变更。

### 第五批　拆开群聊、桌面、工具、插件和注册表

以同步 dev 后的 [4bddaa35](https://github.com/ZASENJC/codabot/commit/4bddaa35e5ef538766f9eb2cb76c48fac3de4957) 为起点，代码截至 [c9415897](https://github.com/ZASENJC/codabot/commit/c9415897dfd5a6f461b659f2dc25d43e95cba7c3)。在 `codaRuntime/src` 的 56 个顶层模块中，五对双向引用已全部转为单向，最大强连通分量从 5 降至 1。在 465 个 Rust 文件中，词法扫描和语法树复核都识别出 284 条显式模块引用。按[拓扑顺序](./codaRuntimeDependencies.md#拓扑顺序)逐条检查，间接路径也没有跨顶层模块的环。

下图只画本批改动涉及的主要引用。箭头指向提供类型或实现的一方。桌面在构造时传入回调，实际运行时可以从房间调用宿主。

```mermaid
flowchart LR
  desktop --> groupRoom
  desktop --> registry
  desktop --> builtinTools
  desktop --> plugins
  registry --> builtinTools
  registry --> plugins
  builtinTools --> plugins
  desktop --> operationBinding
  registry --> operationBinding
  routes --> operationBinding
```

| 顺序 | 责任边界 | 回归时先核对 |
|---|---|---|
| [29439e3f](https://github.com/ZASENJC/codabot/commit/29439e3ff3798284462b7aa82e3e6cec09850faf) | [操作准入](../crates/codaRuntime/src/operationBinding.rs) 与 [协作会话](../crates/codaRuntime/src/desktop/catalog/collab.rs) 分开。设置读取和路径保护分别共用实现 | 停服后拒收、身份不符、改名失败回滚、非法设置 |
| [4156fa9e](https://github.com/ZASENJC/codabot/commit/4156fa9ebd8cf450a3887136cc3bff52a29b6aa6) | [群聊](../crates/codaRuntime/src/groupRoom/host.rs) 保留队列、窗口、级联和终态。[桌面](../crates/codaRuntime/src/desktop/groupMember.rs) 在出队后为当前成员准备资源。工具回指审批、内核回调回指插话时只存弱引用 | 快照、成员打断、问题卡、写者关闭，审批持续到终态写入 |
| [76758df4](https://github.com/ZASENJC/codabot/commit/76758df468fad70a1457f7e9330057bddec29038) | [后台服务](../crates/codaRuntime/src/desktop/background.rs) 按当前实例取得 QQ 线程、记忆和入站回合。邮箱仅取得主会话写入句柄 | 续跑不改投、备选模型选择顺序、忙碌重试和写锁内去重 |
| [cdd739a4](https://github.com/ZASENJC/codabot/commit/cdd739a4680113023b21e841837f1a0eb5f75153) | [插件宿主](../crates/codaRuntime/src/plugins/builtin.rs) 定义契约，[产品注册表](../crates/codaRuntime/src/builtinTools/mod.rs) 提供当前构建的实现。设置页一次请求最多读一次发行名集合 | 保留名与发行身份分开，启停和卸载在操作时重新核对 |
| [15323060](https://github.com/ZASENJC/codabot/commit/1532306036840cd804466d2d98fd1683b5498b94) | 桌面和对外 MCP 共用[插件发现](../crates/codaRuntime/src/registry/discovery.rs)。对外清单保留独立管理工具的优先级，多个声明共用同一 v2 实例 | Work 和 Science 三态、文件只读、故障回退、调用时的页面和租约复查 |
| [eb2737a4](https://github.com/ZASENJC/codabot/commit/eb2737a4e4168507737373dd75b2d17204d62f91) | [制品摘要](../crates/codaRuntime/src/plugins/artifact.rs)、[归档](../crates/codaRuntime/src/plugins/archive.rs) 和[事务恢复](../crates/codaRuntime/src/plugins/installRecovery.rs) 独立于安装器，启动对账只接收 ID 和默认禁用标志。原生工具和 v2 预检共用[配置遍历](../crates/codaRuntime/src/plugins/configRules.rs) | 旧版短哈希、声明但无默认值的字段、取消、回退及重启恢复 |
| [c9415897](https://github.com/ZASENJC/codabot/commit/c9415897dfd5a6f461b659f2dc25d43e95cba7c3) | QQ 网关保留连接和会话锁。[消息](../crates/codaRuntime/src/plugins/background/qqOfficial/message.rs)、[群上下文](../crates/codaRuntime/src/plugins/background/qqOfficial/context.rs)、[模型选择](../crates/codaRuntime/src/plugins/background/qqOfficial/model.rs) 和[编码](../crates/codaRuntime/src/plugins/background/qqOfficial/qr.rs) 按输入值独立处理 | 最近 30 条有效发言仍按时间正序返回，匹配到模型后停止读取其他会话 |

**Rust 接入变化**　`PluginRuntimeConfig` 新增 `builtins`。安装入口使用 `ToolInstallation` 绑定目录和运行时，离线时显式传入内置目录。对外 MCP 通过 `DesktopHost::mcpSource()` 取得来源和配对的页面控制。群聊与后台由宿主装配，原生工具的调用上下文只提供当前构建支持的宿主操作。仓库内调用方已同步。C1–C4 和网络协议未调整。

**验证记录**　Windows 上逐笔编译前五个代码快照，插件内部拆分后用最终版本重新运行构建和行为对照。最终工作区按规范排除 Linux 专用助手，另检查最小 Runtime、仅 Bot 特性和 Harness、Work、Science 独立桌面构建。契约清单覆盖 525 条路由，协作空间的 35 个工具和 63 条路由一致。Runtime 与桌面 Clippy 均完成，Runtime 仍有 16 条警告。

- 在独立临时目录中分别链接本批起点和最终运行时，按数组原顺序比较 9 组 MCP 工具清单。只归一化 JSON 对象键序，名称、描述、参数表和操作结果一致。初始 91 项，停用文件工具后 84 项，重启用后 91 项。卸载搜索后 90 项，重装后 91 项。损坏标记、后台只读、缺失设置、无插件运行时分别为 21、86、91、30 项。结果取决于构建档及服务装配，不是产品固定工具数。
- 同一进程做 10 轮双实例隔离，分别改变文件工具启停和移动端标志，关闭一侧后在原目录重开。加上无页面控制场景，共创建 31 个宿主。释放后，所检查的宿主、分派器、插件运行时和记忆库的弱引用均未再升级成功。
- 分别验证工具和技能在替换中、已提交、有旧版、无旧版组合下的 8 种恢复状态，每种连续执行两次恢复。Markdown、ZIP、TAR、TGZ 和 TAR.GZ 安装、拒绝版本回退和取消后的文件保留均已核对。零能力 v2 插件经过实际编译子进程和 QuickJS 试装，覆盖嵌套默认值、条件分支及已保存配置。9,589 组名称的四类判定和旧版一致，147 组内容的随包短哈希与旧实现和本地 Bun 一致。
- 分离 QQ 消息处理后，与旧版决策逻辑对照 10,500 组模型选择和读取次数、1,503 组群上下文、340 组二维码输入，结果相同。
- 上述检查没有连接真实账号、外部 MCP 客户端、浏览器、邮箱或 QQ。仍需验证群聊在途打断、真实模型回执、跨设备租约、移动端和其他桌面平台。弱引用结果只覆盖本次装配的对象。

**维护成本**　`groupRoom/worker.rs` 从 2,054 行减到 1,518 行，`desktop` 目录净增 1,614 行，其中 [MCP 来源](../crates/codaRuntime/src/desktop/mcpSource.rs) 占 1,030 行。[安装器](../crates/codaRuntime/src/plugins/installer.rs) 由 3,192 行减至 2,260 行，[QQ 后台](../crates/codaRuntime/src/plugins/background/qqOfficial.rs) 由 5,495 行减至 4,662 行，这两组数字以补充拆分前的 `15323060` 为基线。整个 Runtime 源目录相对 `4bddaa35` 净增 751 行。后续应把新增业务判断留在对应模块，避免桌面装配再次积累策略。QQ 连接生命周期、配置和回复调度仍在同一文件。尚无证据表明整机内存或端到端延迟下降。

**回退**　完整回退本批时按表中提交逆序操作，保留同步 dev 的合并提交。安装器和 QQ 两项补充可以独立回退。回退第五项时恢复第四项中的 MCP 构造和配置读取路径，继续使用注入的内置目录。先前第四批的 `8f5a16a5` 与 `1b44eb1b` 需要一起挑选或回退，前者导出的画布声明在后者定义。

### 第四批　分离 Bot 业务、桌面宿主和控制路由

本批以 `682c8c79` 为起点，代码截至 [babc2ee1](https://github.com/ZASENJC/codabot/commit/babc2ee15d3057e5423b3112a942daaa779f31a6)。Runtime 的直接双向引用由 13 对降到 5 对，最大强连通分量从 11 个模块降到 5 个。共扫描 442 个 Rust 文件，删除 18 条旧引用，新增 15 条引用。按该口径只剩移动端装配入口直接引用顶层 `routes`。控制调用仍执行原有路由权限检查。[当时的 287 条引用与源码位置](https://github.com/ZASENJC/codabot/blob/cb35833e8f6f60da2891b36b0b361ede4bbd363a/docs/codaRuntimeDependencies.md) 可按模块核对。

| 变更 | 责任与兼容边界 |
|---|---|
| [81492707](https://github.com/ZASENJC/codabot/commit/81492707b672ea301055ddea7e31768c40cad080)、[5743fb03](https://github.com/ZASENJC/codabot/commit/5743fb03f0850926ae3955de55706ae062e8e83e) | [Bot 登记](../crates/codaRuntime/src/bot/registry.rs) 继续单写，头像、角色卡、文件校验与入站目标选择从路由和连接器归回业务模块。后台插件启动时接收调度器提供的续跑回调，原目标被删或变成群聊时不改投。 |
| [32077e72](https://github.com/ZASENJC/codabot/commit/32077e72097f454208afe994b3e1a25729277864)、[3402553c](https://github.com/ZASENJC/codabot/commit/3402553cc22e1aeeed274bc787257757ec81af1b) | QQ 白名单、批处理、记忆查询与宿主绑定分开。权限检查通过同一宿主实例的上下文实时读取。待批卡的重试等待响应停服，已保存的请求仍在设置中，重启后不自动补发会话卡。 |
| [21d623e4](https://github.com/ZASENJC/codabot/commit/21d623e456714eafbd3f6d7b1dd30c776aeca495) | [安装包状态](../crates/codaRuntime/src/productState/bundle.rs) 统一指针、移除标志、签名与双文件哈希核验。路由保留安装缓存和激活操作。 |
| [1cc5e077](https://github.com/ZASENJC/codabot/commit/1cc5e077b79a651f4adc4d7e0c04c38a1b57b0eb) | [分派器](../crates/codaRuntime/src/dispatch.rs) 判断来源与读路径，宿主提供读取和停服能力。主装配只创建一对房间槽强弱句柄，另行调用 `withReads` 只绑定读取，不获得原房间的关闭权。 |
| [8f5a16a5](https://github.com/ZASENJC/codabot/commit/8f5a16a50c70bdde9c4ab72d3b5a0a0a4c22b690)、[1b44eb1b](https://github.com/ZASENJC/codabot/commit/1b44eb1b6c808c24357e62435923a65268383eb0) | [浏览器协议](../crates/codaRuntime/src/browserProtocol.rs) 保留外部单步与内置多步任务的差异。画布和媒体工具拥有自身声明与操作映射，注册表保留原导出和后备执行器。前一提交已包含画布导出，定义在后一提交，挑选或撤回时须成对处理。 |
| [babc2ee1](https://github.com/ZASENJC/codabot/commit/babc2ee15d3057e5423b3112a942daaa779f31a6) | [应用、远端团队与工具包的接口](../crates/codaRuntime/src/desktop/operations.rs) 按职责分开。调用前核对准入，弱句柄失效时拒绝，应用操作保留已验证路由，网络等待不持有控制对象。 |

**Rust 调用方**　`BackgroundPlugins::start` 增加补跑回调。权限连接器改用 `DesktopHost::permissionContext()` 返回的上下文，长期授权构造仅限宿主内部。QQ 记忆使用宿主限定的 `ChatMemoryHost`。HTTP 路由、存档与账号权限不变。

**验证范围**　Windows 工作区锁定检查按规范排除 Linux 专用助手，另检查最小 Runtime、独立 Work、Harness 和 Science。Runtime Clippy 仍有 16 个警告。接口清单校验覆盖 525 条路由与 35 个协作工具。隔离重放覆盖 QQ 接收者选取、过期会话不改投、浏览器动作集合及任务步数。没有在真实浏览器、账号、远端终端、Android 或外部 IM 上做端到端验收。

### 第三批　从执行器和路由中分离共享职责

本批基线为 `3669c700`，实现截至 `47c25ea4`。同一口径下，Runtime 的双向引用由 30 对降到 13 对，最大强连通分量从 31 个模块减至 11 个。总引用从 289 条增至 290 条。新增依赖主要指向共享状态、错误类型和各自的接口。[第三批依赖索引](https://github.com/ZASENJC/codabot/blob/682c8c799d55a9552199a418d2e4254cce8574c0/docs/codaRuntimeDependencies.md) 列出当时 290 条关系的首个源码位置。

| 变更 | 实现与约束 |
|---|---|
| [f02b20d4](https://github.com/ZASENJC/codabot/commit/f02b20d4386defd993a8a150140121853c888665)、[82dfac02](https://github.com/ZASENJC/codabot/commit/82dfac02624c8a55ec62b3254d861bf7bc655d06) | 目标格式和还原逻辑由 [goalState.rs](../crates/codaRuntime/src/goalState.rs) 定义，读取历史无需经目标执行器。错误与执行器失败类型迁至 [turnError.rs](../crates/codaRuntime/src/turnError.rs)，保持原状态码、业务码、错误翻译与公开导出。提问接口归交互层，回答凭据仍由原通道签发。 |
| [18818e62](https://github.com/ZASENJC/codabot/commit/18818e622ca2c7df9dbb1bcf5f1811b4bcbc3fdf)、[d5cbfba1](https://github.com/ZASENJC/codabot/commit/d5cbfba148e4280a27cf3ca5fec11217cb5301d9) | [页面控制](../crates/codaRuntime/src/pageControl.rs) 持有连接、修订和待办命令。MCP 层负责协议、回执及事件流，注册表只保留画布适配。连接器来源数据与后台执行器分离。 |
| [65e503c8](https://github.com/ZASENJC/codabot/commit/65e503c8a7428148f1bdeafdb21592ae9b2ee86f)、[ccd16352](https://github.com/ZASENJC/codabot/commit/ccd1635263510adf710809b657c73309ef5a3f09) | 桌面和模型桥共用清单绑定。科研入口直接消费请求上下文、目录授权和页面能力。权限检查仍在原调用路径。 |
| [dbd0d54e](https://github.com/ZASENJC/codabot/commit/dbd0d54e9af57523b5e4704a927ba603939b787c)、[ecad2b37](https://github.com/ZASENJC/codabot/commit/ecad2b372f7632865616c0fc4f717f2e057daf66) | 记忆库保留快照与租约复查，宿主选择目标并按需绑定模型。媒体实例只接收类型明确的音乐动作，插件适配器核对工作区，音乐适配器复用账号和工程校验。 |
| [eb877f74](https://github.com/ZASENJC/codabot/commit/eb877f749708b7115612822bf58ee3c1bdadd6f0)、[ea7ac7cd](https://github.com/ZASENJC/codabot/commit/ea7ac7cd8b2bf2445b8d48503f7e77e050f6e297) | 宿主私有状态共用同一份原子替换实现。协作空间持有审批收件箱，进度值在内置工具侧转换为回执，不把驱动对象传入协作层。 |
| [a25eb491](https://github.com/ZASENJC/codabot/commit/a25eb4918e6d6b22c5c545d5492c8fcdbffb7375)、[47c25ea4](https://github.com/ZASENJC/codabot/commit/47c25ea4cd0f3ea65751d9429ab3ccc3ed6f4e5c) | [远程授权](../crates/codaRuntime/src/harnessAccess/mod.rs) 供原生执行器和外部工具包共同使用。Work 工具包通过弱引用回调取得本实例的协作空间，每次访问复查可用性。 |

**兼容性**　HTTP 路径、C1–C4、会话文件格式和工作区授权规则保持原状。Rust 的记忆整理调度入口移到 `desktop::memory`。直接构造 `HostCfDeployCardBridge` 的调用方需提供接收结构化进度值的回调。仓内调用点已同步。

**验证范围**　Windows 工作区锁定检查按规范排除 Linux 专用远端助手，另检查 Runtime 最小特性、独立 Work、Harness 和 Science 构建档。运行时 Clippy 通过，仍有 17 个警告。隔离重放覆盖目标跨分支终态、过期修订、页面身份、取消后迟到结果、同名连接重连、语言选择、临时授权回收和持久授权重开及吊销。未在真实设备或外部服务上验证账号切换、定时整理、协作部署、音乐上传与付费请求。

### 第二批验证范围

- 以 `75cb263a` 为本批起点，`harnessPage.vue` 从 5,679 行降到 4,134 行，`acp/hub.rs` 从 5,595 行降到 4,856 行。代码迁至各自的职责模块，不能据此推算启动时间或内存收益。
- Windows 工作区按现有构建说明排除 Linux 专用远端助手。Bot、Harness、Work、Science 四个构建档编译检查通过。Runtime 和 Harness 完成 Clippy 检查，Runtime 仍有警告。类型检查覆盖 Bot 和 Harness，未执行完整客户端交互。
- 隔离目录中的并发账本样本共 80 笔，统计 12,960 个 token，其中 6,480 个未计价。四个设置键各更新 12 次，损坏文件保持原样。另核对权限集合、严格版本、配置字段与存储标识。
- 函数级重放覆盖未读身份、晚到回执、远端焦点、时间戳和停止期间的写入资格。媒体重放只验证准入与排空机制，未调用真实生成服务，也不证明物理掉电下可以完整回滚。

**兼容性**　HTTP 与 C1–C4 格式保持原状。Rust 调用方若直接构造 `NativeServicesConfig` 或调用 `routesWithRegistry`，需传入本实例的媒体服务。远控管理器改为接收设备标识解析和窗口激活回调。外部源码与保留名冲突时即使选择强制安装也会拒绝覆盖，内置工具恢复仍走原生注册表。

## 1　先固定实施基线

立项基线为 GitHub `dev` 的 `d595fcc8`。另以 `plan/kernelReadPairs` 的 `219a9231` 作为双读接入后的对照，后者固定 codacli `2381563d`。该对照包含上述 dev。原解耦分支交付时未引入双读，后续接入见候选整合记录。依赖索引与下文源码链接固定到对照提交，实施时以所在分支的符号为准。

### 两条分支必须保留的行为

| 触点 | 双读分支 | dev | 合流时的判断 |
|---|---|---|---|
| 会话与工具 | `2355db4e` 未决操作核实、`219a9231` 双读与快照 | `c1b6219c` 补齐尾部回执、`2e6e3b98` 参数校验、`fa98519b` 结构化错误 | 旧会话能读。补齐的占位回执不能证明操作未执行或已成功。已派发且结果未知时继续阻断自动重放 |
| 生成与重试 | `2355db4e` 预算与恢复、`219a9231` 运行快照 | `79c262f7` 摘录、`64502c39` 流式重试、`e5922c21` 超窗压缩 | 同一次请求只投影一次。区分传输重试与新一轮生成，核对预算、运行标识、事件和快照，禁止把工具执行放进重试闭包 |
| Harness | 本机 ACP、远端 TUI、未保存保护 | `52acaac5` Codex、`5a9a2f29` 同会话加载串行、`1b5c8075` 启动取消、`970301cf` 分区、`73f58f25` 离开保护 | 在包含这些行为的基线上拆分。Codex 使用独立 app-server 后端，不能按第三个 ACP 供应商处理 |

实施时按最终选定的提交逐项核对，已有等价实现就跳过。先做行为合流，再单独提交搬迁。对比 `Cargo.toml` 两个 rev、根锁文件、`CheckedTools` 和嵌入 trait，防止退回旧接口。独立工作树里的进行中改动不纳入这次合流。

### 立项前的依赖图与删边推演

dev 有 42 个顶层模块、412 个 Rust 文件（不含入口）、277 条有向引用和 40 对双向引用。双读对照分支有 413 个 Rust 文件、281 条显式有向引用、42 对双向引用。两个快照中都有 35 个模块能沿引用链互相到达。按平台和 feature 合并的词法统计包含类型依赖，不等同于运行时调用或内存泄漏。

| 模块 | 引用了几个模块 | 被几个模块引用 | 双向关系 | 首选处理 |
|---|---:|---:|---:|---|
| desktop | 32 | 17 | 11 | 收回对象所有权，减少把整个宿主交给执行器 |
| routes | 33 | 10 | 9 | 将请求上下文、账本、设置存储移到各自职责下 |
| plugins | 15 | 13 | 8 | 停止向驱动层暴露插件实例类型 |
| builtinTools | 18 | 8 | 7 | 文件检索能力和错误映射由执行器提供 |
| registry | 19 | 10 | 6 | 目录只装配，应用操作走受限调用入口 |

**当时的模拟结果**是，模拟移除前八条反向引用后，双向关系从 42 对降到 34 对，最大互相可达的模块组仍是 35 个。例如 `driver → approval → plugins → driver` 仍然存在。再分别移除策略、远控、模型三处指向上层的依赖，模拟值才降至 32。这里只删边，未加入新代码，不能当作改造收益承诺。真正的验收是典型需求能否在所属模块内完成。

下文保留立项时的迁移顺序、原始源码与对照提交中的问题描述。实际执行进度以上方表格为准。

## 2　目标边界与运行路径

```mermaid
flowchart TD
  S["桌面与 Android 装配入口"] --> R["路由与请求适配"]
  S --> L["实例资源与关闭顺序"]
  R --> U["会话、设置、用量等业务操作"]
  U --> D["回合与工具驱动"]
  D --> K["codaKernel 适配 → codacli 嵌入循环"]
  D --> P["调用审批、回执与恢复"]
  D --> E["ApprovedExecutor 等现有接口"]
  A["内置工具、插件、MCP 适配器"] -.实现.-> E
  L --> A
  U --> F["codaCore 存储、租约、写队列"]
  A --> F
```

图中实线表示主要使用关系，虚线表示接口实现。进程内应用操作仍须经过与外部路由相同的已验证入口。所有权关系见下一节，不能从调用箭头直接推导。

| 责任 | 唯一决定者 | 其他模块能做什么 |
|---|---|---|
| 宿主生存期 | 桌面 Native 实例、Android MobileHost | 短期借用。异步回调失去宿主后停止 |
| 请求身份、设备来源、工程租约 | 认证适配器与既有 guard、Leases | 使用已验证的上下文，不能自行构造更高权限 |
| 哪些工具实际可调用 | 可信注册来源、当前绑定、策略与运行许可共同约束 | 静态清单只列上限，UI 只展示 |
| 一次调用的最终结果 | 驱动结算与 C3 存储 | 执行器返回结果，页面、观察者和重试层不独立补写成功 |
| 当前工程和会话目标 | 每个 Harness 页面实例的导航逻辑 | 列表、快捷键、Pulse、远程入口只提交意图 |
| 外部内核连接与顺序 | 各自 Hub 和会话存储 | 页面消费状态，供应商适配只处理自身差异 |

**控制抽象成本。** 纯数据优先移动结构体或函数。只有跨生命周期、跨产品可选能力、有多个执行器时才引入窄接口。不得把 `DesktopHost` 的全部方法复制进一个 trait，也不把 feature 枚举塞进 `codaCore`。一次迁移最多保留一个旧入口转发到新实现，最后一个调用方迁完即删除转发。

## 3　A　让宿主能够完整退出

### A1　解除控制面和回调的相互持有

桌面[装配处](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/apps/desktop/shell/src/native.rs#L981)与 [Android 装配处](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/mobile/mod.rs#L429)都把 `Control` 的强引用捕获进 A2A 停服闭包，随后 [Control](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/mod.rs#L223) 保存同一个 `RemoteClient`。即使退出时显式调用 shutdown，闭包仍在。

1. 由 `Control::setRemoteClient` 统一绑定回调。启用 Work 时只弱持有 A2A 服务，或在需要控制对象时用 `Weak<Control>`。没有 Work 的产品不增加对应依赖。移除两端重复捕获。
2. 端口监听只弱持有 Harness 和 Work 工具包。保留[端口已知时立即通知](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/connection/runtime.rs#L293)及后续端口变化通知。弱引用失效后的清理回调可以结束，不能悄悄放行新的业务调用。
3. 保留切到其他电脑时停止旧 A2A 任务的行为。关闭时先由装配根显式停服，再释放最后的强引用，不能指望析构回调替代停服。

**验收**　先设端口后装配、反向顺序、端口变化、切换电脑、重复关闭各跑一次。旧实例释放后再触发旧回调，不能停止新实例，也不能覆盖新端口文件。

### A2　解除应用操作路由的反向所有权

改造前的路径为 [DesktopHost → OperationRouter](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/mod.rs#L62) → [ControlRoutes → Control](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/mod.rs#L1202) → [DesktopHost](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/mod.rs#L279)。类型擦除减少编译器展开，强引用仍然存在。

| 位置 | 改法 | 不能丢的语义 |
|---|---|---|
| `DesktopHost.operationRouter` | 仿照现有 `weakDispatch` 用弱引用保存，先保留类型擦除，统一在一个函数内升级和检查类型。装配根持有强路由 | 停服时拒绝新调用。已有请求持有短期强引用直到完成或取消 |
| [AppOperationsExecutor](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/operations.rs#L377)、MCP、子任务、各 Toolkit | 缓存弱句柄，实际执行时取得局部引用。避免把升级后的强对象存回目录、回调和长期任务 | 继续经过 [dispatchNative](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/registry/operations.rs#L224) 和 `handleVerified`，保留来源、租约、状态码、响应限制及脱敏 |
| [同步工作区审查](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/harnessRemoteGate.rs#L25) | 分清未启用、可用、宿主正在关闭。关闭错误沿调用链返回。布尔接口无法表达时，在进入审查和指令装配前先取得有效能力 | 关闭不能被解释成「无待审项」。已存在中枢优先复用，保留有绑定时的按需恢复 |

**第二步再缩接口。** 先消除强环，确认行为后按用途分别提供应用操作派发、远程工作区审查、浏览器会话访问。调用方不再通过 `control().control()` 查找任意服务。应用操作参数构造与路由审查期间不引入第二条执行路径，禁止双发比对。

### A3　把群聊注册表交给实例持有

[DesktopHost::groupRooms](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/mod.rs#L187) 持有共享 OnceLock，里面的 [GroupRoomHub](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/mod.rs#L1172) 保存 DesktopHost 的值克隆，克隆又共享原 OnceLock。[NativeDispatch::shutdown](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/dispatch.rs#L134) 会经创建型 getter 取 Hub，因此从未打开群聊也可能在退出时创建一个。

- 把惰性 Hub 放到 `NativeDispatch`。宿主用已有弱 dispatch 访问。房间可继续持有宿主副本，副本不再持有 Hub。迁完检查所有直接访问 `self.groupRooms.get()` 的地方。
- 分开「只看已存在」与「需要时打开」。列表、运行查询、通知和 shutdown 只看已存在。发送、调度及打开事件流按原规则创建。宿主已关闭时对写操作返回停服错误。
- [getOrOpen](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/mod.rs#L1185) 在读取名单前和拿锁插入前都检查关闭状态。关闭与插入共享同一个短临界区。对首次创建也要保证停服后不会晚发布 Hub。
- 复用 [Shutdown](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/turn/shutdown.rs#L16) 将关准入与等待排空分开。先拒绝新任务，锁内克隆房间快照，锁外取消、等待和关闭写者。保留房间表供在途历史操作检查冲突，存量守卫退出后释放注册表，再结算历史修复和临时会话。不持房间表锁等待 I/O。
- [房间 stop](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/groupRoom/mod.rs#L1033) 有等待上限。超时必须阻止旧任务继续提交，保留失败状态，不能将超时当作已回收。操作冲突仍返回原有 409，不能同时启动两个写者。

**平台差异**　保留[桌面逆序关闭](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/apps/desktop/shell/src/child.rs#L117)，其中一个步骤失败仍清理剩余服务。普通退出与更新换包使用各自原有排空规则。Android 覆盖[启动被取消、stopHost、同进程重启](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/apps/desktop/shell/src/mobile.rs#L247)。原生 iOS 的宿主随应用进程存续，桥接层不调用停机排空。三个强环是已核对的持有路径，尚无真实设备内存增长曲线，也未断言它们是进程残留的根因。

### A4　把媒体服务从进程全局移到宿主实例

[media/service.rs](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/media/service.rs#L30) 保存两份进程级服务引用，安装点分别在[桌面](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/apps/desktop/shell/src/native.rs#L964)和 [Android](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/mobile/mod.rs#L370)。这会留住最后注册的服务，与每次启动都增加一份对象的情况不同。

1. 每个宿主只创建一份 `NativeMediaTasks`，向插件提供同一 Arc 的 `dyn MediaTasks` 视图，向原生调用者提供具体类型。与 HTTP 控制面共用同一个 `MediaTaskEngine`。
2. 一起迁移能力发现和执行点。覆盖 `desktop/catalog/discovery.rs`、`desktop/catalog.rs`、`registry/mcpSource.rs`、`builtinTools/mediaGeneration.rs`、`plugins/services/media.rs`。用实例构造参数或实例内的一次性绑定解决启动顺序。
3. 移除两个全局读入口和安装函数。启动失败或取消只释放这一实例。已有任务记录、恢复查询、取消以及 `.coda/tasks.json` 的单写者规则保持不变。不能因为新宿主启动而重发生成请求。

**回退边界**　A1、A2、A3、A4 分开交付。若升级请求失败、任务未退出或调用结果变化，撤回该项完整装配变更，保留其余已验收项。涉及未决写入先冻结新动作并核对回执，不同时运行新旧宿主。

## 4　B　先修工程切换，再拆 Harness

### B1　把「想打开哪个会话」和「正在打开哪个工程」放在一起

[harnessPage.vue](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/packages/harness/src/harnessPage.vue#L794) 共 5,747 行，含 130 个顶层函数、32 个顶层 watch。自 `219a9231` 向前 450 个非合并提交中有 51 次触及该文件。风险最高的部分是多处异步代码共同修改导航状态。

**本次已做函数级重放。** 从与对照提交逻辑等价的原始样本和 `d595fcc8` 分别提取 [selectProjectSession](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/packages/harness/src/harnessPage.vue#L3071)、[activateDirectory](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/packages/harness/src/harnessPage.vue#L3452) 和[消费待处理动作的 watcher](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/packages/harness/src/harnessPage.vue#L4007)。在内存中令确认通过，延迟 B 的打开回执，手动触发 watcher，记录普通内核的选择调用。两版结果相同。

| 初始状态 A | 打开工程调用 | 最终目录 | 选择会话调用 | 残留下来的意图 |
|---|---|---|---|---|
| 点击 B/b 后让 B 返回 | B | B | b.jsonl | 空 |
| 点击 B/b，B 未返回再点 C/c，随后 B 返回 | 仅 B | B | 无 | C/c.jsonl |

原因是第二个入口先覆盖了 `pendingProjectAction`，再被忙碌检查提前返回。B 完成时发现待处理目录是 C，无法消费。[左栏会话按钮](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/packages/harness/src/leftRail/harnessLeftRail.vue#L208) 直接发出选择事件。此次重放没有挂载 Vue 页面，也没有验证真机事件时序，需补实机复现。

**建议采用最先接受的请求优先。** 已经弹出未保存确认或正在打开工程时，同一目标合并到原请求，不同目标返回忙碌并在入口给出反馈。拒绝的点击不排队、不预取、不清掉已接受的动作。这是拟定的交互选择，区别于最后点击优先，目的是让用户确认的目录与实际打开的目录一致。

1. 第一个提交在原页面内修正顺序。左栏、窄屏抽屉、新对话、Pulse、工具触发、目录选择与静默恢复共用一次准入。连同「仍在当前目录」的快捷路径也要先判断有无进行中的切换。
2. 取得切换权后才写入本次意图。以本次动作对象标识请求，保存目标目录、动作和带内核前缀的文件键。确认取消、打开失败、组件卸载时只清理本次意图。使用宿主返回的目录原值判断工程身份，不能把 Unix 文件名中的反斜杠折叠成路径分隔符。
3. 外部内核沿用预取和加载去重，不能让预取结果直接改选中项。内置会话等历史就绪，成功消费一次或明确失败后解除忙碌。加载报错、项目删除和页面离开均要有结束路径。旧回执不得清除新请求。
4. 第二个提交再将以上逻辑原样提取到页面级 `useProjectNavigation`。只接收确认、打开工程、选择会话等必需函数。返回明确的已完成、已取消、忙碌或失败结果，跨窗口调用者不得把「收到请求」当作「已切换」。

**放行**　重复上表，第二行应只打开 B、只选择 b 一次、C 收到忙碌、最终无待处理动作。再单独点击 C 应成功。补测拒绝离开、B 失败、晚回执、同目录不同文件、远端草稿、窄屏切换和重启。修正与提取分开回退，撤销提取仍能保留已验证的修正。

### B2　按状态归属拆页面

| 顺序 | 从原页面移出的职责 | 必须保留 | 完成标志 |
|---|---|---|---|
| 1 | 会话列表、运行、未读的计算和合并 | 复用 [ACP 键解析](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/packages/harness/src/acp/acpSession.ts#L49)、[TUI 键解析](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/packages/harness/src/cc/ccSession.ts#L41) 及现有路径比较。进程内按目录、来源和文件键分层索引，远端额外核对主机和工作目录 | 不再对 [目录与文件拼接值](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/packages/harness/src/harnessPage.vue#L1429) 做 `indexOf("::")` 反解。不同供应商同 ID、目录包含 `::` 不串未读。持久化旧键仍可读 |
| 2 | [归档、撤销、重命名和移除](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/packages/harness/src/harnessPage.vue#L3219) | 当前内置会话走 Agent，其他内置会话走既有路由，外部归档保持本地显示语义。撤销使用操作时的目标 | 切到其他项目再撤销只作用于原目标。结束终端不删除会话 |
| 3 | 布局拖动、窄屏、快捷键及面板可见性 | 使用已有分区上下文和 leave guard，视口变化不销毁编辑器。后台可见分区继续接流 | 单次按键只有活动分区响应。卸载只注销本实例的钩子，反复挂载不叠加监听 |
| 4 | 远端终端、镜像审查、历史刷新动作 | 复用现有 store 的订阅、缓存、会话加载序号和重连。控制权仍归当前主机 | 迟到快照不覆盖新会话，重复打开不增加订阅，重连不重复发送草稿 |

页面最终只负责模板、组装和事件转交。约束以写入点计。`currentDirectory` 和待处理切换只由导航逻辑改，未读只由会话投影改，供应商 store 继续拥有各自会话。禁止把所有 ref 打包成一个 `pageContext` 传给每个新文件。

### B3　把供应商差异从 ACP Hub 移走

[acp/hub.rs](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaHarness/src/acp/hub.rs#L822) 共 5,595 行，近 450 个非合并提交触及 28 次。已有 [AcpVendor](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaHarness/src/acp/vendor.rs#L141) 负责探测和启动。 dev 的 `acp/mod.rs` 另有 `KernelHub` 将 Agy/Dsh 分给 AcpHub、Codex 分给 CodexHub。沿用这两层。

- **先抽日志纯逻辑。** [Agy 历史路径、转录解析与时间戳匹配](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaHarness/src/acp/hub.rs#L4772) 移到 Agy 侧。Dsh 的列表、摘要、回放组合归回 [dshLog](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaHarness/src/acp/dshLog.rs)。记录不完整、探测超时、时间缺失原样降级，不把未知误判成空历史。
- **再抽供应商行为。** 配置更新、专有启动参数及模型桥事件由供应商侧处理。只有存在不同实现时才扩展 trait。Dsh 专有 host 和事件类型逐步退出通用接口。Agy 不接模型代理。Codex 的传输、权限及历史走独立适配。
- **并发控制留在原位。** Hub 保留连接、同会话串行、请求与响应配对、权限等待、断连广播及停止。先对齐 dev 的启动取消保护和历史优化，不能在页面或适配器再加第二套会话锁。新建连接、同会话快速切换、运行中断连、旧连接晚到通知都要走一次。

验收时给 Agy 增加一种历史时间戳样例，变更应局限于 Agy 解析实现。不应修改 Dsh、Codex、路由或页面。保留原协议和日志文件，回退可直接切回旧解析器。

## 5　K　保护内核边界与工具能力

### K1　保留双读优化，去掉驱动反向依赖

对比 `86743742` 与 `219a9231`，Runtime 新增的两个引用方向都集中在 [driver/native.rs](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/driver/native.rs#L23)。`FileSearch` 为取得文件对象和策略依赖整个 `plugins::WorkspaceAccess`，为了生成错误结果又调用 `builtinTools`。插件和内置工具本来就实现了驱动侧的 `ApprovedExecutor`，这样就有两对新的双向引用。

**最小变更只调整检索参数和错误适配。**

| 移动点 | 目标 |
|---|---|
| [FileSearch](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/driver/native.rs#L23) | 保存 `Arc<WorkspaceFiles>`、返回 `DriverFilePolicy` 的现有策略函数、可选超时与错误转换函数。检索不需要完整插件访问对象和视觉参数 |
| [原生文件执行器](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/driver/native.rs#L107) | 直接传已有 files、policy 和原生错误转换，删除为检索临时构造的 WorkspaceAccess |
| [内置文件执行器](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/mod.rs#L637) | 在执行器侧取所需字段，注入现有受限错误与超时结果转换，保持原错误码和可读消息。不把整个插件、宿主或动态注册表捕获进闭包 |
| [驱动调度](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/driver/tools.rs#L227) | 只处理资格、审批、等待、取消和顺序结算。继续按文件对象指针同一性和 revision 核对两项，不能用目录字符串替代 |

**不能改变的执行顺序**

1. [桌面入口](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/execution.rs#L1014) 只为符合现有条件的本机 Harness 普通顶层请求开通双读。[注册阶段](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog/active.rs#L126) 核验真实内置来源。只接受现有 `glob`、`grep` 和两项各自的路径限制。
2. [codacli](https://github.com/Waitforw1nd/codacli/blob/2381563d8a675c12f0bf6eba01a55216acf8a7c0/src/embedded/turn.rs#L312) 仅负责相邻配对、审批顺序、事件额度及回执顺序。策略、工作区、租约、取消与工具来源留在宿主。执行前两项都取得许可，阻塞线程真正开始读时重新检查。批准后失权不能回退成串行重做。
3. 两项只并发读取。超时后取消并等待阻塞工作退出。第一项完成结算、写入并发出事件后，才轮询第二项结算。第一项存储失败，第二项不得继续提交。[CheckedTools](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaKernel/src/media.rs#L324) 继续处理媒体与回执边界。
4. 既有 C3 leaf、原文件 SHA-256 CAS、Owner 锁、128 MiB 限制、未决核实和分支隔离全部沿用。修改驱动不同时改写会话格式或追加算法。既有 `unknown` 不能被普通错误、合成回执或再次登录清除。

**验收**　复扫 `driver` 对 `plugins` 和 `builtinTools` 的直接引用均为零。对照串行与双读，同输入、同工具返回时核对回执、顺序、脱敏和错误。模拟第二项拒绝、检索超时、切换工具版本、运行中失租、第一项写入冲突。对写工具另外验证派发后断电恢复，不做真实外部副作用重放。

### K2　让工具清单表达四种不同的问题

| 问题 | 权威来源 | 不允许从这里推导 |
|---|---|---|
| 哪些名字属于产品 | [TS 内置插件映射](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/packages/bot/src/index.ts#L672) 的全部 ID，加显式退役 ID | 当前产品一定提供该工具 |
| 当前构建能实现什么 | [Rust 注册表](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/builtinTools/mod.rs#L318)、feature 和执行器 | 当前用户或来源一定可见 |
| 这一回合看得到什么 | [工具装配](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/tools.rs#L205)、模块启用状态、绑定、入口和配置的交集 | 已获调用许可或有并发资格 |
| 这一次能执行什么 | [reviewToolCall](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/packages/bot/src/index.ts#L1871)、真实执行器、审批与当前租约 | 卡片、标签或模型提供的同名字段可以授权 |

核对结果为 18 个在役插件 ID。对照全集，[catalog 静态名](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/desktop/catalog/state.rs#L335) 缺 `harnessRemote` 和 `notionImport`，[installer 静态名](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/plugins/installer.rs#L63) 缺 `permissionConnector` 和 `notionImport`。两者额外保留 `qqOnebot`、`assetOperator`。安装器还合并编译注册表和磁盘，catalog 合并发行目录与 bundled.json，[策略适配器](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/packages/bot/policyAdapter.js#L23) 也会补充名称。差异需要消除，尚未据此认定运行故障。

**交付顺序**

1. 先检查现有用户插件与新增保留名是否重名。冲突时保留原文件与配置，提示人工处理，不静默覆盖、改名或切换绑定。只统一基础保留集合，各入口继续使用原有磁盘补充和失败策略。
2. 从仓库根运行 `node packages/bot/exportBuiltinNames.ts`，显式生成排序、去重的 `packages/bot/data/builtinNames.json`，内容仅为在役与退役 ID。随源提交并由 [build.rs 的 staticJsons](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/build.rs#L22) 内嵌。生成与使用同次切换，删除两份手写表。避免在 Cargo 构建时启动 Bun，也不让白名单策略包直接加载新 JSON。
3. 工具名映射继续走当前策略适配器。Rust 保留可执行代码、参数 Schema 和动态裁剪。实际工具必须是各组允许导出集合的子集。`notionImport` 空导出有效，`files` 可只读裁剪，`harnessRemote` 不因统一清单自动暴露给外部 MCP。保留既有工具声明顺序，不能将静态名称排序传播到模型请求。
4. 在仓库外核对各构建档的保留名、实际导出、顺序、参数、审查决定和 UI 标签。只有显示用途的卡片不生成可执行工具。回退时生成文件、读取入口与原表同批恢复，不保留双写期。

### K3　切断策略层对工具装配的反向依赖

将 [BotToolPolicy](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/tools.rs#L17) 和 [ToolGroup](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/tools/groups.rs#L6) 的纯序列化结构归入 `policy/dto.rs`，工具筛选、`Bindings`、`Registration` 以及依赖这些类型的方法留在工具侧。旧导入路径可短期重导出。禁止把 DTO 迁入策略后又从策略导入 `Registration`。检查序列化字段、未知字段拒绝、空绑定和默认绑定语义不变。目标是策略模块可以独立读懂，且不再引用 `tools`。

### K4　拆掉驱动、审批和插件形成的间接环

立项时即使只做 K1 仍会存在 `driver → approval → plugins → driver`。[审批确认逻辑](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/approval/mod.rs#L928) 为签发凭据和判断能力集合而引用插件层，[插件执行器](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/plugins/executor.rs#L8) 又需要驱动接口。切断中间一段最合适。

- 将 [grant.rs](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/plugins/grant.rs#L30) 中的空集判定、子集比较、能力摘要与交集计算整理为仅依赖契约类型的纯函数。审批与安装共用，不改集合语义。
- 将 `OwnerApproval` 和非空凭据签发放在审批模块，字段与非空构造只对审批内部可见。插件侧仅消费 `permits`、`isConfirmed` 等查询。迁移 `recordGrant` 中直接读取私有字段的代码。零能力凭据仍不能授权非空集合。
- 插件侧保留制品版本、摘要匹配、授予记录的读写与撤回。安装后换版本、换内容、取消确认和空能力安装结果必须与原版一致。禁止为消除依赖扩大构造器可见性。

## 6　D　按业务职责减轻 Runtime

这里按可独立迁移的对象推进。先迁移纯判断，再迁移有状态的存储。每行都是一项独立变更，只有对应行为对照通过才移除旧入口。

| 编号 | 现状与迁移 | 完成条件 |
|---|---|---|
| D1 请求上下文 | [dispatch.rs](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/dispatch.rs#L19) 中的 `RequestSource`、`RequestContext`、`LocaleService` 放到独立的请求类型模块。构造权限保持原可见性。将依赖 `TurnError` 和 HTTP Response 的 `error()` 留在适配层 | `turn`、`management` 不再引用 dispatch。Local、Relay、Paired 的归属和错误翻译不变。`localDesktopPage` 只筛选优化资格 |
| D2 标识和启用状态 | [isBotStoreId](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/bot/registry.rs#L139) 与已有 storeId 创建逻辑归到同一个身份模块。[isHarnessEnabled](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/workbench.rs#L338) 和必要的设置指针读取变成产品状态查询，供工具发现、执行、审批和 Toolkit 复用 | `memory`、`builtinTools`、`harnessToolkit` 不再直接引用 routes。保留原 UUID 判定、缺省设置语义和编译 feature。不能把 UI 隐藏等同于全面禁用后端服务 |
| D3 文本用量 | 从 [routes/usage.rs](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/usage.rs#L50) 提取账本、计价与读写。HTTP 层保留参数、调用者校验、状态码和响应。保留现有写队列、锁内读改写、原子替换和异步记账 | `model` 不引用 routes。坏账本不覆盖，已计价零元与未计价有区别，缓存读写、跨日及并发记账一致 |
| D4 设置 | [SettingsStore](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/settings/store.rs#L172) 和 StoreError 移到实例设置模块。将 `cleanNodeMenu` 的业务调用留在适配器，用现有 `updateIf` 在锁内应用。设备保密与受限字段仍在请求校验处处理 | 全仓只有一份 settings 写者。插件配置与普通设置交错保存都保留，不在锁外读出整份旧配置重写 |
| D5 远控 | [manager.rs](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/remoteDesktop/manager.rs#L595) 只用 Shell 激活窗口，传入窄回调。设备 ID 复用唯一[解析实现](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/routes/mobileLink/identity.rs#L186)，从装配端注入，保留阻塞线程与懒缓存 | `remoteDesktop` 不引用 routes。原设备 ID 稳定，窗口激活时机、批准、取消及关闭顺序不变。独立产品不引入远控依赖 |
| D6 模型与记忆 | [model/embedding.rs](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/model/embedding.rs#L20) 把记忆库配置读取、失败降级和后台索引调度交回记忆侧。模型侧只接收已选模型和输入，返回向量或模型错误。由记忆侧适配现有 `MemoryEmbedder`，不公开凭据或内部 provider 对象 | `model` 不再引用 memory。远端不能改用本机自定义向量服务，索引前后核对租约，旧整理结果不覆盖新记忆。Science 的向量调用不受影响 |
| D7 插件元数据 | [installer](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/plugins/installer.rs#L2373) 依赖路由 manifest 的命名和版本函数。提取解析与校验到插件模块，原版严格解析仍共用同一实现，路由负责把错误转成响应 | 不再从安装器导入路由 parser。有效包、非法版本、旧包、退役名的结果一致。后台插件的续跑和入站接口在第四、五批拆分 |

**D3 的隐藏依赖**　用量账本还调用 [media/validation 的价格判断](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/media/validation.rs#L333) 和 [media/storage 的原子写](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/crates/codaRuntime/src/media/storage.rs#L545)。前者可抽共享价格判断。后者先确认能复用 codaCore 已有写入原语，特别注意持有 WriteQueue 后不能再次申请同一把互斥锁。无法等价复用时保留薄适配，单列该依赖。不能只把 `model → routes` 改成 `model → usage → media → routes` 就宣布完成。

**什么时候继续拆**　完成一轮后复盘三类真实改动。新增工具不应改驱动，新增日志解析不应改连接生命周期，修改账本持久化不应改模型传输。若仍需跨层修改，先定位泄漏的类型或状态。只有候选模块可以独立编译、依赖方向稳定且实际复用或构建数据支持时，才考虑新 crate。当前不建议把所有产品能力下沉到 Core。

## 7　实施顺序、回退和验收

### 分批交付

A、B、K、D 对应宿主、Harness、内核与工具、Runtime 业务四个方向。下表记录立项时的依赖顺序，分支实现与验收进度见上方各批记录。

| 顺序 | 独立交付项 | 前置关系与冲突范围 |
|---|---|---|
| 0 | 固定基线、记录功能样本与失败样本 | 核对两条分支的重叠改动。所有对比使用相同构建档和同一组脱敏输入 |
| 1 | A1 回调、A2 路由、A3 群聊依次提交。B1 导航修正与提取分开提交 | A 线共享 desktop、dispatch 和两端装配入口，依次进行。B1 可与 A 线并行 |
| 2 | K1 双读收口、B2 页面状态拆分、B3 供应商历史提取 | 先确认双读和尾部修复合流。B2 在 B1 后进行。B3 只改后端解析时可独立交付 |
| 3 | A4 媒体实例、K2 保留名、K3 策略数据、K4 能力确认 | A4 与 K2 都碰工具发现，逐项合入。K4 不与其他审批行为改动混合 |
| 4 | D1–D3 先做，D4–D7 按接下来的业务改动逐项实施 | D1 避开 A3，D2 避开 K1，D4 在 A4 后，D6 在 D3 后。每项完成后复扫目标边 |

**第一个可发布节点**是 A1–A3 和 B1 分别验收通过。无需等待其余结构迁移。若只能投入一名开发者，先修 B1 的可复现行为，再做 A1–A3，然后按上表推进。这里按依赖排顺序，未估算缺少团队数据支持的工期。

### 验收矩阵

| 场景 | 操作与观察 | 拒绝放行的结果 |
|---|---|---|
| 同进程生命周期 | 建议 Android 首轮做 20 次启停，穿插启动取消、首次打开群聊前退出、旧回调晚到。桌面另验普通退出与更新换包 | 旧对象仍由已知强环持有，旧实例能提交、抢写端口或影响新实例。不能只看 RSS 判定释放 |
| 群聊并发 | 发送与关闭同时发生，成员执行中退出、超时后迟到、关闭时重命名、再次打开同房间 | 停服后新建房间、旧写者晚写、活动会话可被覆盖、出现第二个写者 |
| 工程和历史 | 对照 B1 两种时序，再加入 A→B→A、取消离开、预取晚回、分屏独立窗口及未保存编辑 | 错会话、残留意图、草稿丢失、跨项目未读或重复订阅 |
| 外部内核 | Agy、Dsh、合流后的 Codex、远端 TUI 分别测首次进入、重开、同 ID 切换、运行中断连、关闭 | 不需要的进程启动、历史串台、旧通知污染、重复授权卡或孤立子进程 |
| 授权与工具 | 普通调用、同名非内置工具、只读裁剪、禁用模块、退役 ID、插件换版本，再比较本机、配对与接力 | 额外导出、扩大权限、变更确认次数、绕过待审指令或失租后继续执行 |
| 会话恢复 | 在意图已写、派发已记、结果未写、结果已落盘四个位置中断。测写入冲突、超窗、追加失败、分叉和目标续跑 | 重复执行、凭占位结果解除核实、改变其他分支、重复计费或恢复时静默吞错 |
| 媒体与设置 | 只用隔离样本，测试旧任务恢复查询、取消、连续改两个设置键、损坏账本、未定价用量 | 重新触发付费生成、双写、旧配置覆盖、把未知价格展示成免费 |

**验证环境**　遵循 [codabot 检查边界](https://github.com/ZASENJC/codabot/blob/219a923126a3b989bb5c694279333ff4cf87cd67/AGENTS.md#L198)，行为验证交给仓库外软测与隔离副本。使用调试器、现有诊断和进程句柄观察对象与任务回收，找不到观察证据就标记未验证。不要为本方案在业务仓新增测试专用导出、自检脚本或发布门禁。不能用真实用户数据做断电或回退实验。

**构建选择**　实施时对受影响组合运行现有检查。默认工作区检查不能代替独立 feature 构建。以下列出可选命令，实际执行情况见 [PR #110](https://github.com/ZASENJC/codabot/pull/110)。

```powershell
# 在 codabot 根目录，按本批触及范围选用
cargo check --workspace --locked
cargo clippy --locked -p coda-runtime
cargo check --locked -p coda-runtime --no-default-features
cargo check --locked -p coda-runtime --no-default-features --features news
cargo check --locked -p coda-desktop --no-default-features --features product-bot
cargo check --locked -p coda-desktop --no-default-features --features product-work
cargo check --locked -p coda-desktop --no-default-features --features product-harness
cargo check --locked -p coda-desktop --no-default-features --features product-science
bun run typecheck
```

涉及 Android 或 iOS 的交付另走现有对应平台构建与实机流程。若确需变更嵌入协议，在 codacli 仓独立运行其现有检查与测试，再更新宿主锁定版本。仅调整 K1 检索参数不需要修改上游协议。对外路由、宿主版本与 C1–C4 形状本轮均计划保持不变，如必须变更，单独做契约兼容评审并同步对应规范。

### 性能与维护成本怎么量

| 目标 | 基线与采集办法 | 判断方法 |
|---|---|---|
| 回收可靠 | 每轮记录旧实例、后台任务、子进程、打开句柄和稳定后的内存。区分启动预热与反复启停 | 已知强环为零，无旧实例晚写。内存仅作趋势证据，结合对象保留链定位 |
| 切换速度 | 按首次打开与已缓存分为两组，从接受选择到目标会话可交互，记录请求数、历史读取次数和耗时 | 同目标不并发重复加载。对照同设备同项目的中位数与 P95，样本不足时保留逐次数据 |
| 双读收益 | 同一源码树、相同检索对、相同冷热缓存条件下对照串行与并发，计总时长、取消到退出、峰值内存 | 回执和权限先完全对齐。仅在能稳定缩短耗时且不拖慢取消时保留优化，不能以更大并发掩盖慢查询 |
| 构建收益 | 同一平台、编译器、锁文件、feature 和缓存条件，对照改动 DTO、页面、执行器后的增量编译时间 | 未测得收益前不以拆 crate 作为性能结论。记录编译波动范围与重编译包 |
| 修改范围 | 每批复扫目标边并列出新引入的边，抽查同类需求要修改多少个职责不同的模块 | 反向引用归零的同时检查是否绕道新模块。不能通过改名、统一门面或隐藏导入达标 |

### 统一回退约定

每个提交只做一次行为修正或一次等价迁移，记录基线提交、构建档、实测场景、未验项和回退点。禁止在迁移期双写会话、任务、账本或设置。只读计算可离线对照，写入与外部动作只走一条路径。出问题先停止受影响的新请求并保留原始记录，按相反依赖顺序撤回该项代码。已经发生的外部操作必须核实，不得靠重新执行恢复状态。

**阶段结束条件**　首批关闭三条已知强引用路径，且两种导航时序有可复核结果。第 2–3 批验证内核未增产品策略、工具身份没有提升权限、页面只有一个导航写入点。第 4 批用真实需求复核修改范围，再决定是否继续拆分。到达这些条件后可以暂停专项重构，余项随功能变更推进。
