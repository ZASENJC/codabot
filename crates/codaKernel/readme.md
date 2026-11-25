# coda-kernel

Tauri 主进程通过本 crate 链接 NoHumanCode 的 `coda::EmbeddedEngine`。`Cargo.toml` 对 `coda` 和 `coda-protocol` 固定同一提交，`coda` 关闭默认特性。独立 CLI 的 SQLite、终端审批和凭据存储由独立产品使用。桌面宿主负责模型选择、权限、存储和向 Bun 转发回合事件。

当前 Cargo 依赖从公开 fork `ZASENJC/NoHumanCode` 取得，固定于 `b64bbbcc75ae1fdf660b02f26086570f9628a26e`（提供回合输入队列、逐请求工具声明及生成预检前的压缩决策）。上游合并后，将两个依赖一起改回 `Waitforw1nd/NoHumanCode` 并更新根锁文件。若上游采用 squash 合并，两者的 `rev` 都要改为合并后经验证的完整 SHA。[上游合并请求](https://github.com/Waitforw1nd/NoHumanCode/pull/1)

## C3 v2 文件

`SessionFile::read(BufRead)` 逐行验证 UTF-8、LF（兼容 CRLF）、JSON、引用、父链和 Unicode 纯量。`header()`、`entries()` 保留原始行及插入顺序。`branch(Some(id))` 返回选定祖先链，`branch(None)` 选择最后插入的行。`new`、`append`、`write` 只接受 v2；可无损解析的 v1 提供只读视图。孤立代理码分别报 `C3_INVALID_IDENTIFIER` 或 `C3_INVALID_CONTENT`。自由 JSON 的嵌套深度不改变格式版本。

`Kernel::new(workspace, files, model, tools)` 接受受限的 `ScopedFiles` 和两个宿主回调。`createSession`、`resumeSession` 在 blocking worker 中操作已授权会话子目录。`resumeMemory` 和 `memorySnapshot` 供跨回合的临时会话传递原始 C3；`selectRoot` 从显式空 leaf 分岔。单个会话上限 128 MiB。

`SessionStore::append` 在同一事务中校验期望 leaf、验证整批新行并按原文件 SHA-256 执行 Atomic CAS。B2 租约和统一 WriteQueue 同时有效；Bun 已持有会话锁时，经受信通道传入该异步作用域的队列 ID。失败的提交保留原 leaf、原文件及其他分支。

## 模型、工具与取消

- `run` 将 C3 的模型、system prompt、输入、思考档位和预算交给 `EmbeddedEngine`。每轮先做 B4 本地预检，在线绑定账号租户与 epoch，离线绑定宿主核准的 `customProviderId` 和本机访问权限。`transport` 通过本代 Rust Router 调用现有模型代理，凭据在 Rust 侧注入。支持 Chat Completions、Anthropic Messages 和 OpenAI Responses。Responses 使用 `store: false`、历史输入项和 `function_call_output`，按输出序号解析文本与思考增量，收到完整成功终态后才交付工具参数与用量。同一工具续轮携回本次运行的加密思考。三种协议共用取消通道。其他协议在请求前返回错误。
- 传输预检对消息按 pi 的 UTF-16 长度除以 4 向上取整，系统提示和工具声明一并计入。输出预算由剩余窗口和模型目录共同限定，Messages 的思考预算从输出中预留。序列化后的字节限制独立执行。
- 保留供应商 `magpie` 通过 `kind: "magpie"` 绑定 Bun 读取的当前桥接快照。B4 仅接收 Rust 进程内扩展提供的桥接配置，并复核模型、协议、本机访问权限与 HTTP(S) 回环地址。请求沿用产品 User-Agent、取消、响应脱敏和禁止重定向规则。每次模型请求前复核快照，凭据只用于此次授权。
- 桌面控制入口位于 `apps/desktop/shell/src/kernel`，与受监管的 Bun 进程共享本代回环代理和随机令牌。`run` 的 NDJSON 携带 C3 事件和宿主回调。每次对话出站前由 `beforeModel` 核对当前宿主状态。Bun 在活动历史上运行进度提示与裁剪投影，单次回复可携带按调用 ID 指定的工具正文覆盖。桌面外壳校验目标唯一且属于本次请求、C3 内容合法、最多 4000 项、每项最多 1024 个块、总字节受 32 MiB 限制，再对副本重新预检。原始工具输出和其他消息保持原样；实发仍要通过内核先对原请求执行的预检。模型先保存工具意图，Bun 再按会话、回合、调用 ID 审查并执行，每个工具回报只对应本次请求。
- `run_with_input` 为每个运行创建 `TurnInput`。回环接口 `enqueue`、`pending`、`clearQueue` 以会话句柄、会话 ID 与运行 ID 定位队列。`inputDelivered` 在 C3 批量追加成功后通知宿主，`clearQueue` 的终态模式从 `take_remaining()` 交还余项。自定义消息以 `customMessage` 保存名称、正文、显示标志与可选的 `details.value`，模型只读取正文。`setTools` 更新外壳的声明快照；内核在下一次请求前读取，新调用仍经宿主逐项审查。
- `abort(sessionId, runId)` 等待相应模型或工具收尾及存储提交。已提交用户消息的运行以 assistant 行保存中止内容，`metadata.kernel` 记录 `stopReason: "aborted"` 和 `runId`。历史回放使用内核生成的取消说明。工具批次先补齐已有调用 ID 的结果，再追加中止行。断开页面订阅由 Bun 处理。
- 活动 run 的 `before_request` 经同一代私有回调向 Bun 询问阈值。首个生成边界由轮前检查负责，工具与插话续轮刷新当前分支，把已选批但尚未落盘的输入计入估算。`purpose: Compaction` 的请求沿用回合的 `run_id`、模型和预算，单独记录摘要用量；CAS 成功后重载分支并重新读取工具声明。C3 压缩事件保留 `active`，私有结束帧另带完成、取消或失败状态。仅成功时从新 C3 压缩行读取摘要并通知宿主。
- `compact` 使用选定分支做一次无工具的全量摘要。成功后 `firstKeptEntryId` 指向新摘要本身，旧行、其他分支及宿主 metadata 仍在原文件中。pi 自动压缩触发点和最近原文保留策略另见[产品路线](../../docs/productFamily.md)。

## 使用范围

桌面设置缺省 `pi`。图像输入需由当前目录明确声明，Magpie 使用桥接快照的 `vision`。用户内容及工具结果的每张图片按 pi 估算为 1200 token。C3 工具行保存引用文本和宿主的分块引用。Bun 在逐请求覆盖中读取缩放后的附件，按预算卸载较早的图片并保存 `codaImageOffload`；重新打开与切回 pi 均读取同一引用。内联图片上限 20 MiB，模型请求总上限 32 MiB。账号目录待 SSO 登记图像能力，含图对话会在出站前提示切回 pi。已转换的 pi 分段系统提示与工具增删记录在 C3 v2 中原样保留。Coda 为 pi 强制本轮提示词并声明本轮有效工具，Rust 模型投影相应跳过旧 pi 系统消息及压缩快照中的系统头。压缩摘要按 pi 的 `<summary>` 包装投入后续模型请求。旧 pi 文件的无损转换、设备来源和权限策略由 Bun 宿主负责。入场验证与本阶段的产品验证分别记录在[产品路线第 7.3 节](../../docs/productFamily.md#73-m3codacli-融合接入)。
