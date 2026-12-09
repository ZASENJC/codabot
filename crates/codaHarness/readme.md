# `coda-harness`（`crates/codaHarness`）

Coda Harness 专属 Rust 后端模块 crate，隶属于客户端 workspace 成员（详见 [`docs/productFamily.md`](../../docs/productFamily.md) 第 3.2、4.4、5、7.6 节及 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md)）。由 `crates/codaRuntime` 的 `harness` Cargo feature 按构建档可选链接：Coda Bot 与独立 `Coda Harness` App 链接本 crate，不包含 Harness 的独立桌面 App（如 `Coda for Work`、`Coda for Science`）通过 `--no-default-features` 不链接本 crate。

## 公开模块与职责

- `src/lib.rs`：
  - `harnessSpec`：Harness 前端签名模块包规格（`ModuleSpec { kind: "harness", expectedHostVersion: 6 }`），供 `crates/codaRuntime/src/routes/workbench.rs` 下载与验签使用。
  - `validateCodingDirectory(path)` / `WorkspaceDirError`：先经 `coda_core::path::normalizeDirectoryInput` 去空白/外层引号与 URI，拦截 Windows 下误填的 Linux POSIX 路径（`WindowsPosixPath`），并通过 `coda_core::path::canonicalizePath` 支持 Windows 本机及 WSL UNC（`\\wsl.localhost\...` / `\\wsl$\...`）目录校验（`NotAbsolute`/`WindowsPosixPath`/`NotFound`/`NotDirectory`）。
  - `isHarnessRoutePath(path)`：判定请求路径是否属于 Harness 专属路由前缀（`/api/harness/`），由 `crates/codaRuntime` 的 `harnessRemote` 与 `harnessAcp` 路由匹配调用。

- `src/remote/`（远程 VPS 中枢，H1a-1、H1a-2、H1b、H2a、H2b、H3 与远程工具包 T1–T4 均已合入 `dev`）：`RemoteHub` 为应用级常驻入口，供 `crates/codaRuntime` 的 `/api/harness/remote/*` 路由（共 78 条，均经严格本机守卫）与 `harnessRemote` 原生工具调用。依赖 `russh`（仅 `ring`，不含 `aws-lc`）、`russh-sftp`、`vt100`、`sha2`、`regex`、`zeroize`；同步引擎新增 `ignore`、`notify`、`rusqlite`（bundled）、`tar`、`flate2`、`zstd`、`filetime`、`unicode-normalization` 与 `similar`（三方合并）。
  - `mod.rs`：`RemoteHub`、`SecretStore`（凭据存取接口，由宿主以系统钥匙串 `harnessSsh` 作用域实现，明文不出 Rust）与 `RemoteError`。
  - `api.rs`：路由与事件流序列化类型，与 `packages/contracts/src/harnessRemote.ts` 逐字段对应。
  - `hosts.rs`：主机档案 `sshHosts.json` 与指纹 `knownHosts.json` 的原子读写，凭据只存不透明句柄。
  - `sshConfig.rs`：`~/.ssh/config` 只读解析（按 OpenSSH 规则处理全局指令、`Host` 块内 `Include` 与 `Match all`）、导入预览，以及已存在主机与配置当前导入结果的差异（`changes`，供 `POST /hosts/import` 的 `updates` 按差异更新）；配置未写 `User` 且读不到本机登录名时留空，不猜测 `root`；绝不回写。
  - `knownHosts.rs`：本机 `~/.ssh/known_hosts` 指纹只读参考，绝不写入。
  - `transport.rs`：TCP 与握手，强制校验服务器公钥，显式拒绝一切服务端发起的通道（转发、agent、X11）。
  - `auth.rs`：认证（ssh-agent、密钥文件、导入私钥、密码、keyboard-interactive），错误信息不含凭据。
  - `connection.rs`：每主机一条连接的连接池，`nodelay`、keepalive、断线指数退避重连与会话通道配额；提供 PTY 通道、短命令 `exec()`（每主机最多 4 条并发，通道紧张时退避重试）、辅助通道 `openAux()`（如 SFTP，最多 2 条）、`openDirectTcpip()`、`events()` 与 `epoch()`。
  - `pty.rs`：连接层与终端层之间唯一的 PTY 接口（`PtySpec`、`PtyEvent`、`PtyControl`、`PtyIo`）。
  - `ptyChannel.rs`：在已认证连接上打开 PTY 会话通道并包装为 `PtyIo`，读循环始终及时读空通道；终端启动脚本统一带 `FORCE_HYPERLINK=0`，让远端 CLI 把网址原样写到屏幕上（受管 tmux 与屏幕快照都不保留 OSC 8 超链接）；并把 `BROWSER` 指向每次原子重写的 `coda-harness/bin/browser`，远端程序要打开的 `http(s)` 网址经私有 OSC 7766 写回本终端（tmux 内包成 DCS 直通，受管 tmux 3.3 起开 `allow-passthrough`），由前端决定直接打开或请用户确认；`sweep.rs` 在会结束受管会话的「清理远端痕迹」里一并删除 `bin/`。
  - `screen.rs`：`vt100` 屏幕模型、查询应答器与「自清屏以来绘制文字」扫描器；识别受管 tmux 的回滚模式（首行贴右端的 `[当前行/历史行数]`）。
  - `terminal.rs`：`PtyHub`（唯一终端应答者、now / plain / seen 视图、2000 行回滚、按 `inputSeq` 去重排序写入）；控制权持有方（我控制 / Harness 接管中，绑定对话回合）、`ControlLease` 与接管期间真人按键收回；tmux 终端断线后的 `reconnecting` 与接回。
  - `stream.rs`：单条多路复用 NDJSON 事件流，约 16 ms 合批，单终端积压超 1 MiB 时改发快照。
  - `toolkit.rs`：远程工具包的外部授权收件箱 `ToolkitApprovals`（[`docs/harnessRemoteToolkitDesign.md`](../../docs/harnessRemoteToolkitDesign.md) §4）：agy 会话与对外 MCP 授权需要主人授权时登记待批，经事件流推 `toolkit.approval` / `toolkit.approvalResolved`，新事件流补发全部待批；没有打开中的事件流时直接拒绝（`OWNER_UNAVAILABLE`），同时待批超 20 张拒绝；询问的 future 被丢弃即撤卡。
  - `hubHosts.rs` / `hubTerminals.rs`：`RemoteHub` 的主机与连接方法、终端与事件流方法；`selfHost.rs` 是本机主机警告（`GET /hosts/:id/selfCheck`：地址是回环或本机网卡地址，或主机指纹与本机 sshd 相同）。
  - `link/` 与 `linkApi.rs`：远程联调（[`docs/harnessRemoteLinkDesign.md`](../../docs/harnessRemoteLinkDesign.md)）。`mod.rs` 按同步绑定登记联调、经助手协议 2 收发 `link` 事件与 `linkSend` 帧、限额与审计；`paths.rs` 路径映射与排除清单；`files.rs` 的 `status` / `ls` / `read` / `tail` / `write`；`run.rs` 本机命令（主人卡、待审项、同步屏障合并、流式输出与外传闸门）；`talk.rs` 的 `ask` / `tell` / `wait` / `inbox`、来信认领与回复回传、连续轮数暂停与联调接管；`host.rs` 是宿主注入接口 `LinkHost`（密钥扫描与本机执行，由 `coda-runtime` 实现）。Coda 打开的终端在环境前导里写 `bin/coda-local` 与 `bin/coda-launch`，导出 `CODA_LOCAL`、`CODA_LINK_SOCKET`、`CODA_LINK_TERMINAL`；联调开启时 `claudeCode` / `codex` / `agy` 经 `coda-launch` 补齐 `PATH`（其中 `claudeCode` / `codex` 自动挂上 `coda-local mcp`，`agy` 1.5 无会话级 MCP 参数，经命令行使用 `coda-local`）。
  - `remoteExec.rs`：结构化短命令通道（`ExecOptions` / `ExecOutput`），供探针、tmux 管理与痕迹统计使用，不干扰 TUI 画面。
  - `remoteShell.rs`：远端 shell 约定（`shellQuote`、受管 `tmux -L coda-harness -f /dev/null`、唯一可写缓存目录 `${XDG_CACHE_HOME:-~/.cache}/coda-harness/` 与上传目录表达式）。
  - `tmux.rs` / `persist.rs` / `probe.rs`：受管 tmux 会话（独立 socket、空配置、受管选项、`session-closed` 清理钩子与滚轮私有键：程序在备用屏就发方向键，否则进入回滚模式；真人按键、粘贴与 Harness 写入前由 `terminal.rs` 补退出键）、断线接回监督与只读探针（只列合规受管会话，带前台程序与当前目录）；会话名前缀的本机短标识由宿主经 `RemoteHub::useMachineId` 以设备标识派生，未注入时退回数据目录里的 `localId.json`。
  - `uploads.rs` / `sftp.rs`：文件与截图上传（每主机一条 SFTP 会话、流水线写入与前台优先降档、按键 1 GiB 配额）；`hubFiles.rs` / `sweep.rs` / `housekeeping.rs`：远端痕迹统计与清理、连接后与每小时清扫。
  - `forwards.rs` / `hubForwards.rs` / `portHints.rs` / `portScan.rs`：本机 `127.0.0.1` 正向端口转发、终端输出中的端口提示与远端监听端口发现（`ss -ltnp`，没有时读 `/proc/net/tcp*` 与 `/proc/*/fd`，补进程名与工作目录）。
  - `agentApi.rs` / `hubAgent.rs`：本地 Harness 原生工具（`vps*`）所用的中枢接口与类型：会话总览、Harness 开新会话、接管 / 交还 / 收回、借用许可。
  - `adapter.rs` / `claudeTui.rs` / `codexTui.rs` / `agyTui.rs`：`claudeCode` / `codex` / `agy` / `generic` 适配器，按屏幕特征识别输入框（含窄终端截断占位符与 `agy` 媒体附件提示）、空闲 / 工作中 / 等待主人、对话框种类与稳定指纹。
  - `agentCtx.rs` / `tracker.rs` / `procTree.rs`：每终端的适配器状态与跟踪任务（画面去抖判定、进程快照识别手动启动的 CLI、定位会话记录）。
  - `transcript.rs`：Claude Code / Codex / Antigravity（`agy`）会话记录（JSONL）规范化与增量读取，偏移只前进到完整行末尾；`agy` 只读会话日志的进程/会话对应关系与 `brain/<uuid>/.system_generated/logs/transcript.jsonl`，绝不触碰认证凭据文件。
  - `keys.rs` / `sendPipeline.rs`：消息清洗、语义按键表与发送流水线（分段 bracketed paste、回显与会话记录核对、对话框代批防护，每步经控制权凭据写入）。
  - `agentRead.rs`：读屏（含变化行与历史）、零轮询等待、会话记录分页与非交互执行。
  - 中栏 CC 内核（[`docs/harnessTermViewDesign.md`](../../docs/harnessTermViewDesign.md)，只用原版 TUI、不用 `claude -p`）：`convApi.rs` 为条目、元数据、分页、实时层、中栏输入与 CC 会话索引类型；`transcriptView.rs` 把 Claude Code 会话记录映射成展示级条目（`user`、`attachment.queued_command` 与 `queue-operation` 中的 `<task-notification>` 统一解析为结构化 `taskNotification` 条目，不落入消息流或排队队列，并保留 `toolUseResult` 的异步/后台字段）；`transcriptTail.rs` 为订阅了中栏会话的终端开 `tail -c +N -F` 长时流（`StreamClass::Tail`，每主机 4 条，无人订阅后保留 20 秒宽限期，不可用时按偏移轮询），并维护有界纯内存热缓存（最多 16 个终端、每终端 300 条，绝不落盘，终端结束即释放）；按 `sessions/<pid>.json` 自适应跟上 `/clear`、`/resume` 换文件，订阅后才出现的小文件从开头读；`hubConversation.rs` 为倒读分页、基于 `?after=` 的增量追平（活跃跟读流命中热缓存时 0 次 SSH，否则单次压缩正向读增量并在变短或超限时回退末页）、单条全文与子代理记录（`subagents/agent-<id>.jsonl`）；`liveRegion.rs` 为实时层（读后端屏幕输入框之上的当前回合：转圈行、正在生成的正文、运行中工具输出尾部、排队消息，60 ms 节流推 `term.live`，与跟读同一任务并行；等待主人时带编号菜单与指纹，始终带终端页脚上的权限模式与运行中后台任务计数片段 `background`，并跳过屏幕上的后台任务完成提示行）；`ccSessions.rs` 为本机索引 `ccSessions.json`（只存元数据）与新建（可带 `--model` / `--effort`）/ 续接（`--resume`，换掉原条目并沿用标题、创建时间与工程）/ 改名与 `lastSessionId`、`ended` 回写 / 删除 / 认领已有终端 / 远端历史；终端结束不动索引，`hubConversation.rs` 的 `ccConversationPage` 按索引在远端定位会话记录只读分页；受管 tmux 会话同时被接回多次时只开一个终端（`attachLock`）；`sendPipeline.rs` 的 `compose` 按真人输入写入（收回 Harness 控制权、工作中 CC 原生排队、`Ctrl+U` 加退格清空半句、编号菜单按位作答带指纹核对、`mode` 按 `Shift+Tab` 切权限模式并核对页脚、`modelPick` 在模型选择器里移高亮后按 `s` 只改本会话、`switchModel` 自己开 `/model` 按名称移到目标并按 `←` / `→` 调思考强度后按 `s`，出错按 `Esc` 关掉；从不回车）；实时层不取转圈行下的 `Tip:` 等附注，会话记录里的 `informational` 系统提示不进会话，`/model`、`/effort` 的输出折进元数据的模型与思考强度。端到端测试 `tests/termViewE2e.rs`（默认忽略）用 `tests/fixtures/fakeClaude.sh` 在测试 sshd 上模拟 CC TUI。
  - `syncApi.rs` / `hubBrowse.rs` / `hubSync.rs`（H2a）：远端文件栏与工作树镜像同步的路由类型与 `RemoteHub` 方法。
  - `browseOps.rs` / `browseXfer.rs` / `stageCache.rs`（H2a）：远端文件栏的单步操作（路径归一、列目录、文本 / 图片预览、批量查询路径类型 `statPaths`（`files/stat`，各项并发、跟随符号链接，供远程终端的文件路径链接）、新建与删除，删除拒绝根目录与家目录及其上级）、批量上传下载（先写临时名再改名）与拖出暂存（`<data>/harness/dragCache/`，暂存标识只收 32 位十六进制）；`RemoteHub::validateDragPaths` 校验交给外壳的原生拖拽路径。
  - `execStream.rs`：长时流式 `exec` 通道（同步引擎的改动监听与批量传输，各最多 2 条，复用同一条 SSH 连接）。
  - `sync/`（H2a / H2b，同步引擎，对外只经 `RemoteHub` 的同步方法暴露）：
    - 存储与状态：`store.rs`（`syncBindings/index.json` 与绑定目录布局）、`db.rs`（`state.db` 三方基准索引）、`runtime.rs`（单绑定状态机、脏路径与 `sync.status` 节流）、`lifecycle.rs`（恢复、创建、暂停、更新与删除）、`preflight.rs`（开启前预检，点名差异文件里属于两端未提交改动的）。
    - 规则与检测：`rules.rs`（基于 `ignore` 的两端对称过滤）、`localScan.rs` / `localWatch.rs`（本机扫描与 `notify` 监听；macOS / Windows 在同步根注册单条原生递归监听并在回调与 `loops.rs` 中过滤 `.git` 内部、`.codaSync-*` 临时文件与排除规则，避免逐目录注册耗尽目录 FD，Linux 保持非递归目录树监听并在 blocking 线程补挂新建子目录）、`remoteScan.rs` / `remoteWatch.rs`（远端一次往返扫描，改动检测依次用 `inotifywait`、`git status`、`find`）、`heads.rs`（两端 `HEAD` 与分支切换暂停）、`worktree.rs`（远端工作树列表与新工作树提示、切换工作树：补扫与推回、按远端摘要重定基准、以远端为准对齐、本机 git 跟随；嵌套工作树两端不同步）。
    - 对账与传输：`classify.rs` / `cycle.rs` / `loops.rs`（三方对账、一轮同步与三条后台循环，磁盘与 SQLite 阻塞操作转入 `spawn_blocking`）、`pack.rs`（`tar` + `zstd` 打包拉取与 SFTP 流式小批量，逐条目校验且文件写入落入 blocking 线程）、`landing.rs`（本机原子落盘，仅在最终落盘替换临界区按目标文件加 `WriteQueue` 写锁，不在网络传输期持锁）、`push.rs`（远端暂存区推回）、`trash.rs`（本机回收目录）、`names.rs`（路径与名字校验）、`resolve.rs`（暂停、冲突、待审与恢复）、`history.rs` / `gitLocal.rs`（`git bundle` 历史回流与切换工作树后本机 `HEAD` 跟随，以及按 git 对齐、信任门用的只读批量查询）、`gitAlign.rs`（首次按 git 对齐：按远端路径历史与本机 `HEAD` 判定哪一端较新并写成基准记录，预检给出预计结果）、`gitTrust.rs`（信任门的本机 git 例外：待审内容与本机可信引用同路径版本相同时不待审）、`record.rs`（删除绑定时留存同步记录，重建同一对目录时供首次对齐判断本机是否改过）、`conflictOrigin.rs`（冲突两端的来历：修改时间、远端提交与本机版本最接近的远端提交）、`worktreeProject.rs`（工作树工程：两端在主工作树旁新建或打开工作树、本机取入提交并 `git worktree add`、开新绑定并记下来历；归档前置检查、未同步文件与会话并入主工程、远端改动存入 stash 后移除工作树，完成后广播 `sync.worktreeArchived` 并注明来自界面还是对话工具）。
    - H2b：`live.rs`（实时双向推送、本机熔断与越权写记录）、`writer.rs`（单写者令牌、同步屏障与「交回远端」提示）、`handoff.rs`（同步屏障与推回）、`merge3.rs` / `base.rs`（基于行的三方合并与基准内容库 `base/<sha256>`）、`deferral.rs`（回合读后延迟落盘与本机写者申请判定）。
  - `syncTools.rs`（H2a / H2b）：`vpsSyncStatus` / `vpsSyncHandoff` 与同步工作区信任门在 `RemoteHub` 一侧的取数、拼卡与批准（工作目录不在任何绑定内时，取其内有待审项的子目录绑定，卡片注明子目录；绑定的本机目录不能与已有绑定互相包含）；弹卡、拒绝措辞与工具注册在 `coda-runtime`。远端文件名展示前去控制字符并截断。
  - `gitReview.rs` / `gitApi.rs`（H3）：远端 Git 改动只读审阅（`git/status`、`git/diff`），所有 git 调用清除定位类环境变量、禁用 fsmonitor / 外部 diff / textconv、路径按字面匹配并加引号。
  - `helper/`（H2b，可选会话级远端助手）：`artifact.rs`（本机助手包定位与验签，包目录 `<data>/harnessAgent/`）、`deploy.rs`（启动前校验远端 SHA-256、缺失或不符时经 SFTP 上传到 `<缓存根>/agent/<版本>/`）、`session.rs`（JSON 行协议会话）、`engine.rs`（把助手的列举、状态、哈希、监听转为引擎数据结构，失败即回退无代理方案并暂停重试 10 分钟）、`delta.rs`（大文件按块差分拉取与推回）。主机级同意按主机保存，缺省不使用。
  - 多跳 `ProxyJump`（H3）落在 `hosts.rs` / `connection.rs` / `sshConfig.rs`：`jumpHostId` 指向直接前驱，沿链上溯最多 4 跳，成环、缺失或超限以 `JUMP_HOST_INVALID` 拒绝，逐跳校验主机公钥与逐跳重连检查。
- `src/acp/`（外部 ACP 内核中枢，首期官方 `agy acp`，详见 [`docs/harnessAcpDesign.md`](../../docs/harnessAcpDesign.md)）：`AcpHub` 为应用级常驻入口，供 `crates/codaRuntime` 的 `/api/harness/acp/*` 13 条严格本机路由调用。严守合规红线 `C-1`～`C-6`：
  - `mod.rs` / `api.rs`：`AcpHub`、`AcpError` 与前后端共享序列化类型（与 `packages/contracts/src/harnessAcp.ts` 逐字段对应）。在 `available_commands_update` 中，命令名称、描述和可选的 `input.hint` 经映射传给输入框。
  - `agy.rs`：探测本机已安装的官方 `agy` 可执行文件、校验 `agy --version` / `agy acp --help`；公开参数白名单构造（`acp` 与可选 `--sandbox`；默认绝不附 `--dangerously-skip-permissions`，只在主人开启「完全访问」并确认后附加，`A-D12`；禁传内部旗标）；固定如实申报 `clientInfo.name = "Coda Harness"`。
  - `process.rs`：复用 `coda_core::supervisor::processGroup`（Unix 守护进程组 / Windows Job Object）托管子进程与有界 `stderr` 环形缓冲，停服无残留。
  - `protocol.rs`：ACP v1 双向异步 JSON-RPC 2.0 传输（支持并发 `session/prompt` Steering、通知流与反向 RPC `session/request_permission` / 提问答复）。`initialize` 只声明表单提问能力 `clientCapabilities.elicitation.form`，`agy` 据此把 ask_question 发成 `elicitation/create` 表单（带 `sessionId`、`toolCallId` 与 `requestedSchema`）；其他提问模式回 `-32602`，没有 `sessionId` 的请求级提问直接回 `cancel`。回复与通知走同一条入站通道按到达顺序交付，等待方拿到回复时之前的通知都已处理完。
  - `mapper.rs`：解析实测 `agy 1.5.0` 的 `initialize`、`session/{list,new,load,set_config_option}`、`session/update`（含 `config_option_update`、`current_mode_update`、`available_commands_update`、`tool_call` Diff 与用量）及百分号编码路径；`agy` 只给旧版 `modes` 时合成为模式配置项（切换走 `session/set_mode`）。
  - `hub.rs`：托管单连接多会话、`status(false)` 轻量探测本机 `agy` 安装态（不提前拉起常驻子进程）、`session/load` 历史回放捕获、工作区文件附件边界校验、待决权限/提问挂起回执、单条多路复用 NDJSON 事件流（每条流排队上限 4096 行，排满即摘掉该流让页面重连对齐，不悄悄丢帧）、回合结束后仍有非守护后台命令或 `agy` 自己接着输出时的后台运行态 `background`（规则见设计 §4.3）及非机密设置落盘（`<data>/harness/acpSettings.json`、`<data>/harness/acpSessions.json`，凭据零接触；设置含远程工具包注入开关 `remoteToolkit`、完全访问 `fullAccess` 与记住的会话模式 `mode`）；主人切换的会话模式写入 `mode`，之后新建与载入的会话按它补切（`A-D12`）；会话建立与载入时经 `McpInjector`（`inject.rs`，由 `coda-runtime` 实现，本 crate 不反向依赖）在 `mcpServers` 注入远程工具包 stdio 条目并在会话结束时吊销授权，污点会话的权限请求带 `tainted` 并去掉 `allow_always` 类选项（`A-D11`）；仅在用户真实发送首条消息后写入会话索引，且 `listSessions` 仅返回本机 Coda Harness 登记过的可完整回放历史会话，屏蔽无法通过 ACP 回放旧消息的外部 Antigravity App 会话。
- `agent/`（独立 workspace 成员 `coda-harness-agent`，二进制 `codaHarnessAgent`，H2b）：远端助手程序，只经 SSH `exec` 通道 stdio 说 JSON 行协议，输入结束即退出；`watch.rs`（inotify 监听）、`list.rs`、`digest.rs`、`write.rs`（按块原地写入，旧版本入远端回收目录）、`rules.rs`、`paths.rs`（拒绝 `..`、绝对路径、符号链接父目录与 NUL）、`wire.rs`。协议 2 起另有远程联调三件：`link.rs`（`linkOpen` 后在 `<缓存根>/run/` 监听 Unix 套接字，`SO_PEERCRED` 核对 UID，请求转成 `link` 事件、`linkSend` 帧原样转回）、`client.rs`（`link` 子命令，即远端的 `coda-local`）与 `mcp.rs`（`coda-local mcp`，stdio MCP，10 个工具）。刻意不依赖 `coda-harness`，以 `[profile.agent]`（体积优先）构建 Linux x86_64 / aarch64 musl 静态二进制，由 `apps/desktop/shell/scripts/packHarnessAgent.ts` 签名发布。

## 后续演进

- 已实现（H1a-1）：`russh` + `ring` 多路复用连接、`PtyHub` 唯一终端应答者与 `vt100` 屏幕、单条多路复用事件流、路由与钥匙串凭据。已实现（H1a-2）：独立 `tmux -L coda-harness -f /dev/null` 确认式持久化与断线接回、单跳 `ProxyJump`、`-L` 转发与端口提示、文件与截图上传及三级自动清理、远端痕迹管理。已实现（H1b）：原生 TUI 适配器操控、发送流水线与人机同控（接管、借用、真人收回），供 `coda-runtime` 的 `harnessRemote` 内置插件 8 个 `vps*` 工具调用。已实现（H2a）：SFTP 远端文件栏（拖进、拖出、下载到…）、远端 → 本机单向镜像与显式推回（熔断、待审、回收目录、冲突、`git bundle` 历史回流、跨 App 绑定锁）、`vpsSyncStatus` / `vpsSyncHandoff` 与信任门。已实现（H2b）：实时双向与单写者令牌、基准内容三方自动合并、运行时写者申请与读后延迟落盘接线、可选会话级远端助手。已实现（H3）：多跳 `ProxyJump`（最多 4 跳）与远端 Git 只读审阅视图。已实现（远程工具包 T1–T4）：`vps*` 工具补齐到 24 个，外部授权收件箱（`toolkit.rs`）供 agy 会话与对外 MCP 授权使用，设计见 [`docs/harnessRemoteToolkitDesign.md`](../../docs/harnessRemoteToolkitDesign.md)；2026-12-07 首轮实机验收的 7 个缺陷已修复，待复验。远程与外部 ACP 前端入口均已移除本机预览开关并在正式构建默认开放；M6 独立 `Coda Harness` App 发布验收尚未开始，须待用户同意与真实设备。已知限制（find 模式下远端删除仅 60 秒全量对账可见、读后延迟只认 `read`、写者申请只认 `write` / `edit`、信任门只拦 `bash` 等）见设计文档 §10.3。完整立项与架构设计详见 [`docs/harnessRemoteDesign.md`](../../docs/harnessRemoteDesign.md)。

## 常用命令

```sh
CARGO_NET_OFFLINE=true cargo check --locked -p coda-harness
CARGO_NET_OFFLINE=true cargo clippy --no-deps --locked -p coda-harness -- -D warnings
```
