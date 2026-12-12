# Coda Harness 问题修复计划（2026-12-10，规划中）

状态：规划中，立项分支 `plan/harnessFixes`。本文只列问题与修法方向，尚未实施；各条描述基于 `dev`（`d16738f2`）的源码只读审查（codacli 回合、ACP 接入、远程后端、远程前端、页面与 Git 五路），标注 P0 与部分 P1 的高危项已逐条对照源码核实，其余条目的机制有文件位置可查，执行前须先读代码复核。没有做过实机运行，各条的触发频率与上游接口行为凡标注「推测」的均未验证。

## 0. 执行规则（每个执行代理必读）

- 开工前读：`AGENTS.md`、`docs/docMap.md`，以及本工作流列出的 readme 与设计文档。规范与本计划冲突时以 `AGENTS.md` 为准，并在报告里说明。
- **范围**：只改本工作流「范围」内的文件；别的工作流的文件不碰。发现计划描述与代码不符、修复需要改 codacli 内核、或需要产品决策时，**跳过该条**，在报告里写明原因，不硬做。
- **风格**：Rust 函数与变量小驼峰；新文件名小驼峰；ACT 原则（最小 diff、修根因、不新增依赖与抽象；有意简化用 `ACT:` 注释标出上限）。不为修复引入新状态机、重试层等计划没写的机制。
- **不加测试**：不写任何测试模块、测试文件、自检脚本（AGENTS.md「测试与检查边界」）。
- **文档同步**：行为或契约有变时，同一提交里更新受影响的 readme 与设计文档（各条列了主要文档，以 `docs/docMap.md` 为准补齐）。
- **提交**：每条（或同一机制的几条）单独提交到当前分支。标题 `type(scope): 摘要`（如 `fix(harness): …`），正文写简短中文：具体行为变化、实际验证、已知限制。**不署任何 agent 或模型名，不加 Co-Authored-By 行**（公开仓库规则）。只用 `git add <具体文件>`，禁止 `git add -A` / `git add .`，不提交仓库外的本地文件；推送由维护者决定；不回退或覆盖不是你写的改动。
- **验证**（每次提交前）：
  - Rust：`cargo fmt -p <crate>`（`coda-harness` 例外，见下）；`cargo check --workspace --locked`；`cargo clippy -p <crate> --locked`，本 crate 不得有新警告（`coda-core` 的 2 条既有 Linux 警告忽略）。
  - 前端：`bun run --cwd packages/harness typecheck`；改到 `apps/desktop/web` 或 `packages/contracts` 时再跑对应包的 `typecheck`。改了契约按 `docs/developerWhitepaper.md` 第 6.3 节重新生成。
  - 不启动桌面 APP，不连线上服务，不写系统钥匙串。同一验证受阻只试一次，报告里说明。
  - **不要对 `coda-harness` 整个 crate 跑 `cargo fmt`**：仓库现有格式漂移，会改写近 130 个无关文件。只按周边风格手写，需要时用 `rustfmt --edition 2024 --check <自己改的文件>` 检查。
  - 远程同步（`harnessRemote`）的请求与响应类型是手写镜像：TS 在 `packages/contracts/src/harnessRemote.ts`，Rust 在 `crates/codaHarness/src/remote/syncApi.rs`，不在 `coda-contracts` 生成范围内，改契约时两边同改，再跑 `bun run --cwd packages/contracts validate:inventory`。
- **报告**（结束时返回给调用方）：逐条给出 ID、状态（已修 / 部分 / 跳过）、提交哈希、改动文件、验证结果、遗留问题。不贴大段代码。

## 1. 执行安排（建议）

- 工作流之间的文件范围互不重叠，可按两条线推进：A 线 A1 → A1b → A2 → A3（远程与 ACP），B 线 B1 → B2（codacli 回合与页面）。两条线同时改同一个 crate 会互相编译出错，同时推进时其中一条放独立工作树（复制 `target/` 可省去依赖重编）。
- 每个工作流完成后送一轮独立审查（AGENTS.md「代码审查轮次」）；只有 P0/P1 意见必须修，修了 P0/P1 才复审修复部分。

### 历史试执行产物说明（基线 `094ee66e` 已不存在）

计划制定当天曾在维护者本地基于 `d16738f2` 短暂试执行并留下下列历史记录条目；在 `plan/harnessFixes` 推进基线 `094ee66e` 时，该等本地分支与未提交补丁均已不存在，A 线（A1、A1b、A2、A3）与 B 线（B1、B2）全部工作流均已直接基于 `plan/harnessFixes` 重新实施并通过独立只读审查（旧记录仅作历史索引保留）：

| 位置（已失效历史记录） | 内容 | 当前状态 |
| --- | --- | --- |
| 原分支 `fix/harnessLaneA` | `299e2465` A1-1、`5d2b913c` A1-2、`70983ff9` A1-3、`7aae728a` A1-4 | 基线 `094ee66e` 时分支已不存在；A1 已直接于 `plan/harnessFixes` 完成并审查通过 |
| 原分支 `fix/harnessLaneB` | `d66e9921` B1-1 瞬时错误重试、`052fd3b7` B1-2 错误码透传 | 基线 `094ee66e` 时分支已不存在；B1 已基于 `094ee66e` 完整重做、审查通过并合回 `plan/harnessFixes` |
| 原补丁 `harnessFixB1-3.wip.patch` | B1-3 未提交草稿（`crates/codaKernel/src/store.rs`、`crates/codaRuntime/src/driver/tools.rs`） | 基线 `094ee66e` 时补丁已不存在；B1-3 已直接重新实施并通过审查 |

## 2. 不在本轮执行

| ID | 级别 | 问题 | 原因与建议 |
| --- | --- | --- | --- |
| X1 | P0 | WSL 工程 Git 面板命令注入（仅 Windows）：`crates/codaRuntime/src/routes/harnessGit.rs:115-135` 用 `wsl.exe -d … --cd … -- env … git <args>`，未加 `--exec`，参数经发行版 shell 解释；文件名 `$(cmd)` 或分支名 `x;cmd` 可执行命令 | 只在 Windows 触发，须在 Windows + WSL 实机修复与验证。方案：改为 `wsl.exe -d <distro> --cd <path> --exec env GIT_…=… git …`（`--exec` 不经 shell）；`isValidBranchName` 拒绝 shell 元字符作为纵深防御；需在 Windows + WSL 实机验证 `--cd` 与 `--exec` 组合、`for-each-ref --format=%(HEAD)` 正常。**2026-12-12 已在 `dev` 修复**：改为 `--exec env … git …`，`isValidBranchName` 另拒绝 `` $ ` ; & \| < > ( ) ' " `` 等 shell 元字符；尚未在 Windows + WSL 实机验证（发布构建机未装 WSL），上面两项仍待实测 |
| X2 | P1 | Chat Completions 从不回传 `reasoning_content`（`crates/codaKernel/src/transport.rs:680`），DeepSeek 思考模式 / Kimi K2 Thinking 工具续轮可能 400 | 各供应商要求不一（旧 deepseek-reasoner 反而拒绝回传），需真实接口验证后按模型开关 |
| X3 | P1 | 模型虚构工具名整轮失败 | 校验在 codacli 内核 `embedded/turn.rs` 的 `INVALID_TOOL_CALL`，需改内核 |
| X4 | P2 | 长会话每次落盘全量重写 + SHA-256、每次请求多次全量解析（`crates/codaKernel/src/kernel.rs:98-110`、`history/native.rs:185`） | 需要改存储结构，单独立项 |
| X5 | — | `crates/codaHarness/src/acp/hub.rs:4281` 存在 `#[cfg(test)]` 测试模块，与 AGENTS.md「不新增测试模块」冲突 | 是否删除由维护者决定，本轮不动 |
| X6 | P1 | 群聊原生工具描述符含多余 `"label"` 字段导致运行前 panic：`crates/codaRuntime/src/groupRoom/tools.rs:38,62`（`replyInGroupDescriptor` / `interruptGroupMemberDescriptor`）在 `serde_json::from_value` 中写入了 `"label"`，而 `coda_contracts::ToolDescriptor` 标注了 `#[serde(deny_unknown_fields)]`（仅含 `name`、`description`、`parameters`），调用 `.expect(...)`（`:56`、`:84`）会在进入 `Driver::open` 前 panic（源于基线 `04f0ae79`，沿袭至 `2e04d46d`） | **已于 `dev`（`2d2620b5`）修复**（移除多余 `"label"` 字段并改为强类型直构），合回最新 `origin/dev` 后已自动闭合 |

## 3. 工作流 A1：远程同步后端（P0 / P1）

- 必读：`docs/harnessRemoteDesign.md`、`docs/harnessRemoteToolkitDesign.md`、`docs/harnessRemoteLinkDesign.md`（同步、交接、信任门相关节）、`crates/codaHarness/readme.md`。
- 范围：`crates/codaHarness/src/remote/sync/**`、`crates/codaHarness/src/remote/syncTools.rs`、`crates/codaHarness/src/remote/hubSync.rs`、`crates/codaRuntime/src/builtinTools/harnessRemoteSync.rs`、`packages/harness/src/remote/sync/syncDetail.vue` 及其 API 封装、相关契约类型与文档。

**A1-1（P0）交接被取消后 `handoffBusy` 永久为 true**
- 位置：`sync/handoff.rs:142-145`；`transfer` 同样只在正常路径清空（`handoff.rs:57`、`cycle.rs:485`）。
- 现象：工具调用被停止（`harnessRemoteCaller.rs:280` 的 `raced` 用 `select!` 丢弃 future）、联调 `coda-local run` 被中断（`link/run.rs` 约 296、370 行）或 HTTP 断开时，标志不复位；后台检测（`loops.rs:44`）每轮跳过，该绑定同步静默停止，直到重启。
- 修法：用 Drop 守卫复位 `handoffBusy`（并 `wake.notify_one()`）；`transfer` 同样用守卫清空。grep 同步模块里其他「先置标志、await 后复位」的写法一并改。`timeoutMs` 设下限（例如小于 1000ms 按 1000ms）。
- 验收：正常、出错、超时、future 被丢弃四条路径都复位标志；报告里逐条说明。

**A1-2（P1）`to=remote` 主人卡只覆盖卡上快照**
- 位置：`builtinTools/harnessRemoteSync.rs:194-212`、`remote/syncTools.rs:233-263`、`sync/handoff.rs:155-170`。
- 现象：卡与 `ensurePushUnchanged` 只看已登记的待推回快照；`barrier` 里 `requestFull` + 对账会登记新改动，随后 `pushPending` 全部推走；快照为空时不弹卡却仍可能外传。违反 AGENTS.md「to=remote 只要有待推回内容就弹主人卡」。
- 修法：工具路径把主人批准的推回清单（路径 + 内容摘要或大小/mtime）作为内部参数传进交接；`barrier` 在 `pushPending` 前比对当前待推回集合，有新增、内容变化或批准时为空而现在非空，就不推送并返回 409（如 `SYNC_PENDING_CHANGED`）；工具收到后重新预览并重新弹卡（最多重来一次，仍不一致就把错误交给模型）。真人在界面发起的交接不带批准清单，行为不变。
- 文档：`docs/harnessRemoteToolkitDesign.md`（交接与主人卡）、`docs/harnessRemoteDesign.md` 对应节。

**A1-3（P1）「以本机为准」初始化后整批变成双方修改冲突**
- 位置：`sync/classify.rs:162`、`sync/cycle.rs:527`（`pushRow` 不更新 `remoteMtime`）、`sync/handoff.rs:75-79`（`guardRemoteUnchanged`）。
- 现象：首次初始化选「以本机为准」或暂停处理选 PreferLocal 时，两端都有的文件按 Push 登记但 `remoteMtime` 为空或过期，推回前被判成远端已变，整批转成 `bothModified`。
- 修法：先读清楚流程再动手。方向：按 PreferLocal 登记 Push 时，用本轮已取得的远端 stat 作为 `remoteMtime` 基线，使「远端在决定之后没再变」的文件能正常推回；内容相同的文件直接对齐，不产生冲突。
- 验收：报告里写清修复前后的状态流转推演。

**A1-4（P1）信任门确认不绑定主人看过的内容**
- 位置：后端 `sync/resolve.rs:200-218`（按 `all` 或 `relPath` 清掉待审项）；前端 `remote/sync/syncDetail.vue:39`（「全部确认」发 `{ all: true }`）、`:236`、`:178-188`（`load()` 无序号保护）。另查 `remote/syncTools.rs:405` 的 `approveGate`。
- 现象：主人看 diff 期间远端又改了 `AGENTS.md` 或可执行配置，确认放行的是没看过的版本，之后本机 `bash` 不再弹 diff 卡；切换绑定时旧响应可能显示另一个绑定的列表。
- 修法：确认请求逐项带上界面展示时的版本标记（远端内容摘要或 `reviewAt`）；后端只确认标记仍匹配的项，不匹配的返回给前端，前端重拉列表并提示「内容已变化，请重新查看」。「全部确认」改为发送当前展示的全部项及其标记。`load()` 加请求序号，切换绑定时丢弃旧响应。
- 契约：请求类型若在 `@coda/contracts` / `coda_contracts` 生成，按白皮书 6.3 节改 schema 并重新生成。
- 文档：`docs/harnessRemoteDesign.md` 信任门节。

## 4. 工作流 A1b：远程同步后端（P2）

- 必读、范围同 A1，另加 `crates/codaHarness/src/remote/{hosts.rs,hubHosts.rs,connection.rs,sweep.rs}`。

- **A1b-1** `sync/cycle.rs:552`：`runCycle` 开头 `mem::take` 了 dirty 集合，`checkHeads` / `remoteView` / `statPaths` 提前出错时脏路径全部丢失。修法：这些出错路径补 `rt.requestFull()`（或把取出的集合放回）。
- **A1b-2** `remote/hosts.rs:259`：删除主机记录时按 `host:port` 删除已知指纹，不看是否还有其他记录共用。修法：仍有其他记录使用同一 `host:port` 时保留指纹。
- **A1b-3** `sync/lifecycle.rs:517-525`、`remote/syncTools.rs:405`：同一工作区多个绑定都有待审项时只复核第一个。修法：`reviewBindingFor` 返回该工作区全部有待审项的绑定；`bash` 放行前要求全部确认。
- **A1b-4** `sync/pack.rs:121`、`sync/landing.rs:388-412`：tar 拉取落地不核对预期大小，`packScript` 忽略 tar 退出码。修法：落地时按远端 stat 的大小核对，不符按本轮传输失败处理（不记基准、下轮重试）；脚本检查 tar 退出码。
- **A1b-5** `sync/push.rs:116`：`uploadSftp` 用 `std::fs::read` 跟随符号链接（tar 路径不跟随）。修法：读前 `symlink_metadata` 拒绝符号链接；Unix 上打开后再比对元数据（dev/ino）防止中途替换。不新增依赖。
- **A1b-6** `sync/push.rs:58-76`、`remote/sweep.rs`：推回取消或超时后远端暂存目录 `sync/<id>/stage` 残留，定期清理不覆盖。修法：定期清理加入超过 24 小时的 `sync/*/stage` 条目（只限缓存根内）。
- **A1b-7** `sync/trash.rs:142-154`：本机回收目录超配额时会删到最新一批。修法：最新一批永不在配额清理中删除；文档写明。
- **A1b-8** `remote/hubHosts.rs:38-46`：删除仍有同步绑定的主机，绑定永久离线并占着跨 App 锁。修法：有绑定时拒绝删除（409，提示先删除同步绑定），前端显示该提示。
- **A1b-9** `remote/connection.rs`（`exec`、`openStream`、`openAux`）：`channel_open_session` 无单独超时，服务端不回应时一直占着信号量许可。修法：加超时（约 20 秒），超时返回错误并释放许可。

## 5. 工作流 A2：远程前端与终端

- 必读：`packages/harness/readme.md`「右侧栏与远程终端」、`docs/harnessTermViewDesign.md`、`docs/harnessRemoteDesign.md` 前端相关节。
- 范围：`packages/harness/src/remote/**`（不含 `remote/sync/syncDetail.vue`）、`packages/harness/src/cc/**`、`crates/codaHarness/src/remote/{terminal.rs,uploads.rs,stream.rs}` 及相关契约与文档。

- **A2-1（P1）远端删除在确认时才拼路径**：`remote/files/fileBrowser.vue:427-436`（拼接 `:379`，`reset()` `:195-205`）。弹框开着时目录切换或连接重置，会删到新目录的同名项或 `/同名`。修法：`askDelete` 时固定主机 ID 与完整远端路径；`confirmDelete` 只用快照；主机变化或 `reset()` 时关闭弹框。
- **A2-2** 接管期间粘贴图片、拖入文件不经收回闸门：`remote/terminalView.vue:601-609`、`remote/fileDrop.ts:21-31`；后端 `remote/uploads.rs:330-333` → `remote/terminal.rs:685` `pasteText` 不检查控制方。修法：前端走与键盘输入相同的 `controlGate`（先收回控制再写入）；后端真人上传路径的 `pasteText` 同样收回控制。
- **A2-3** `cc/ccSession.ts:1717-1758`：新建或续接 CC 会话返回后无条件切回该会话；`pendingFirst` 是单槽。修法：只在用户发起后没有切走时才切换；`pendingFirst` 改为按会话记录。
- **A2-4** `cc/ccConversation.vue:1159`、`:1175`：用 `startsWith` 判断绑定。修法：改用已有的 `pathWithin`。
- **A2-5** 终端快照只在订阅集合变化时下发：`remote/remoteSession.ts:415-433`、`remote/terminalView.vue:308-312`、`:634-640`；后端 `remote/stream.rs:254-266`。修法：支持对已订阅终端显式请求快照（`requestResync` 用它）；视图挂载时总是请求快照；订阅请求失败有限次退避重试；订阅请求带递增序号，丢弃过期响应。
- **A2-6** `cc/ccSession.ts:758-779`：重启后自动接回每个会话只试一次，失败被吞。修法：只有成功或 `SESSION_NOT_FOUND` 才标记已处理；其他失败有限次退避重试，最终失败提示一次。
- **A2-7** `cc/ccConversation.vue:1385-1397`：发送失败时，输入框非空或原会话已有草稿就把失败的消息丢掉。修法：永不丢弃；把失败的文字接在现有草稿后（空行分隔）、附件合并，并提示已放回草稿。
- **A2-8** `remote/remoteSession.ts:126`、`remote/terminalOpener.ts:33`：只改 `activeTerminalId` 不切主机。修法：选中终端时同时切到它所属的主机。

## 6. 工作流 A3：ACP 接入（agy / dsh）

- 必读：`docs/harnessAcpDesign.md`、`docs/harnessDshDesign.md`、`crates/codaHarness/readme.md`。
- 范围：`crates/codaHarness/src/acp/**`、`packages/harness/src/acp/**`、`packages/harness/src/harnessPage.vue` 中第 3629 行附近 `refreshStatus` 这一处、`crates/codaHarness/readme.md` 与上述设计文档。

- **A3-1** `acp/hub.rs:956-985` `disconnectAll`：把会话置为不运行、清掉 `conn`，但不广播回合结束；回合出错分支（`:2965`，要求 `wasActive`）与进程关闭处理（`:3500`，要求 `ptr_eq(conn)`）都因此不再广播，其他运行中会话的停止按钮失效、排队消息不发。修法：复位前收集运行中的会话，复位后按进程关闭处理的同样方式广播回合结束（`running:false` 与回合错误）。
- **A3-2** `packages/harness/src/harnessPage.vue:3629`：页面挂载时 `acpStore.refreshStatus(true)` 拉起 agy 常驻进程，与 readme「轻量探测不提前拉起」相反（dsh 用的是 `false`）。修法：改为 `false`；确认会话列表等功能在需要时仍会按需建连。
- **A3-3** `acp/hub.rs:2280-2297` `ensureSessionReady` → `:2100` `loadSessionOnConn`：载入未按会话串行，并发会重复回放、覆盖授权，dsh 会先 `session/close` 正在 resume 的会话。修法：按会话串行（会话级异步锁或共享进行中的载入）。
- **A3-4** `acp/protocol.rs:136-138`、`:166-175`：`request()` 先查 `isClosed()` 再插入 `pending`，读取任务在两步之间关闭并清空 `pending` 时请求永久挂起。修法：插入与关闭检查在同一把锁内完成，或先插入再查关闭。
- **A3-5** `acp/process.rs:287-293` `shutdown`：取走 stdin 后立即 `terminate()`（Unix 上对进程组 SIGKILL）。修法：关 stdin 后等待短暂宽限（约 2 秒）再终止。
- **A3-6** `acp/hub.rs:3684-3687` `handleSessionUpdate`：未知 `sessionId` 的更新会 `or_insert` 新建会话状态，关闭会话后的迟到输出重建幽灵会话。修法：不为未知会话新建状态；保留 `session/new` 期间早到通知的缓存合并行为，不要破坏。
- **A3-7** `acp/hub.rs:2034-2050` `createSession`：合并早到通知时漏了 `config_option_update`。修法：一并合并。
- **A3-8** `acp/hub.rs:1061-1103` `spawnConnected`：`initialize` 返回前 future 被丢弃时进程成孤儿，覆盖层与模型桥登记不释放。修法：初始化完成前用 Drop 守卫负责终止进程、删除覆盖层、释放模型桥登记。
- **A3-9** `crates/codaHarness/readme.md:66` 与代码不一致（代码从不自动切到完全访问；dsh 完全访问只切当前会话、不写 `fullAccess`）。修法：按代码更正文档。

## 7. 工作流 B1：codacli 回合链路（线 B）

- 必读：`crates/codaKernel/readme.md`、`crates/codaRuntime/readme.md`（回合、上下文、模型相关段落）、`docs/memoryAndContext.md`（上下文压缩、请求结构两节）。
- 范围：`crates/codaKernel/**`、`crates/codaRuntime/src/{context,driver,turn,model}/**`、`crates/codaRuntime/src/desktop/mod.rs`、上述文档。内核源码（codacli，`crates/codaKernel/Cargo.toml` 固定的提交）只读参考，不改。
- 背景：`6caaa3f5`（直连 Anthropic 缓存标记）与 `d16738f2`（Claude 4.6 起思考改用 adaptive）刚改过 `transport.rs`，在其基础上改，不要回退。

- **B1-1（P1）瞬时错误不重试**：`crates/codaKernel/src/transport.rs` 约 847-873 行；回合内请求失败经 `context/request.rs:369-377` 直接成为本轮终态。修法：在传输层对「尚未向调用方输出任何增量」的失败重试：HTTP 429、500、502、503、504、529，连接错误与超时，首个增量前收到的 `overloaded_error` / `rate_limit` 流错误。最多 3 次重试，退避约 1、2、4 秒加抖动，遵守 `retry-after`（上限 30 秒），取消立即停止；每次重试换新的请求 ID / `idempotency-key`。已输出增量后中断不重试（会重复显示），用 `ACT:` 注释说明。压缩请求走同一传输，自然覆盖。
- **B1-2（P1）错误码丢失，统一显示「服务暂时不可用」**：`crates/codaRuntime/src/driver/operation.rs:146`（`other => anyhow!`）、`crates/codaRuntime/src/desktop/mod.rs:569-631` `turnError`。修法：保留内核错误码（用带 code 的错误类型，不要拼进字符串），`turnError` 为下列情况给出可操作的文案与合适状态码：单轮请求上限 `REQUEST_LIMIT`（提示发送「继续」接着做，参考 Science 与 `goal/state.rs:12` 的处理）、输出被截断、模型流超时、模型拒绝生成、`MODEL_COMPLETE`、上游 5xx（带状态码，建议稍后重试或换模型）。状态码语义按 AGENTS.md（上游无效 502、不可达 503、状态冲突 409）。
- **B1-3（P1）工具参数不合 schema 时整轮失败**：`crates/codaKernel/src/store.rs:131-139`。修法：不再在模型回复阶段抛 `INVALID_TOOL_ARGUMENTS`；让调用进入工具执行，在 Coda 的工具执行适配处校验，不合 schema 时不执行、直接返回错误工具结果（写明哪些字段不合要求），让模型在下一步自行纠正。审查（`reviewToolCall`）只对通过校验的参数运行，不得出现未校验就执行的路径。未声明的工具名仍由内核拒绝（X3，本轮不改）。若发现工具执行适配无法拿到校验器或会破坏审计，跳过并报告。
- **B1-4（P1）压缩请求用的是未裁剪的原始历史**：`crates/codaRuntime/src/context/request.rs:353`（只有 `Generation` 走 `beforeModel` 裁剪与预检）、`context/compact.rs:236-237`；内核 `compaction.rs` 的 `summary_projection` 只替换媒体引用。修法：压缩请求同样应用旧工具输出裁剪（复用生成请求的裁剪函数，不要带上只属于生成请求的副作用）并预检；裁剪后仍超窗时继续按从旧到新截短工具输出直到能放下。文档 `docs/memoryAndContext.md` 同步。
- **B1-5（P1）工具执行中应用异常退出后会话永久不可用**：内核 `embedded/turn.rs:138` `validate_history` 对没有结果的工具调用报 `UNFINISHED_TOOL_HISTORY`。修法：在 Coda 的会话加载（`Store::load` 实现）里，若没有进行中的回合而最后的助手消息存在没有结果的工具调用，追加合成的工具结果（错误：「工具执行被中断（应用异常退出），结果未知」），以追加方式落盘以保持历史只增不改。必须确认不会在回合进行中触发（会话锁 / 运行状态）。
- **B1-6（P1）Responses 回放不带 `encrypted_content` 的推理项**：`transport.rs:415`（未选思考档位时不请求 `include`）、`transport/responses.rs:257`、`:309-322`。`store:false` 下只带 `id` 的推理项会让上游报 Item not found。修法：没有 `encrypted_content` 的推理项不回放。
- **B1-7（P2）单次模型流 600 秒总时长上限**：`transport.rs:866`。修法：改为空闲超时（两次数据之间约 300 秒，与 B4 代理一致），总时长上限放宽到足够长（例如 60 分钟），错误文案区分两者。
- **B1-8（P2）只含思考的助手回复变成空 content**：`transport/stream.rs:301`、`transport.rs:680`。思考块被投影删掉后助手消息为空或只剩空 `text`，Anthropic 拒绝非末尾的空 content，之后每轮 400。修法：编码时去掉空文本块；助手消息没有任何内容块时放一个简短占位文本（如「（无正文）」），Anthropic 与 Chat 两种编码都处理。
- **B1-9（P2）上游上下文超长 400 不触发溢出压缩**：`context/compact.rs:251-263`、`transport/budget.rs`。修法：传输层识别上游上下文超长错误（Anthropic `prompt is too long`、OpenAI `context_length_exceeded` / `maximum context length` 等），转为 `KernelError("MODEL_CONTEXT_LIMIT")`；确认 `compact.rs` 的溢出重试条件能覆盖这种情况（只重试一次）。

## 8. 工作流 B2：页面主体与本机 Git（线 B）

- 必读：`packages/harness/readme.md`、`docs/harnessSlashCommandsDesign.md`。
- 范围：`packages/harness/src/{harnessPage.vue,rightInspector/**,leftRail/**,rows/**,gitApi.ts,host.ts}`、`apps/desktop/web/src/lib/harness.ts`（离开守卫需要时）、`crates/codaRuntime/src/routes/harnessGit.rs`（**X1 的 WSL 调用方式不改**）、`packages/harness/readme.md`。

- **B2-1（P1）右栏编辑器未保存修改随卸载丢失**：窄屏右抽屉 `v-if="rightDrawerOpen"`（`harnessPage.vue:582-588`）与宽屏 `<template v-if="!effectiveNarrow">`（`:523`）卸载时 `fileInspector.vue:835-838` 直接 `clearAllTabs()`；窄屏下窗口级 Esc（`:3187-3194`）不看焦点就收起抽屉。修法（取改动最小且边界正确的写法）：编辑器有未保存修改时，收起抽屉、点遮罩、展开左抽屉前先确认；跨 1100px 断点不应卸载检视面板（只换外层容器或用 `v-show` / `keep-alive`）；焦点在编辑器内时 Esc 不收抽屉。
- **B2-2（P1）离开守卫不查未保存修改**：`harnessPage.vue:2989-3006` `confirmLeave` 只查回合是否在跑；`apps/desktop/web/src/lib/modeRoute.ts:196-211`、`main.ts:83-84`。修法：`confirmLeave` 同时检查右栏编辑器 `isDirty()` 并确认，复用切换工程时已有的确认文案与流程。
- **B2-3（P1）切分支被 10 秒超时杀掉**：`routes/harnessGit.rs:27`、`:76-97`、`:177-181`、`:205-224`、`:1032-1050`。修法：`git switch` 用单独的长超时（约 5 分钟）；stderr 读满上限后继续读并丢弃，不关闭读端（所有 git 命令都改）；切换失败时检查 `.git/index.lock` 是否存在，在错误信息里给出恢复提示。
- **B2-4（P2）切分支不检查回合与仓库范围**：`harnessPage.vue:1941-1951`、`:411-422`；`rightInspector/gitDiffInspector.vue:9-19` 没传 `beforeCheckout`；`harnessGit.rs:1010-1017`。修法：两个分支选择器都走同一个 `beforeCheckout`：有未保存修改或当前工程有运行中的回合（codacli、agy、dsh）时拒绝并说明；工程是外层仓库的子目录时，确认框写明会影响整个仓库（status 已能取到仓库根时用它）。
- **B2-5（P2）顶栏分支信息过期**：`harnessPage.vue:1319-1323`、`:1935-1939`、`:411-415`。修法：切换目录时重置 `gitSummary`；右栏未挂载时由页面直接经 `gitApi` 取 status 更新。
- **B2-6（P2）每轮结束重载文件页、重置阅读位置**：`rightInspector/harnessInspectorPanel.vue:230-237`、`fileInspector.vue:798-807`、`:546-548`、`:150`。修法：静默刷新不显示加载占位；只在文件内容确实变化时替换，并保留滚动位置与光标。
- **B2-7（P2）分支列表截断**：`harnessGit.rs:31`、`:896-916`；`gitBranchPicker.vue` `canCreateBranch`。修法：本地分支单独列出、不受远端分支数量影响，远端分支再按上限截取。
- **B2-8（P2）Diff pathspec 未按字面处理、重命名显示成新增**：`harnessGit.rs:680-696`、`:717-735`；`gitApi.ts` `parseUnifiedDiffHunks`。修法：涉及用户路径的命令加全局 `--literal-pathspecs`；重命名条目带上旧路径做 diff。
- **B2-9（P2）大仓库每轮都跑整套 git status**：`harnessGit.rs:421-485`、`harnessInspectorPanel.vue:230-231`、`harnessPage.vue:1143-1150`。修法：回合结束时只在 Git 页可见时刷新 status 与 diff，其余情况只更新顶栏所需的轻量信息。

## 9. 状态（已于 2026-12-11 同步最新 `origin/dev` `076e5a80`，待合入）

| 工作流 | 执行 | 审查 | 合入 `dev` |
| --- | --- | --- | --- |
| A1 | 已于 `plan/harnessFixes` 完成 A1-1～A1-4 修复（`8d2b66aa`、`5dcd8a25`、`42edc59b`、`50f7f4aa`） | 已通过独立审查（0 P0 / 0 P1，含 2 条 P2 建议） | 否（待维护者合入） |
| A1b | 已于 `plan/harnessFixes` 完成 A1b-1～A1b-9 及 A1 审查 2 条 `sync/handoff.rs` 可选 P2 修复（`0a6ace47`～`ac44268b` 共 13 个粒度提交，含 `docs/harnessRemoteDesign.md` §4.6/§6.6、`crates/codaHarness/readme.md`、`packages/contracts/src/harnessRemote.ts`、`packages/contracts/frontendApi.json` 同步） | 已通过 3 轮独立只读审查收敛（0 P0 / 0 P1，完整性审计通过；覆盖 `cargo check --locked -p coda-harness -p coda-runtime -p coda-kernel`、`cargo clippy --no-deps --locked -p coda-harness` 0 警告、`cargo test --locked -p coda-harness` 45 passed / 0 failed / 2 ignored、`packages/contracts` `typecheck` 与 `validate:inventory` 509 条路由同步）。非阻断 P2：`HostStore::delete` 写盘删凭据后 `knownRemoveLocked` 失败不一致与 `HostStore::update` 未判多档案；`openRegularNoFollow` 零新依赖中间目录窗口及 Windows 硬链/次级 Unix 回退 `0`；`remote/sync/` 非推回本地读取与 `qualifiesPull` 未全量接入 `openRegularNoFollow`；`pushOne` 中途失败同会话同文件重试触发 `shaMismatch` 回退；`tryPulls` 对 `Outcome::Failed` 计入 `doneBytes`；`packSegment` 非零退出对链接保守失败与空父目录不回滚；多绑定信任门超 8 项截断及逐绑定确认；`openPty`/`openDirectTcpip` 未设 `channelOpenTimeout`。未实机环境限制：Windows MSVC 下未在 Linux/macOS/MIPS 实机编译运行 `#[cfg(unix)]` 分支（`libc` 常量已静态核对）；无测试 `sshd`/远端 `coda-harness-agent`，`termViewE2e` 保持 ignored | 否（待维护者合入） |
| A2 | 已于 `plan/harnessFixes` 完成 A2-1～A2-8 全部修复及第 1 轮审查 2 项 P1 修复（`1b754e0c`～`9283de97` 共 10 个粒度提交，同步 `packages/contracts/src/harnessRemote.ts`、`packages/harness/readme.md`、`crates/codaHarness/readme.md`、`docs/harnessRemoteDesign.md`、`docs/harnessTermViewDesign.md`） | 已通过 2 轮独立只读审查收敛（第 1 轮发现 A2-6/A2-7 共 2 项 P1，第 2 轮复审 0 P0 / 0 P1 且完整性审计通过；覆盖 `cargo check --locked -p coda-harness -p coda-runtime -p coda-kernel`、`cargo check --locked -p coda-harness --test termViewE2e`、`cargo clippy --no-deps --locked -p coda-harness` 0 警告、`cargo test --locked -p coda-harness --lib` 45 passed / 0 failed / 2 ignored、`packages/contracts` `typecheck` 与 `validate:inventory` 509 条路由及 35 工具 / 59 路由同步、`packages/harness` `vite build`（已清理 `build/harness`）与 `vue-tsc` 除已知基线 `src/index.ts` `TS2307` 外 0 错误）。非阻断 P2：`uploads.rs` 局部 `request_paste` 蛇形命名；`requestResync` 3 次退避耗尽后 `awaitingSnapshot` 待重连/重订阅解除；A2-3 `openingKey` 并发清空 `startPhases` 边界；A2-7 `drafts` 非响应式导致停留在原会话时异步回填草稿需切槽或重挂后渲染（不丢失）；`mergeDraftQuotes` 达 8 条上限遇重 `break` 跳过后续 `reply` 补齐；A2-8 初始化前 `openCcTerminal` 可能被工程绑定覆盖；`controlGate.reclaimNow` 并发双调用与 `pasteText` 未显式拦截 `Reconnecting`。未实机环境限制：未启动桌面 APP、未连真实 SSH/tmux 或测试 `sshd`，`termViewE2e` 保持 ignored | 否（待维护者合入） |
| A3 | 已于 `plan/harnessFixes` 完成 A3-1～A3-9 全部修复及第 1 轮审查 A3-2 两项 P1 修复（`0a15bffb`～`a8e0f723` 共 9 个粒度提交，同步 `crates/codaHarness/readme.md`、`docs/harnessAcpDesign.md`、`docs/harnessDshDesign.md`；X5 `hub.rs` `#[cfg(test)]` 保持原样未改，未新增测试） | 已通过 2 轮独立只读审查与法证完整性审计收敛（第 1 轮发现 A3-2 挂载竞态与建连开流/重复列表共 2 项 P1，第 2 轮复审 0 P0 / 0 P1 且完整性审计 `CLEAN`；覆盖 `cargo check --locked -p coda-harness -p coda-runtime -p coda-kernel`、`cargo clippy --no-deps --locked -p coda-harness` 0 警告、`cargo test --locked -p coda-harness --lib` 45 passed / 0 failed / 2 ignored、`packages/contracts` `typecheck` 与 `validate:inventory` 509 条路由及 35 工具 / 59 路由同步、`packages/harness` `vite build` 通过并已清理 `build/harness`、`vue-tsc` 除已知基线 `src/index.ts` `TS2307` 外 0 新增错误）。非阻断 P2 摘要：连接/回合或加载撤防与 `evictIdleWorkspaceSessions` 窄窗竞态；`earlyUpdates` 取用未二次核对 `connPtr`；`process.rs:297` 超 100 列；`justLoadedUnknownDirs` 跨登出及极慢 `/api/agent/list` 时序幂等重拉、`loadingMoreByDirectory` 并发复位、`refreshStatus` 无请求序号、`ACP_AUTH_REQUIRED` 仅刷新时未先清部分字段；`dsh` `status(false)` 挂载列表与 `docs/harnessDshDesign.md:544` 既有表述。未实机环境限制：未启动桌面 APP 或连接真实 `agy` / `dsh` 二进制（2 条 `realAgy*` 用例保持 `ignored`），亦未在 Linux/macOS 实机运行 `process.rs` `#[cfg(unix)]` 分支 | 否（待维护者合入） |
| B1 | 已于 `plan/harnessFixes` 完成 B1-1～B1-9 全部修复并合回主工作树（`ca0bc7fe`～`3ddd5c53` 共 12 个粒度提交，0 跳过；含经批准的 `crates/codaCore/src/model/frames.rs:414` `Source::Proxy` 300s 超时放宽，并同步 `crates/codaCore/readme.md`、`crates/codaKernel/readme.md`、`crates/codaRuntime/readme.md`、`docs/memoryAndContext.md`；保留 `6caaa3f5`/`d16738f2`、未改 `codacli`/X1–X5、未新增测试） | 已通过 2 轮独立只读审查与法证完整性审计收敛（第 1 轮修复 `KernelFailure`/错误码透传、`groupRoom/worker.rs`、`SingleAgent` 契约与 `SuppressGuard`/插话时间戳共 4 项 P1，第 2 轮 2 名审查员与 2 名实证挑战者全票通过且完整性审计 `CLEAN`，0 P0 / 0 P1）；合回后全量联合校验通过：`cargo check --locked -p coda-core -p coda-kernel -p coda-runtime -p coda-harness`、`cargo clippy --no-deps --locked -p coda-core -p coda-kernel -p coda-runtime -p coda-harness`（改动文件 0 新增警告，`coda-runtime` 仅含未触碰模块 14 条既有警告）、`cargo test --locked -p coda-kernel --lib`（0 passed / 0 failed）、`cargo test --locked -p coda-runtime --lib`（27 passed / 0 failed / 2 ignored）、`cargo test --locked -p coda-harness --lib`（45 passed / 0 failed / 2 ignored）、`packages/contracts` `typecheck` 与 `validate:inventory`（509 条路由、35 工具 / 59 路由同步）以及 `packages/harness` `vite build`（已清理产物）。Caveats：基线既有 `crates/codaRuntime/src/groupRoom/tools.rs:56,84` 静态工具描述含多余 `"label"` 字段导致真实群聊成员在进入 `Driver::open` 前被 `ToolDescriptor` 拒绝并 panic（源于基线 `04f0ae79`（沿袭至 `2e04d46d`，已登记为 §2 的 `X6`）；`preDriverErrorMessage` 已实证，`groupTurnErrorMessage` 后半程经源码级核查成立）；`coda-runtime` 含未触碰模块既有 14 条 clippy 警告；未连线上模型与桌面实机 | 否（待维护者合入） |
| B2 | 已于 `plan/harnessFixes` 完成 B2-1～B2-9 全部修复（`e569503b`～`adc415b5` 共 10 个粒度提交，同步 `packages/harness/readme.md`、`packages/harness/src/host.ts`、`crates/codaRuntime/readme.md`；X1 `harnessGit.rs` `wsl.exe` 调用与 A3 `harnessPage.vue` 三处逻辑均保持原样未改，未新增测试） | 已通过 1 轮独立只读审查与法证完整性审计收敛（2 名审查员 `APPROVE` + 2 名实证挑战者 `CONFIRM` + 法证完整性审计 `CLEAN`，0 P0 / 0 P1；覆盖 `rustfmt --edition 2024 --check crates/codaRuntime/src/routes/harnessGit.rs`、`cargo check --locked -p coda-runtime -p coda-harness -p coda-kernel`、`cargo clippy --no-deps --locked -p coda-runtime` 对 `harnessGit.rs` 0 警告、`cargo test --locked -p coda-runtime --lib` 27 passed / 0 failed / 2 ignored、`packages/contracts` `typecheck` 与 `validate:inventory` 509 条路由及 35 工具 / 59 路由同步、`packages/harness` `vite build`（已清理 `build/harness`）与 `apps/desktop/web` `vite build`（已清理 `build/web` 并还原 `components.d.ts`）均通过，两者 `vue-tsc` 非 `TS2307` 错误均为 0）。非阻断 P2 摘要：`harnessPage.vue:3440` `inspectorMaximized && maximizedChatOpen` `Esc` 守卫未加 `!effectiveNarrow`、`handleBranches` 超 50 个 `*/HEAD` 远端时 `remoteTruncated` 精度边界、`gitDiffInspector.vue:135` `RM` 在 `unstaged` 头栏仍显 `oldPath →`、`openGitInspector` 切入双次触发 `loadStatus`、`gitBranchPicker.vue:281` `checkoutGitBranch` 返回后未再比对 `directory`、`beforeBranchCheckout` 软链接仓库根保守弹窗，以及 `05a1f3dc`/`5cebad8d` 提交正文转义字面量瑕疵。未实机环境限制：未启动桌面 APP，未在真实 WSL2 UNC（含 worktree `index.lock`）、真实大仓库（512 KiB 截断 / 300s 切换）或 Chromium 实机验证 `<Teleport defer>` 跨断点布局与自动更新重启 | 否（待维护者合入） |
