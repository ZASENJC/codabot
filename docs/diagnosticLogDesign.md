# 客户端诊断日志立项设计（LG1–LG4）

> 状态（2026-12-09）：**LG1–LG4 已实现并合入 `dev`，待实机验收**（§10 拍板项均按推荐执行；立项分支 `plan/diagnosticLog`，PR #74 已于 2026-12-09 合并）。实现与本文的出入见 §14。

## 1. 目标与决策

### 1.1 背景

客户端现在没有统一的日志系统，出了问题主人和开发者都看不到后端发生了什么：

- **前端**：`apps/desktop/web/src/lib/feedback.ts` 把 `console` 错误与警告、`/api` 失败请求、错误提示、页面切换、未捕获异常脱敏后记在内存（最多 200 条，关页面即丢），只在主人点「提交反馈」时随反馈发出，另在启动错误页展示。
- **Rust 后端**：没有接入任何日志门面，也没有日志文件和 panic 钩子；出错只靠散落的 `eprintln!`（`codaRuntime` 59 处、桌面外壳 16 处、`codaCore` 3 处、`codaHost` 1 处）。Windows 正式版是 `windows_subsystem = "windows"`，stderr 直接丢掉；macOS 从访达启动同样看不到。
- **子进程**：同一个可执行文件以 worker 形态另起的插件编译、文档解析、远程桌面子进程，stderr 一律接到 `Stdio::null()`，worker 崩溃后只剩一个 `worker_crashed` 状态。
- **5xx 原因丢失**：白皮书 §2.5 规定 5xx 对外文案统一为「服务暂时不可用，请稍后再试」，真实原因既不返回也不落盘，反馈里只能看到前端记下的一行「请求失败 500」。
- **更新助手**：`codaUpdate` 在主程序退出后独立运行，失败时没有任何记录，而更新失败恰恰最难事后排查。
- 依赖树里已间接带入 `log`（`reqwest`、`russh`、`rustls`、`keyring-core` 等）与 `tracing`（`rmcp`、`hyper-util`、Tauri 插件），它们的输出目前也全部丢失。

### 1.2 目标

- **一处落盘**：桌面三端、Android 本机宿主与更新助手的后端事件、前端错误，统一写进数据目录的 `logs/`，跨重启保留、按天切分、总量封顶。
- **反馈带上后端日志**：主人提交反馈时，「附带运行日志」带上前后端合并后的最近日志，5xx 能按请求编号对上后端原因。
- **主人能拿到**：设置里能看占用、打开文件夹、导出、清空、临时开详细日志。
- **默认安全**：日志只存本机，不自动上传；写盘前统一脱敏；对话内容与凭据绝不进日志。
- **防回退**：后续代码不能再用 `eprintln!` / `println!` 记录运行状态。

### 1.3 不做的事

- **不自动上传**：没有后台上报、没有远程日志收集；日志只在主人点「提交反馈」并勾选「附带运行日志」时发出，导出由主人发起。
- **不做应用内日志查看器**：桌面直接「打开日志文件夹」，Android 走导出分享；查看器以后确有需要再立项。
- **不抓原生崩溃**：WebView、段错误、`abort` 这类进程级崩溃不做 minidump 与符号化，只记 Rust panic 与「上次异常退出」。
- **不是模型工具**：日志属于系统设施（`AGENTS.md`「工具化与 MCP」中的纯系统设施），不做 Coda 工具、不进对外 MCP。日志里可能混有外部文本，让模型读日志有提示注入风险。
- **范围外**：线上 Web 后端 `apps/lite/server`（容器日志）、各 Cloudflare Worker（Workers 日志）、Harness 远端助手 `coda-harness-agent`（stderr 经 SSH 通道回到本机）、iOS 瘦客户端。

### 1.4 已定决策

| 编号 | 决策 |
| --- | --- |
| `LG-D1` | 范围为客户端：桌面主进程、其 worker 子进程、更新助手 `codaUpdate` 与 Android 本机 Rust 宿主（§3）。 |
| `LG-D2` | 日志只存本机数据目录 `<data>/logs/`，不写安装目录与当前工作目录；绝不自动上传（§3.2）。 |
| `LG-D3` | 后端用 `tracing` 门面；订阅者、三方 `log` 桥接与写盘器都在 `coda_core::diagnostics` 自写，不引入新的三方 crate（`tracing`、`log`、`chrono` 已在依赖树）（§4）。 |
| `LG-D4` | 一行一条的文本格式，消息内换行转义为 `\n`（§4.2）。 |
| `LG-D5` | 按天一个文件，单文件 10 MB 后续写 `.1`、`.2`；保留 7 天且总量 ≤ 50 MB（Android ≤ 20 MB）（§4.3）。 |
| `LG-D6` | 默认 Coda 自有模块（`coda_` 开头）`info`、三方库 `warn`；「详细日志」把自有模块提到 `debug`，24 小时后自动恢复；开发构建默认 `debug` 并同时输出到终端（§4.4）。 |
| `LG-D7` | 内容红线与写盘前统一脱敏；本机文件保留路径，导出与反馈时主目录替换为 `~`（§5）。 |
| `LG-D8` | worker 子进程的 stderr 由父进程接管写入主日志；MCP stdio worker 不写文件；`codaUpdate` 单独写 `update.log`（§6）。 |
| `LG-D9` | panic 钩子记录 panic；桌面启动写「运行中」标记、正常退出删除，下次启动发现残留即记「上次没有正常退出」并提示可反馈；Android 进程常被系统回收，不做此提示（§7）。 |
| `LG-D10` | 网关统一中间层记录 5xx 与慢请求；5xx 响应带 `x-coda-request-id`，前端反馈日志记下编号（§8.1）。 |
| `LG-D11` | 本机页面把前端警告、错误、失败请求与页面切换批量汇入后端日志；接力与配对设备页面不汇入（§8.2）。 |
| `LG-D12` | 反馈的「附带运行日志」在前端缓冲之外合并后端最近的 `error` / `warn`，反馈契约（含日志级别枚举）不变（§8.3）。 |
| `LG-D13` | 设置 →「隐私」新增「诊断日志」分组（§9）。 |
| `LG-D14` | 根目录 `clippy.toml` 禁用 `eprintln!`、`println!`、`dbg!`，确需输出到终端处显式 `#[allow]` 并注明（§4.5）。 |

## 2. 现状与可复用件

| 已有 | 位置 | 本立项怎么用 |
| --- | --- | --- |
| 前端日志缓冲与反馈 | `apps/desktop/web/src/lib/feedback.ts`（`record()`、`redact()`、`watchConsole/Fetch/Xhr/Toasts`） | 保留为前端唯一采集点，加一个批量汇入后端的出口 |
| 反馈收集端 | `apps/feedback`（`parseReport()`，日志 ≤ 200 条、文本与日志 ≤ 64 KB） | 契约不变 |
| 上游错误脱敏 | `coda_core::model::redact::redactSensitiveText`（Bearer、`sk-` 类密钥等） | 作为写盘前脱敏的规则来源，抽成日志可复用的入口 |
| 工具结果脱敏 | `coda_runtime::approval::redact::redactSecrets`（按键名） | 结构化字段按同一键名规则脱敏 |
| 数据目录 | `coda_core::storage::DataRoots::resolve`（外壳 `layout.rs`） | 日志根目录为 `<data>/logs/` |
| 进程组与 worker | `coda_core::supervisor::processGroup`、各 `tryRun*Worker()` | 改为接管 stderr |
| 在文件夹中显示 | `routes/files/openFile.rs`（`FileReveal`） | 「打开日志文件夹」复用同一实现 |
| Android 导出 | `mobilePlugin.kt` 的导出文件能力 | 导出日志走同一通道 |
| 路由守卫 | `routes/guard.rs`（`relayLocalOnly`、`pairedLocalOnly`） | 新路由全部列入本机限定 |
| 保存文件 | `apps/desktop/web/src/lib/saveFile.ts`（桌面系统保存对话框、Android 导出分享） | 导出日志直接复用 |
| 凭据形态脱敏 | `coda_core::model::redact` 内的 Bearer、`sk-`、JWT 规则 | 抽到始终编译的 `coda_core::redact`，模型与日志共用 |

## 3. 总体结构

### 3.1 进程与写入者

```text
桌面主进程（唯一写入者：<data>/logs/<日期>.log）
 ├─ tracing 事件 + 三方 log 记录 ──────────────┐
 ├─ 网关中间层（5xx / 慢请求）─────────────────┤
 ├─ POST /api/diagnostics/logs（本机页面汇入）─┤→ 脱敏 → 有界队列 → 写盘线程
 └─ worker 子进程 stderr（按行，带 worker 名）─┘
更新助手 codaUpdate（唯一写入者：<data>/logs/update.log）
Android 本机宿主（进程内，同主进程结构）
MCP stdio worker（不写文件，stderr 归外部 MCP 客户端）
```

每个文件只有一个写入进程，不做跨进程文件锁。同机多个独立 App 各有自己的数据目录，日志各自一份；开发构建落在工作树 `.tauriDev/logs/`。

### 3.2 目录与文件

```text
<data>/logs/
  20261209.log        当天主日志
  20261209.1.log      当天超过 10 MB 后的续写
  update.log          更新助手（≤ 1 MB，满了轮换为 update.1.log）
  running.json        运行中标记（pid、版本、启动时间），正常退出删除（仅桌面）
  verbose.json        详细日志的截止时间
```

文件名遵守全仓小驼峰与无短横线规则。数据目录解析失败时日志无法落盘：启动阶段的事件先进内存缓冲，解析成功后补写；解析失败则仍由启动错误页展示原因（与现状一致）。

## 4. 后端实现

### 4.1 模块与依赖

- 新增 `coda_core::diagnostics`（`crates/codaCore/src/diagnostics.rs`，始终编译），提供：`init()`（主进程）、`initStderr()`（worker）、运行时开关详细日志、panic 钩子、运行中标记、读取最近的问题、导出与清空、保留清理、`forwardStderr()` 与 `appendUpdateLog()`。桌面外壳、Android 外壳、各 worker 与 `codaUpdate` 共用。
- 不引入新的三方 crate：`tracing` 订阅者自写（不需要 span 上下文，只实现事件），三方 `log` 记录经自写的 `log::Log` 桥接（只收 `warn` 以上）；`tracing`、`log`、`chrono` 已在依赖树，`coda-core` 及用到的 crate 改为直接依赖。
- 不用 `tracing-appender`：它只按时间轮换、没有单文件与总量上限。写盘器自写：有界队列（8192 条）+ 单独写盘线程，队列满时丢弃并计数，恢复后补一行「丢弃 N 条」，绝不阻塞异步运行时。
- 时间用本地时间带时区偏移。

### 4.2 格式（`LG-D4`）

```text
2026-12-09T10:20:30.123+01:00 WARN rust coda_runtime::memory::vector 记忆向量索引失败，稍后重试 error="..."
2026-12-09T10:20:31.004+01:00 ERROR web route=/coda 未处理的 Promise 拒绝：TypeError: ...\n    at ...
2026-12-09T10:20:32.551+01:00 ERROR worker:docExtract pid=4242 exit=139 最后输出：...
```

依次为时间、级别、来源（`rust`、`web`、`worker:<名>`、`update`）、模块或上下文、消息、结构化字段。一条事件恒为一行，便于用文本编辑器查看，也便于按行解析出最近日志给反馈。

### 4.3 轮换与保留（`LG-D5`）

- 跨天或当前文件超过 10 MB 时换文件；启动时与每次换文件时清理：删除 7 天前的文件，再按从旧到新删到总量 ≤ 50 MB（Android ≤ 20 MB）。
- 预估正常使用下 `info` 级每天远低于 1 MB；详细日志开启时上限兜底。

### 4.4 级别（`LG-D6`）

| 场景 | Coda 自有模块（`coda_*`） | 三方库 |
| --- | --- | --- |
| 正式版默认 | `info` | `warn` |
| 「详细日志」开启（24 小时后自动关闭） | `debug` | `warn` |
| 开发构建 | `debug`，同时输出到终端 | `warn` |
| 环境变量 `CODA_LOG=debug`（仅开发者排查） | `debug` | `warn` |

「详细日志」的截止时间存日志目录的 `verbose.json`，跨重启有效，便于排查启动问题；运行时直接生效，不需重启。不放 `settings.json`：前端保存设置是整份覆盖，后端单独写的字段会被冲掉。

只把 `coda_` 开头的模块当作自有模块：codacli 内核（crate 名 `coda`）与其他三方库只记 `warn` 以上，避免对话内容经三方库的日志进入文件。

### 4.5 迁移与防回退（`LG-D14`）

- 现有约 79 处 `eprintln!` 按语义改为 `tracing::error!` / `warn!` / `info!`，消息原文不变，变量改为结构化字段。
- 例外保留终端输出：MCP stdio worker 的帮助与参数错误（stdout 是协议通道，stderr 给外部客户端看）、`codaUpdate` 的命令行输出、远端助手 `coda-harness-agent`；这些位置显式 `#[allow(clippy::disallowed_macros)]` 并注明原因。
- 根目录新增 `clippy.toml`：`disallowed-macros` 禁用 `std::eprintln`、`std::println`、`std::dbg`。只作为 `cargo clippy` 的规则，不新增检查脚本。

## 5. 内容边界与脱敏（`LG-D7`）

### 5.1 可以记

启动与退出（版本、产品、平台、构建档、数据目录类型）、各子系统的状态变化与失败（更新、账号与令牌刷新、接力连接、外部 MCP、Harness 远程连接与同步、例行任务、媒体任务、插件安装）、HTTP 状态码与上游错误码、耗时、worker 退出码、panic。

### 5.2 绝不记

对话正文、提示词、模型输出、工具调用参数与结果、文件内容、剪贴板、任何凭据（令牌、API Key、Cookie、密码、私钥、口令）、带查询串的完整 URL、邮箱、远端主机的 IP（记不透明主机标识）。新增日志点在代码审查时按此清单核对。

### 5.3 统一脱敏

- 写盘线程对每条格式化后的行过一遍脱敏：复用 `redactSensitiveText` 的规则（Bearer、`sk-` 等密钥前缀、JWT），结构化字段键名命中白皮书 §4.4 的敏感键名正则时值替换为 `[REDACTED]`，URL 去掉查询串与账密。
- 前端汇入的条目在前端已经过 `feedback.ts` 的 `redact()`，后端再过一遍。
- 本机文件保留路径（排查需要）；导出与随反馈发送时把用户主目录替换为 `~`。
- 脱敏按规则匹配，不能保证百分之百；这是日志只存本机、发出前必须主人确认的原因。

## 6. 子进程与更新助手（`LG-D8`）

- **worker 子进程**（插件编译、文档解析、远程桌面）：stderr 由 `Stdio::null()` 改为管道，父进程起读取线程，每行以来源 `worker:<名>` 写入主日志（单行截断 4 KB，每个 worker 每分钟限 200 行，超出计数）。worker 自身用 `initStderr()` 初始化为「只写 stderr」模式，不直接写文件；worker 里的 panic 经同一钩子写到 stderr 再被转写。异常退出由各自的调用方按退出状态记录。
- **远程桌面 worker** 现为 `env_clear()` 启动，接管 stderr 不改变其环境隔离。
- **MCP stdio worker**：由外部 MCP 客户端启动，不写数据目录日志，stderr 保持原样交给外部客户端。
- **`codaUpdate`**：它的 stdout / stderr 本身是与外壳之间的 JSON 协议，不能拿来写日志。外壳启动助手时经环境变量 `CODA_UPDATE_LOG` 传入 `<data>/logs/update.log` 的绝对路径，助手按行追加（≤ 1 MB，满了轮换一次），记录会改动安装的操作（下载、验签、交接、换装、回滚、就绪确认）的结果与错误；外壳这一侧在调用助手失败时也写主日志。助手启动新版本时不把该变量传下去。

## 7. 崩溃与异常退出（`LG-D9`）

- **panic 钩子**：记录 panic 消息、源码位置与线程名，写入后同步刷盘，再交给原有钩子。正式版不带调试符号，回溯只有地址，默认不记回溯；详细日志开启时附带。
- **运行中标记**（仅桌面）：外壳在单实例确立后初始化日志并写 `running.json`，Tauri 正常退出（`RunEvent::Exit`）时删除。下次启动发现残留，记一条 `WARN 上次没有正常退出`（附上次版本与启动时间），并在界面右上角用现有反馈通知样式提示「Coda 上次没有正常退出」，点「报告给开发者」打开带日志的反馈弹窗；同一次只提示一次。
- 系统关机、强制结束进程同样会留下标记，提示文案不下「崩溃」的结论。

## 8. 网关、前端与反馈

### 8.1 网关中间层（`LG-D10`）

- 在原生路由总入口 `ControlRoutes`（`handle` 与 `handleVerified`，本机、同账号接力、配对设备与 Android 本机都经过这里）统一记录：响应为 5xx，或返回响应头前耗时超过 10 秒（事件流在返回响应头时即计时结束，不受影响）时记一行：方法、路径（不含查询串）、状态码、耗时、错误码、请求编号。
- 错误码由 `TurnError` 生成响应时随响应扩展带出；更具体的原因由各链路在出错处记录（LG4 补齐关键链路），入口只补上下文。
- 5xx 响应附加响应头 `x-coda-request-id`（随机 8 字节十六进制），对外文案仍是「服务暂时不可用，请稍后再试」；前端 `watchFetch` / `watchXhr` 记录失败请求时带上该编号，反馈里的前端行与后端行按编号对上。

### 8.2 前端汇入（`LG-D11`）

- `feedback.ts` 的内存缓冲与采集点不变（接力页面、线上 Web 也照旧使用）。
- 本机页面（桌面 WebView、Android 未连接电脑时的本机模式）另把全部条目每 2 秒或满 50 条批量发到 `POST /api/diagnostics/logs`（`error` 记 ERROR，`warn` / `request` 记 WARN，`toast` / `route` 记 INFO）；页面隐藏或卸载时用 `fetch(..., { keepalive: true })` 补发。用被观察前的原始 `fetch` 发送，发送失败直接丢弃，不重试、不再记录（避免自激）；宿主返回 403 / 404 / 503 时本次会话停止汇入。
- 该路由列入 `relayLocalOnly` 与 `pairedLocalOnly`，只接受本机页面；单次请求 ≤ 64 KB、≤ 100 条，单条截断 4 KB，后端按 `source=web` 写入。

### 8.3 反馈附带日志（`LG-D12`）

- 本机页面打开反馈弹窗时取一次 `GET /api/diagnostics/recent`：后端最近的 `error` / `warn`（不含前端汇入的条目，前端自带一份），最多 200 条，主目录已替换为 `~`。勾选「附带运行日志」时与前端缓冲按时间合并，从最新往前放，仍受 200 条与 64 KB 上限约束。
- 反馈收集端是生产服务，契约不变：日志级别只认 `error`、`warn`、`request`、`toast`、`route`，所以后端只带 `error` / `warn`；来源写进消息前缀（如 `[rust coda_runtime::memory::vector]`、`[worker:docExtract stderr]`、`[rust panic]`；`update.log` 不进反馈，助手失败时外壳另记一条）。弹窗里「查看将发送的内容」照常显示合并后的全部条目。
- 后端不可达或非本机页面时只带前端缓冲（与现状一致）。

## 9. 设置入口（`LG-D13`）

设置 →「隐私」在「匿名使用统计」之后新增「诊断日志」分组，一行状态 + 少量按钮，视觉按 `docs/designSystem.md`：

- **状态行**：「诊断日志只保存在本机，保留 7 天」+ 当前占用（如「3.2 MB」）。
- **操作**：「打开文件夹」（仅桌面）、「导出」（全部日志按时间拼成一个文本文件 `codaLogs<日期>.log`，经现有 `saveFile()`：桌面弹系统保存对话框，Android 走导出分享）、「清空」（二次确认，清空后继续写新文件）。导出内容已把主目录替换为 `~`。
- **详细日志**：开关，开启后显示截止时间，24 小时后自动关闭。
- 对应路由（`/api/diagnostics/*` 共 8 条）：`POST logs`（前端汇入）、`GET recent`（反馈用）、`GET status`、`GET export`、`POST clear`、`POST verbose`、`POST reveal`（仅桌面）、`POST previousExit`（取走上次没有正常退出的记录）。全部要求本机来源的应用页面，并列入 `relayLocalOnly` 与 `pairedLocalOnly`；Android 本机模式经 `mobileLocalApiAllowlist` 放行（`reveal` 除外）。

## 10. 拍板记录（2026-12-09）

主人确认全部按推荐执行：

| 问题 | 结论 |
| --- | --- |
| 日志格式 | 一行一条文本（人能直接读，按行可解析） |
| 保留策略 | 7 天且 ≤ 50 MB（Android 20 MB） |
| 设置入口位置 | 「隐私」 |
| 上次没有正常退出的提示 | 做（LG4） |
| 开发方式 | 立项分支 `plan/diagnosticLog` + Draft PR；全部阶段完成后合入 `dev` |

## 11. 接口与实施登记清单

- `crates/codaCore`：新增 `diagnostics.rs` 与 `redact.rs`（`model/redact.rs` 改为调用它）；`bin/codaUpdate.rs` 写 `update.log`。
- `apps/desktop/shell`：`desktop.rs` / `mobile.rs` 初始化日志；`RunEvent::Exit` 删除运行中标记；`update.rs` 给助手传日志路径；外壳 `eprintln!` 迁移。
- `crates/codaRuntime`：新增 `routes/diagnostics.rs`（8 条路由）并登记 `Route::lookup`、`guard.rs` 本机限定、`mobile/gateway.rs` 白名单；`ControlRoutes` 入口记录 5xx 与慢请求；`TurnError` 响应带错误码扩展；三个 worker 接管 stderr；`eprintln!` 迁移；`codaHost` 1 处。
- `packages/contracts/frontendApi.json`：登记新路由。
- `apps/desktop/web`：`lib/feedback.ts`（汇入出口、请求编号、反馈合并后端问题、上次没有正常退出的提示）、`components/feedback/feedbackNotice.vue`、`components/settings/panels/privacy.vue`（诊断日志分组）。
- 根目录 `clippy.toml`；根 `Cargo.toml` workspace 依赖。
- 文档：`docs/botMode.md`「问题反馈」段、`apps/feedback/readme.md`（日志来源前缀说明）、`crates/codaCore/readme.md`、`crates/codaRuntime/readme.md`、`docs/developerWhitepaper.md` §2.3（日志属于凭据红线范围，补一句指向本文）、`docs/docMap.md`、`docs/readme.md`。

## 12. 分期与验证

按仓库规定不新增测试模块，每段只跑已有检查并做手动验证；本机开发服务器缺 GTK，桌面界面部分须在 macOS / Windows 实机验证。

| 阶段 | 内容 | 验证 |
| --- | --- | --- |
| **LG1 后端落盘** | `diagnostics` 模块、桌面与 Android 初始化、写盘器与保留清理、统一脱敏、panic 钩子、`eprintln!` 全量迁移、`clippy.toml`、worker stderr 接管、`codaUpdate` 的 `update.log`、路由入口 5xx 记录与 `x-coda-request-id` | `cargo check --workspace --locked`、受影响 crate `cargo clippy --locked`；Linux 无界面跑网关与 worker：人为触发 5xx、worker 退出与 panic 看日志；灌满测试上限看轮换与清理；Windows 正式版构建确认能写日志 |
| **LG2 前端汇入与反馈** | 汇入路由、`feedback.ts` 批量发送与请求编号、反馈取合并日志、契约登记 | 各包 `typecheck`；反馈弹窗「展开查看完整内容」核对前后端条目与 `~` 替换；接力页面确认不汇入 |
| **LG3 设置入口** | 「诊断日志」分组、导出、打开文件夹、清空、详细日志 24 小时 | 实机：导出文本内容、清空后继续写、详细日志到期自动关闭；Android 导出分享 |
| **LG4 关键链路与异常退出** | 按 §5.1 给更新、账号、接力、外部 MCP、Harness 远程、例行任务、媒体任务补日志点；运行中标记与「上次异常退出」提示 | 实机强杀进程后重启看提示与日志；各链路人为断网 / 令牌过期看记录 |

## 13. 风险与限制

- 正式版无调试符号，panic 回溯只有地址；原生崩溃不在覆盖范围。
- 脱敏是规则匹配，不保证覆盖所有写法；靠「只存本机 + 发出前主人确认 + 内容红线」三层兜底。
- 写盘队列满时会丢日志（计数可见），换取不阻塞业务。
- `eprintln!` 迁移触及约 79 处、跨 5 个 crate，必须一次迁完再上 `clippy.toml`，否则 clippy 会报错。

## 14. 实施记录（2026-12-09）

- **检查**：`cargo clippy --workspace --exclude coda-desktop --locked --all-targets` 通过（新增代码无告警；`routes/workspaceCollab/toolkit.rs` 的 `never_loop` 与另外十余条告警在 `dev` 上已存在，未在本次处理）；`coda-desktop` 在带 GTK 的一次性 Linux 构建容器里单独 `cargo clippy`；`apps/desktop/web` `vue-tsc` 通过；`packages/contracts` `validate:inventory` 通过（新增 8 条路由）。
- **与设计的出入**：
  - 根 `Cargo.toml` 没有改：`tracing`、`log`、`chrono` 已在依赖树里，各 crate 直接声明，`Cargo.lock` 只多了依赖行，没有新包。
  - 前端补发用 `fetch` 的 `keepalive`，不用 `sendBeacon`（`sendBeacon` 不能带 `application/json`，宿主的 JSON 解析会当作空正文）。
  - 前端全部级别都汇入（含 `toast`），便于对照用户看到的提示。
  - 一直往终端写的保留处：`桌面服务：http://127.0.0.1:<端口>` 一行（发布前启动检查从 stdout 读端口）、MCP stdio 入口、`codaUpdate` 的 JSON 协议输出、Harness 远端助手、构建脚本与端到端验证，均以 `#[allow(clippy::disallowed_macros)]` 注明原因。
  - Harness 远程连接只记主机编号、状态码与错误码，不记主机地址与用户名（运行日志在反馈收集端只存私有后台，仍按最少原则）。
  - worker 子进程在外壳 `main()` 里按「第一个参数以 `--coda-` 开头」统一调用 `initStderr()`；MCP stdio 入口同样只写 stderr，stderr 归外部客户端。
- **审查后补充**：
  - panic 消息默认只留前 160 字，并在 `` of ` `` 处截断（切片越界与 `unwrap()` 的消息可能带出被处理的原文），详细日志开启时保留全文；panic 行在队列满时最多等 1 秒再放弃。
  - 前端汇入防刷屏：页面每分钟最多 120 条、连续重复的消息合并为「上一条重复 N 次」；后端对 `web` 来源再限每分钟 300 条，超出的记一行跳过计数。页面关闭时的 keepalive 补发从最新条目往前装，不超过 60 KB。
  - 先脱敏再截断；日志目录在运行中被删时自动重建；当天重启或总量清理删掉前面的分片时，接着当天最大的分片号写。
  - `Route::lookup` 先把路径转成小写再匹配，路由表里写 `/api/diagnostics/previousexit`；前端与契约仍写 `previousExit`。
- **待实机验收**：Windows / macOS 正式版写日志与轮换、强杀后「上次没有正常退出」提示、设置页导出 / 清空 / 打开文件夹 / 详细日志、Android 本机模式汇入与导出分享、反馈预览里的后端条目。
