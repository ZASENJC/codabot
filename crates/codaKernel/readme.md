# coda-kernel

Tauri 主进程通过本 crate 链接 codacli 的 `coda::EmbeddedEngine`。`Cargo.toml` 对 `coda` 和 `coda-protocol` 固定同一提交，`coda` 关闭默认特性。独立 CLI 的 SQLite、终端审批和凭据存储由独立产品使用。桌面宿主（`crates/codaRuntime`）负责模型选择、权限、存储与回合事件流。

当前 Cargo 依赖从公开 fork `ZASENJC/NoHumanCode` 的 `feat/embedded-kernel-s6` 取得，固定于 `c4110f14de1daf4968206d3e04162fb06fcf4cdb`：上游 s6 集成线 `d8227c60`，加上嵌入线的 5 个提交（回合输入队列、逐请求工具声明、生成预检前的压缩决策、中止持久化与工具参数校验），再加上 `coda::media` 媒体引擎导出和 codaKernel/1.1 媒体引用块。[上游合并请求](https://github.com/Waitforw1nd/codacli/pull/1)仍是旧线 `b64bbbcc`，合并后，将两个依赖一起改回 `Waitforw1nd/codacli`（原名 NoHumanCode）并更新根锁文件。若上游采用 squash 合并，两者的 `rev` 都要改为合并后经验证的完整 SHA。

## 媒体引用块（codaKernel/1.1）

内核的 `Content`/`Block` 有 `Audio`、`Video`、`Resource` 三种块，只带工作区相对路径与元数据，不内联字节。契约 `KernelContent` 增加同名的 `audio`、`video`、`resource`（`path`、`mimeType` 等），会话存档写 codaKernel/1.1 形状。protocol 与 core 两侧的 JSON 形状不同（protocol 是外部标签与蛇形字段，core 是 `type` 标签与 `mimeType`、`durationMs`），映射集中在 `media.rs`，存档行经内核的 `core_content`/`core_block` 生成。

- **发给上游**：目录只声明 `vision`，本仓库也没有音视频的上游格式，所以三种块一律用 `format_media_placeholder` 投影成占位文本，例如 `[audio: clips/a.wav (audio/wav, 1500ms, intro)]`。预算按 s6 估算：音频 1600 字符、视频 3200、资源 128 + 路径长度。
- **路径校验**：进程内嵌入时内核不核对路径，宿主在五个来源核对。先用 `validate_media_path` 检查形式，再按工作区边界检查：已存在的部分取真实路径比较，挡住经符号链接越界，悬空链接直接拒绝。五个来源分别是：用户输入（`Kernel::run`）、插话与其余待提交消息（`Store::append`，宿主补写插话时也核对）、工具结果（`CheckedTools` 包住所有工具宿主，进度与终态都核对）、模型回复的助手块（`Store::complete`）、读回的会话历史（`Store::load`）。宿主的逐请求覆盖替换工具正文时同样核对。非法时返回 `INVALID_MEDIA_PATH`，不修正。
- **离线 Responses**：直连自定义供应商时，请求体补 `prompt_cache_key`（不超过 64 字符原样使用，过长取 SHA-256 摘要，同一会话同一个键），并带 `X-Session-ID`。在线网关按 `x-coda-session-id` 自己补，这里不重复补。
- **离线 Anthropic Messages**：直连自定义供应商时加块级 `cache_control`（5 分钟）：系统提示（没有时为最后一个工具）一个，请求带工具或已有助手回合时，最新一条消息的最后一个可缓存块再加一个（跳过思考块与空文本），每个请求不超过两个。不带工具的单轮请求（如压缩摘要）只标系统提示。在线网关的请求不加。命中情况见会话用量里的缓存读写。

## C3 v2 文件

`SessionFile::read(BufRead)` 逐行验证 UTF-8、LF（兼容 CRLF）、JSON、引用、父链和 Unicode 纯量。`header()`、`entries()` 保留原始行及插入顺序。`branch(Some(id))` 返回选定祖先链，`branch(None)` 选择最后插入的行。`new`、`append`、`write` 只接受 v2；可无损解析的 v1 提供只读视图。孤立代理码分别报 `C3_INVALID_IDENTIFIER` 或 `C3_INVALID_CONTENT`。自由 JSON 的嵌套深度不改变格式版本。

`Kernel::new(workspace, files, model, tools)` 接受受限的 `ScopedFiles` 和两个宿主回调。`createSession`、`resumeSession` 在 blocking worker 中操作已授权会话子目录。`resumeMemory` 和 `memorySnapshot` 供跨回合的临时会话传递原始 C3；`selectRoot` 从显式空 leaf 分岔。单个会话上限 128 MiB。

`SessionStore::append` 在同一事务中校验期望 leaf、验证整批新行并按原文件 SHA-256 执行 Atomic CAS。B2 租约和统一 WriteQueue 同时有效。失败的提交保留原 leaf、原文件及其他分支。

## 模型、工具与取消

- `run` 将 C3 的模型、system prompt、输入、思考档位和预算交给 `EmbeddedEngine`。每轮先做 B4 本地预检，在线绑定账号租户与 epoch，离线绑定宿主核准的 `customProviderId` 和本机访问权限。`transport` 通过本代 Rust Router 调用现有模型代理，凭据在 Rust 侧注入。代理返回非 2xx 时，`proxyFailureStatus` / `proxyFailureDetail` 与 `preflightFailure` 保留状态码、错误码（错误体缺失时取 `error.details[].reason` 或响应头 `x-coda-model-error-code`）、`Retry-After` 秒数与免扣费标记（`x-coda-no-charge` 等响应头或错误体 `no_charge`）供宿主透传；脱敏后的提示正文只在 4xx 与非 502 的 5xx `upstream_error` 时保留，其余 5xx 只暴露状态码。支持 Chat Completions、Anthropic Messages 和 OpenAI Responses。Responses 使用 `store: false`、历史输入项和 `function_call_output`，按输出序号解析文本与思考增量，收到完整成功终态后才交付工具参数与用量。同一工具续轮仅携回包含非空 `encrypted_content` 的加密思考项。编码助手历史时过滤空文本块，若移除思考块后助手消息无任何内容块或工具调用则补入占位文本。三种协议共用取消通道、300 秒流帧空闲超时与 60 分钟单次流总时长上限，并经 `transportFailureKind` 区分空闲超时、总超时、输出截断、拒绝生成等传输终态；尚未向调用方输出任何增量前遇到瞬时 HTTP 错误（429/500/502/503/504/529，不含代理本地确定性拒绝）、连接/超时断流或首个增量前的 `overloaded_error`/`rate_limit` 流错误时，按 1s/2s/4s 加抖动（遵守 `Retry-After` 上限 30s）最多重试 3 次并每次更换请求 ID 与幂等键，已输出增量后中断或取消绝不重试。代理返回 4xx 或三协议流内错误匹配上下文超限时统一映射为 `MODEL_CONTEXT_LIMIT`。其他协议在请求前返回错误。
- 传输预检对消息按 pi 的 UTF-16 长度除以 4 向上取整，系统提示和工具声明一并计入。输出预算由剩余窗口和模型目录共同限定。Messages 的思考：Claude 4.6 及以后（含 5.x、Fable、Mythos，模型名可带供应商前缀与版本后缀）发 `thinking: {type: "adaptive"}` 加 `output_config.effort`（minimal/low→low、medium、high、xhigh、max/ultra→max；4.6 没有 xhigh，记为 max），4.7 起另带 `display: "summarized"` 以返回思考摘要，这些模型拒绝 `budget_tokens`；更早的 Claude 与走 Anthropic 协议的第三方模型沿用从输出中预留的 `budget_tokens`，并只在这时带 `interleaved-thinking` beta 头。`off` 不发思考参数，思考常开的新模型仍按其默认强度思考。序列化后的字节限制独立执行。
- 保留供应商 `magpie` 通过 `kind: "magpie"` 绑定宿主读取的当前桥接快照（`coda_core::modelProxy::MagpieBridge`）。B4 仅接收 Rust 进程内扩展提供的桥接配置，并复核模型、协议、本机访问权限与 HTTP(S) 回环地址。请求沿用产品 User-Agent、取消、响应脱敏和禁止重定向规则。每次模型请求前复核快照，凭据只用于此次授权。
- 桌面由 `crates/codaRuntime` 在进程内调用本 crate。每次对话出站前由宿主核对当前状态；宿主在活动历史上运行进度提示与裁剪投影（`crates/codaRuntime/src/context/projection.rs`），单次请求可按调用 ID 覆盖工具正文，覆盖目标须唯一且属于本次请求、C3 内容合法，并对副本重新预检（内核另限请求最多 4000 条消息）。原始工具输出和其他消息保持原样；实发仍要通过内核先对原请求执行的预检。模型先保存工具意图（`Store::complete` 仅审计媒体路径与工具名声明 `UNDECLARED_TOOL`），宿主在 `codaRuntime::driver::tools` 先校验参数 schema（不合规直接回传 `isError` 结果而不触发 `reviewToolCall` 或执行），再按会话、回合、调用 ID 审查并执行（`crates/codaRuntime/src/driver`），每个工具回报只对应本次请求。
- `run_with_input` 为每个运行创建 `TurnInput`，宿主插话队列（`crates/codaRuntime/src/steering.rs`）经它追加插话、群聊发言与报告。`inputDelivered` 在 C3 批量追加成功后通知宿主；运行解绑时先经 `take_unconfirmed()` 核对未确认批次，再由 `take_remaining()` 交还余项。自定义消息以 `customMessage` 保存名称、正文、显示标志与可选的 `details.value`，模型只读取正文。`setTools` 更新宿主的声明快照；内核在下一次请求前读取，新调用仍经宿主逐项审查。
- `abort(sessionId, runId)` 等待相应模型或工具收尾及存储提交。已提交用户消息的运行以 assistant 行保存中止内容，`metadata.kernel` 记录 `stopReason: "aborted"` 和 `runId`。历史回放使用内核生成的取消说明。工具批次先补齐已有调用 ID 的结果，再追加中止行。非进行中回合初始加载会话（`Store::load` 位于空闲态、独立压缩或未开始回合）若检测到分支末尾存在未闭环工具调用（含部分完成批次及尾随 `codaRuntimeContext`），会在校验既有媒体路径后以 SHA-256 CAS 只增不改追加合成中断 `toolResult` 行恢复会话可用性（回合进行中的二次加载绝不触发写盘）。断开页面订阅由宿主处理（`crates/codaRuntime/src/turn`）。
- 活动 run 的 `before_request` 向宿主询问阈值（`crates/codaRuntime/src/context`）。首个生成边界由轮前检查负责，工具与插话续轮刷新当前分支，把已选批但尚未落盘的输入计入估算。`purpose: Compaction` 的请求沿用回合的 `run_id`、模型和预算，单独记录摘要用量；CAS 成功后重载分支并重新读取工具声明。C3 压缩事件保留 `active`，私有结束帧另带完成、取消或失败状态。仅成功时从新 C3 压缩行读取摘要并通知宿主。
- `compact` 使用选定分支做一次无工具的全量摘要。成功后 `firstKeptEntryId` 指向新摘要本身，旧行、其他分支及宿主 metadata 仍在原文件中。轮前阈值、轮内触发时机与工具输出裁剪见[记忆与上下文](../../docs/memoryAndContext.md)。

## 使用范围

Tauri 桌面对话统一使用 codacli。自定义模型与 Magpie 模型按目录声明的 `vision` 处理图片。账号模型沿用网关调用，由上游判断能否接收图片。用户消息与工具结果中的图片每张估算为 1200 token。宿主（`crates/codaRuntime/src/context/attachment.rs`）按 C3 历史中的引用读取附件、缩放图片，并按预算卸载较早的图片，保存 `codaImageOffload` 供续聊时使用。内联图片上限 20 MiB，模型请求总上限 32 MiB。

宿主负责旧 pi 会话的无损转换、设备来源核对与权限审查。转换成功后，历史中的分段系统提示和工具声明留作归档，发给模型的是本轮提示词与有效工具。压缩摘要使用 `<summary>` 包装。旧会话的转换、只读条件与安装版验证见[产品路线第 7.4 节](../../docs/productFamily.md#74-m4替换-pi)。
