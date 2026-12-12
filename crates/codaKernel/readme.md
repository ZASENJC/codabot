# coda-kernel

Tauri 主进程通过本 crate 链接 codacli 的 `coda::EmbeddedEngine`。`Cargo.toml` 对 `coda` 和 `coda-protocol` 固定同一提交，`coda` 关闭默认特性。独立 CLI 的 SQLite、终端审批和凭据存储由独立产品使用。桌面宿主（`crates/codaRuntime`）负责模型选择、权限、存储与回合事件流。

当前 Cargo 依赖来自 [Waitforw1nd/codacli](https://github.com/Waitforw1nd/codacli) 的 `feat/embedded-read-pairs` 分支，固定于 `2381563d8a675c12f0bf6eba01a55216acf8a7c0`。该提交保留嵌入接口与 codaKernel/1.1 媒体引用块，并支持宿主按需并发执行成对的只读工具。升级时同步更新两个依赖的 `rev` 和根 `Cargo.lock`。

## 媒体引用块（codaKernel/1.1）

内核的 `Content`/`Block` 有 `Audio`、`Video`、`Resource` 三种块，只带工作区相对路径与元数据，不内联字节。契约 `KernelContent` 增加同名的 `audio`、`video`、`resource`（`path`、`mimeType` 等），会话存档写 codaKernel/1.1 形状。protocol 与 core 两侧的 JSON 形状不同（protocol 是外部标签与蛇形字段，core 是 `type` 标签与 `mimeType`、`durationMs`），映射集中在 `media.rs`，存档行经内核的 `core_content`/`core_block` 生成。

- **发给上游**：目录只声明 `vision`，本仓库也没有音视频的上游格式，所以三种块一律用 `format_media_placeholder` 投影成占位文本，例如 `[audio: clips/a.wav (audio/wav, 1500ms, intro)]`。预算按 s6 估算：音频 1600 字符、视频 3200、资源 128 + 路径长度。
- **路径校验**：进程内嵌入时内核不核对路径，宿主在五个来源核对。先用 `validate_media_path` 检查形式，再按工作区边界检查：已存在的部分取真实路径比较，挡住经符号链接越界，悬空链接直接拒绝。五个来源分别是：用户输入（`Kernel::run`）、插话与其余待提交消息（`Store::append`，宿主补写插话时也核对）、工具结果（`CheckedTools` 包住所有工具宿主，进度与终态都核对）、模型回复的助手块（`Store::complete`）、读回的会话历史（`Store::load`）。宿主的逐请求覆盖替换工具正文时同样核对。非法时返回 `INVALID_MEDIA_PATH`，不修正。
- **离线 Responses**：直连自定义供应商时，请求体补 `prompt_cache_key`（不超过 64 字符原样使用，过长取 SHA-256 摘要，同一会话同一个键），并带 `X-Session-ID`。在线网关按 `x-coda-session-id` 自己补，这里不重复补。
- 直连自定义供应商（含 Magpie）的 **Anthropic Messages** 请求用块级 `cache_control` 标记系统提示，系统提示为空时改标最后一个工具。普通生成带工具或已有助手历史时，再标最新消息的最后一个可缓存块，跳过思考块与空文本。压缩请求即使带助手历史也只标固定前缀。在线网关请求由网关自行处理。

## C3 v2 文件

`SessionFile::read(BufRead)` 逐行验证 UTF-8、LF（兼容 CRLF）、JSON、引用、父链和 Unicode 纯量。`header()`、`entries()` 保留原始行及插入顺序。`branch(Some(id))` 返回选定祖先链，`branch(None)` 选择最后插入的行。`new`、`append`、`write` 只接受 v2；可无损解析的 v1 提供只读视图。孤立代理码分别报 `C3_INVALID_IDENTIFIER` 或 `C3_INVALID_CONTENT`。自由 JSON 的嵌套深度不改变格式版本。

`Kernel::new(workspace, files, model, tools)` 接受受限的 `ScopedFiles` 和两个宿主回调。`createSession`、`resumeSession` 在 blocking worker 中操作已授权会话子目录。`resumeMemory` 和 `memorySnapshot` 供跨回合的临时会话传递原始 C3；`selectRoot` 从显式空 leaf 分岔。单个会话上限 128 MiB。

`SessionStore::append` 在记录锁内核对期望 leaf、验证整批新行，并为宿主行、重发回滚锚点和中断核实决议保留空间。整批保存成功才发布新 leaf 与工具意图。普通磁盘会话沿用主件 SHA-256 原子 CAS。

受管大历史磁盘回合由宿主在 `resumeLocked` 并选好分支后绑定 `HistoryWriter`。原生提交和 `publishHost` 在同一把记录锁下调用写者，由宿主持有会话占用并核对租约、主件与日志版本。`diskRevision` 始终返回物理主件摘要。`historySnapshot` 只含原生树，活动视图由宿主接上宿主行。`closeHistory` 返回原生末叶和已合并宿主行的主件，宿主据此选择最终叶。日志与回退流程见 [codaRuntime](../codaRuntime/readme.md)。

运行中追加失败时，宿主按当次运行还原已知存储错误码（大小上限、版本冲突、失租、权限、磁盘空间或写入错误），其他原因保留 `SESSION_APPEND`。输入批次保存失败时该批未发送给模型；工具结果保存失败时操作可能已生效，需先核实实际结果，不自动重放工具。错误提示不包含文件路径、工具参数或底层错误正文。

在宿主启用中断核实的回合中，`Kernel::prepareDispatch` 核对当前运行、刚提交的助手意图及其中唯一匹配的调用 ID、工具名和原始参数。宿主先持久化 `codaToolStart`，再交给执行器。内核用本次派发凭据写入 `toolResult.metadata.kernel.intentId` 与 `outcome`。已收到并通过媒体检查的权威回执记为 `completed`，确定未派发记为 `notDispatched`，执行后取消、超时或回执不明记为 `unknown`。仅前两种状态且回执提交成功才自动解除限制。工具提供的 `details`、错误标志和文本均不能确认执行状态。核实与恢复规则见[会话目标设计](../../docs/sessionGoalDesign.md)。

空闲态、新回合首次加载和独立压缩时，`Store::load` 核对所选分支的有效历史。若仅末批工具调用缺少结果，按原调用顺序以一次原子提交补写缺失的 `toolResult`，标记 `isError: true` 和 `metadata.kernel.outcome = unknown` 并提示操作可能已执行、需先核实。已有结果不改写，尾随的 `codaRuntimeContext` 重新追加到结果之后，历史仍只投影最新一条。调用 ID 重复或空白、名称不符、历史中间断裂、末批意图被编辑或回执被隐藏时不补写。轮内重载不触发恢复，正常取消沿用内核收尾流程。

## 模型、工具与取消

- `run` 将 C3 的模型、system prompt、输入、思考档位和预算交给 `EmbeddedEngine`。每轮先做 B4 本地预检，在线绑定账号租户与 epoch，离线绑定宿主核准的 `customProviderId` 和本机访问权限。`transport` 通过本代 Rust Router 调用现有模型代理，凭据在 Rust 侧注入。代理返回非 2xx 时，`proxyFailureStatus` / `proxyFailureDetail` 与 `preflightFailure` 保留状态码、错误码（错误体缺失时取 `error.details[].reason` 或响应头 `x-coda-model-error-code`）、`Retry-After` 秒数与免扣费标记（`x-coda-no-charge` 等响应头或错误体 `no_charge`）供宿主透传；脱敏后的提示正文只在 4xx 与非 502 的 5xx `upstream_error` 时保留，其余 5xx 只暴露状态码。支持 Chat Completions、Anthropic Messages 和 OpenAI Responses。Responses 使用 `store: false`、历史输入项和 `function_call_output`，按输出序号解析文本与思考增量，收到完整成功终态后才交付工具参数与用量。同一工具续轮仅携回包含非空 `encrypted_content` 的加密思考项。编码助手历史时过滤空文本块，若移除思考块后助手消息无任何内容块或工具调用则补入占位文本。三种协议共用取消通道、300 秒流帧空闲超时与 60 分钟单次流总时长上限，并经 `transportFailureKind` 区分空闲超时、总超时、输出截断、拒绝生成等传输终态；尚未向调用方输出任何增量前遇到瞬时 HTTP 错误（429/500/502/503/504/529，不含代理本地确定性拒绝）、连接/超时断流或首个增量前的 `overloaded_error`/`rate_limit` 流错误时，按 1s/2s/4s 加抖动（遵守 `Retry-After` 上限 30s）最多重试 3 次并每次更换请求 ID 与幂等键，已输出增量后中断或取消绝不重试。代理返回 4xx 或三协议流内错误匹配上下文超限时统一映射为 `MODEL_CONTEXT_LIMIT`。其他协议在请求前返回错误。
- 输出预算由剩余窗口和模型目录共同限定。Messages 的思考：Claude 4.6 及以后（含 5.x、Fable、Mythos，模型名可带供应商前缀与版本后缀）发 `thinking: {type: "adaptive"}` 加 `output_config.effort`（minimal/low→low、medium、high、xhigh、max/ultra→max；4.6 没有 xhigh，记为 max），4.7 起另带 `display: "summarized"` 以返回思考摘要，这些模型拒绝 `budget_tokens`；更早的 Claude 与走 Anthropic 协议的第三方模型沿用从输出中预留的 `budget_tokens`，并只在这时带 `interleaved-thinking` beta 头。`off` 不发思考参数，思考常开的新模型仍按其默认强度思考。序列化后的字节限制独立执行。
- 传输预检按消息逐条计算 UTF-16 单元数除以 4 的上取整，另计系统提示和工具声明。原生 codacli 的生成和摘要请求由宿主 `RequestBoundary` 调用 `transport/budget.rs`。先预检原请求。上下文、Responses 最低输出或固定 Messages 思考预算不足时可用缩短后的副本复检。摘要请求超出字节上限时也可继续缩短合格的旧回执。授权、协议、媒体、消息数量及实发字节限制照常执行。
- 宿主投影完毕后重新分配工具输出额度。仅摘录按唯一调用 ID 和名称配对的成功纯文本，保留首尾和省略量。结构化回执、错误、审批、签名和媒体引用均保留。额度规则见[记忆与上下文](../../docs/memoryAndContext.md)。实发前复核授权，同一份请求完成估算、协议校验与序列化，消息数组按所有权移入 JSON。其他直接使用模型传输的调用方不启用这项预算。
- 保留供应商 `magpie` 通过 `kind: "magpie"` 绑定宿主读取的当前桥接快照（`coda_core::modelProxy::MagpieBridge`）。B4 仅接收 Rust 进程内扩展提供的桥接配置，并复核模型、协议、本机访问权限与 HTTP(S) 回环地址。请求沿用产品 User-Agent、取消、响应脱敏和禁止重定向规则。每次模型请求前复核快照，凭据只用于此次授权。
- 桌面由 `crates/codaRuntime` 在进程内调用本 crate。每次对话出站前由宿主核对当前状态；宿主在活动历史上运行进度提示与裁剪投影（`crates/codaRuntime/src/context/projection.rs`），单次请求可按调用 ID 覆盖工具正文，覆盖目标须唯一且属于本次请求、C3 内容合法。原始工具输出和其他消息保持原样。模型先保存工具意图（`Store::complete` 仅审计媒体路径与工具名声明 `UNDECLARED_TOOL`），宿主在 `codaRuntime::driver::tools` 先校验参数 schema（不合规直接回传 `isError` 结果而不触发 `reviewToolCall` 或执行），再按会话、回合、调用 ID 审查并执行（`crates/codaRuntime/src/driver`），每个工具回报只对应本次请求。
- `ToolHost` 默认串行。桌面本机主人发起的 Harness 顶层交互回合可为同批相邻的两项原生 `glob`、`grep` 启用 `can_read_pair`。任一项未通过参数校验时沿用串行错误回执。引擎按原序逐项审查，宿主在 `execute_read_pair` 中核对两项一次性许可、目录修订、路径和租约，只让文件检索并发。带污点、需交互、显式访问会话等内部目录或来源不明的调用保持串行。取消时等待读取线程退出。宿主按序调用 `finish` 登记指纹，经 `CheckedTools` 校验媒体后由引擎逐项保存并发布事件。前项保存失败时不结算下一项。已派发的调用不回退重跑。
- `run_with_input` 为每个运行创建 `TurnInput`，宿主插话队列（`crates/codaRuntime/src/steering.rs`）经它追加插话、群聊发言与报告。`inputDelivered` 在 C3 批量追加成功后通知宿主；运行解绑时先经 `take_unconfirmed()` 核对未确认批次，再由 `take_remaining()` 交还余项。自定义消息以 `customMessage` 保存名称、正文、显示标志与可选的 `details.value`，模型只读取正文。`setTools` 更新宿主的声明快照；内核在下一次请求前读取，新调用仍经宿主逐项审查。
- `abort(sessionId, runId)` 等待相应模型或工具收尾及存储提交。已提交用户消息的运行以 assistant 行保存中止内容，`metadata.kernel` 记录 `stopReason: "aborted"` 和 `runId`。历史回放使用内核生成的取消说明。工具批次先补齐已有调用 ID 的结果，再追加中止行。断开页面订阅由宿主处理（`crates/codaRuntime/src/turn`）。
- 活动 run 的 `before_request` 向宿主询问阈值（`crates/codaRuntime/src/context`）。首轮 token 阈值由轮前检查负责，工具与插话续轮刷新当前分支，把已选批但尚未落盘的输入计入估算。启用压缩时，首轮与续轮生成请求达到 3,800 条消息就会触发压缩。仅已提交历史进入摘要，待提交输入在压缩后接回。摘要指令本身占一条，生成或摘要请求超过 4,000 条时返回 `MODEL_MESSAGE_LIMIT`，提示从较早消息分支继续或新建对话，保留原始历史。
- `purpose: Compaction` 的请求沿用回合的 `run_id`、模型和预算，单独记录摘要用量。轮内摘要按投影位置和内容核对并排除本轮的 `codaRuntimeContext` 快照，保留同文用户消息。CAS 成功后重载分支，在本轮内存中接回原快照并重新读取工具声明。C3 压缩事件保留 `active`，私有结束帧另带完成、取消或失败状态。仅成功时从新 C3 压缩行读取摘要并通知宿主。
- `compact` 使用选定分支做一次无工具的全量摘要。成功后 `firstKeptEntryId` 指向新摘要本身，旧行、其他分支及宿主 metadata 仍在原文件中。启用自动压缩时，宿主仅在本次生成的 `PromptScope` 内保留当前会话的最新有效运行快照。独立摘要不接收快照，轮前压缩或首发超窗后重试仅在新投影缺失时接回一次。手动独立压缩不建立该作用域。轮前阈值、轮内触发时机与工具输出裁剪见[记忆与上下文](../../docs/memoryAndContext.md)。

## 使用范围

Tauri 桌面对话统一使用 codacli。自定义模型与 Magpie 模型按目录声明的 `vision` 处理图片。账号模型沿用网关调用，由上游判断能否接收图片。用户消息与工具结果中的图片每张估算为 1200 token。宿主（`crates/codaRuntime/src/context/attachment.rs`）按 C3 历史中的引用读取附件、缩放图片，并按预算卸载较早的图片，保存 `codaImageOffload` 供续聊时使用。内联图片上限 20 MiB，模型请求总上限 32 MiB。

宿主负责旧 pi 会话的无损转换、设备来源核对与权限审查。转换成功后，历史中的分段系统提示和工具声明留作归档，发给模型的是本轮提示词与有效工具。压缩摘要使用 `<summary>` 包装。旧会话的转换、只读条件与安装版验证见[产品路线第 7.4 节](../../docs/productFamily.md#74-m4替换-pi)。
