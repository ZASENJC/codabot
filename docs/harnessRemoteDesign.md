# Coda Harness 远程 VPS 侧边栏、真实 TUI 操控与本地工作树镜像设计

> 本文所述本机守卫约束原始内核、终端与配置路由。经电脑逐台批准的交互会话使用[可信接力专用接口](./iosNativeDesign.md)，不直接访问上述路由。

> 状态（2026-12-10）：H1a-1 至 H3、远程工具包 T1–T4、远程联调 L1–L4（含 `L-D13`）与远程终端会话视图 TV0–TV5（含 `TV-D14`～`TV-D20`）均已合入 `dev` 并默认开放，镜像同步已改为全手动（§6.2）；决策 `H-D1`～`H-D23` 已拍板；Mac / Windows 实机验收待做（§10.1 各阶段「进度」、§10.3），M6 独立 `Coda Harness` App 发布验收尚未开始，须待用户同意与真机。远程工具包、远程联调与远程终端会话视图分见 [`harnessRemoteToolkitDesign.md`](./harnessRemoteToolkitDesign.md)、[`harnessRemoteLinkDesign.md`](./harnessRemoteLinkDesign.md)、[`harnessTermViewDesign.md`](./harnessTermViewDesign.md)。
> 权威边界：全仓通用红线服从 [`AGENTS.md`](../AGENTS.md)（其「工具化与 MCP」已登记本能力的例外：全局 MCP 令牌看不到，对外只经作用域授权开放），客户端单 Rust 宿主、凭据隔离、锁语义与跨语言契约服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)，客户端构建链去 Bun 与原生内置工具规范服从 [`docs/nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md)，产品系列归属与双安装形态规则服从 [`docs/productFamily.md`](./productFamily.md) 第 1–6 节，前端视觉与交互服从 [`docs/designSystem.md`](./designSystem.md)。本文档是 **Coda Harness 远程 VPS 工作区、真实 SSH TUI 侧边栏、原生 TUI 操控、本地工作树镜像同步与单向隔离架构** 的唯一设计文档。

---

## 1. 产品定位与已定立项决策

### 1.1 目标场景与核心价值

日常 AI 编程中，开发者常将远程 Linux VPS 作为高隔离、长在线的算力与外部 CLI Agent（如 Claude Code、Codex、远端 `codacli`）运行环境，但构建打包、本地安装包验证、真机/桌面临时测试以及截图素材等操作仍离不开本机（macOS / Windows）。

本立项将 **Coda Harness** 升级为 **「本地安全控制面 + 远端真实 CLI/TUI 沙箱 + 本地原生构建镜像」** 协同工作台，打通四个闭环：

1. **侧边栏真实 SSH 终端**：在 Harness 右侧边栏直接连接远程服务器，以完整交互式真彩色 TUI 运行服务器上的 `claude`、`codex` 或任意 shell 工具，经独立 `tmux` 会话保活（配置前弹窗确认），文件与截图可直接拖进远端 TUI。
2. **人机同控远端 Agent**：真人直接在侧边栏操作 TUI；在本地 Coda Harness（`codacli` 内核）会话里讨论后，可经授权卡把侧边栏会话交给 Harness 接管（也可经授权开新会话）。Harness 读取终端画面与远端 CLI 自身的会话记录，像真人一样向同一个原生交互 TUI 粘贴消息、按键推进；真人随时立即收回控制权，远端正在运行的任务不受影响。
3. **本地工作树镜像与拖文件**：把远端项目工作树同步为本机真实原生文件夹（零系统驱动，macOS 与 Windows 体验一致；不做 OS 级挂盘），在本机以 SSD 原生速度构建、安装、测试，并可由本地 Harness 在该目录接力开发后推回远端（两端改动只检测、由主人手动同步，§6.2）；文件可直接拖进远端终端或文件栏，也可从文件栏拖到本机。
4. **严格单向隔离**：本地 Harness 可同时操作本机与远端；协议层、终端层与凭据层杜绝远端 VPS 及远端 Agent 读写、探测或反控本机；同步过来的内容一律视为不可信输入，在本机执行或加载前经主人确认。

### 1.2 关键立项决策（H0 2026-12-05，同日 H0.1～H0.3 修订）

| 编号 | 议题 | 决定 | 落实章节 |
| --- | --- | --- | --- |
| `H-D1` | 平台与安装形态 | 仅支持桌面端（Windows x64、macOS arm64、Linux x64，优先保障 **macOS 与 Windows 开箱即用零驱动**）；远端仅支持 Linux（x86_64 / aarch64）；同时服务 Coda Bot 内置 Harness 模块与独立 `Coda Harness` App，严守 M7（不进线上 Web、不进移动端） | §2.3 |
| `H-D2` | SSH 引擎、加密栈与认证 | `crates/codaHarness` 采用 `russh` + `russh-sftp`：以 `default-features = false` 关闭其默认的 `aws-lc-rs`，显式启用 `ring` 与所需算法 feature（`ring` 已在根锁文件，不引入 OpenSSL / `aws-lc` 工具链）；单连接多路复用 PTY、`exec`、SFTP 与 `-L`（开启 `nodelay`，传输调优见 `H-D20`）；认证支持本机 ssh-agent（只用于认证、绝不转发）、本机私钥文件引用、导入私钥入钥匙串、密码与 keyboard-interactive；H1a 起导入 `~/.ssh/config` 并只读参考 `~/.ssh/known_hosts` | §3.1、§4.1 |
| `H-D3` | 终端管线 | 单 PTY：Rust `PtyHub` 是**唯一终端应答者**（光标位置、设备属性等查询只由 Rust 依 `vt100` 状态回答，前端 `xterm.js` 吞掉同类查询不作答）；`vt100` 网格提供当前屏，tmux 模式的历史回滚取 `tmux capture-pane`；前端（重）订阅先收整屏快照再收增量；中文与 emoji 宽度两端固定同一 Unicode 版本 | §4.3 |
| `H-D4` | 会话持久化与确认 | 远端独立 `tmux -L coda-harness -f /dev/null`（不读取、不修改 `~/.tmux.conf`），受管选项含 `prefix None`、`mouse off`、`window-size latest`、`status off`、`session-closed` 清扫钩子与滚轮私有键（§4.5）；首次为某主机配置持久化或安装 tmux 前必须弹窗列明参数或命令并经用户确认；未装 tmux 时可用普通终端 | §4.4 |
| `H-D5` | 本地文件打通与分段交付 | 主力为零驱动**工作树镜像**（原生 APFS / NTFS 目录）；`.git/` 两端各自独立、任何模式都不同步，提交历史经 `git bundle` 回流；同步**全手动**：两端改动只检测，远端改动由主人点「同步到本机」才落地、本机改动点「推回远端」才推送，不做任何自动同步（2026-12-10 起；此前 H2a 的实时单向镜像与 H2b 的实时双向、单写者令牌、越权写均已移除）；补充侧边栏 SFTP 文件栏；**不做 OS 级挂盘**（网络文件系统、WinFsp、macFUSE 与系统云盘框架均不采用，本机构建速度与零驱动优先） | §6.1、§6.2、§6.9 |
| `H-D6` | 过滤与熔断 | 三档过滤（跟随 `.gitignore` 默认 / 全量 / 自定义），两端只用仓库内规则并由本机下发同一份规则集；新增变更熔断之外，增加删除熔断与两端 `HEAD` 变化自动暂停 | §6.3、§6.4 |
| `H-D7` | 三层解耦配置与跨 App 绑定锁 | 「VPS 主机档案」「同步映射与基准索引」「本地工作区目录」三层拆开：前两者存本机 `<data>/harness/`（私钥、密码、口令只进 `codaCore` 系统钥匙串），绝不向项目目录写同步配置；同一本地目录同一时刻只允许一个同步绑定生效，由扩展 `coda_core::lease` 的跨 App 绑定锁保证 | §3.1 |
| `H-D8` | 落点与防覆写 | 同步按工程配置：本机端限定在左侧当前已打开的工程之内（工程根目录或其子目录，子目录可在工程目录树中选择或新建），不再新建工程之外的独立本地目录（早期方式 A 建立的绑定照常运行）；上下级目录不能各自绑定（禁止嵌套）；双边非空且有差异时强制三选一初始化方向，绝不静默覆盖；双边均为 git 仓库时先比 `HEAD` 与工作区改动，只比对差异集合 | §3.2 |
| `H-D9` | 工作区切换与连接保活 | 镜像目录统一纳入左上角现有工程下拉框（带 `☁ <hostAlias>` 与同步态指示）；右侧 SSH 连接池应用级常驻，切换左侧工作区或暂离 Harness 均不断线；首页空态提供 `[连接远程 VPS]`，同步栏提供 `[在左侧 Harness 打开]` | §3.3、§7.1 |
| `H-D10` | 单向隔离与信任门 | 协议、终端、凭据三层硬隔离：不实现 `-A`/`-R`/X11 且显式拒绝服务端发起的此类通道；OSC 52 读永久禁用、写默认禁用；凭据不出 Rust。同步内容一律视为不可信输入：远端改动命中可执行配置或 Agent 指令文件时进入「待审」，本地构建、执行类工具与指令加载前必须经主人确认；回合污点护栏默认开启；外传闸门阻止本地 Agent 被诱导把镜像目录以外的本机内容发往远端。**例外**：主人按同步绑定开启的远程联调（[`harnessRemoteLinkDesign.md`](./harnessRemoteLinkDesign.md)），远端可经本机发起的助手通道读写该绑定的本机工作区、请求本机命令（默认逐条弹卡，可按绑定切换「智能允许 / 完全访问」，见 `L-D13`）并与联调会话往来；协议层约束不变 | §4.5、§6.8、§9 |
| `H-D11` | 回环流式通道 | 保持 `crates/codaCore/src/gateway/guard.rs` 拒绝 HTTP Upgrade 的边界：每个页面只开**一条多路复用流**（`GET /api/harness/remote/events`），按订阅推送全部终端与同步事件，规避回环网关 HTTP/1.1 下 WebView 同主机 6 连接上限；输入走 `POST .../input`，前端单飞队列合并按键并附 `inputSeq`，服务端按序去重 | §4.2 |
| `H-D12` | 工具暴露与路由守卫 | 原生工具（H0.2 定 10 个，远程工具包 T1 补齐到 24 个，§8.2）由 `crates/codaHarness` 实现、经 `crates/codaRuntime` 注册进 `ToolCatalog`，以 `botToolGroups` 折叠组 `"harnessRemote"` 按需展开；只对本机桌面主人的 Harness 与 Coda 对话回合开放（接力、配对设备、例行任务、群聊协作与连接器回合不展开），全局 MCP 令牌看不到；2026-12-06 起另经作用域授权开放给 agy 会话与主人签发的对外 MCP 客户端（[`harnessRemoteToolkitDesign.md`](./harnessRemoteToolkitDesign.md) `T-D7`）；`/api/harness/remote` 登记进 `relayLocalOnly` 与 `pairedLocalOnly`，全部路由（含 GET 与事件流）要求本机来源的严格守卫 | §2.3、§8 |
| `H-D13` | 原生 TUI 操控 | 本地 Harness 只经远端 CLI Agent 的**原生交互 TUI** 操控它，不使用 `claude -p`、`codex exec --json` 等无头结构化委派；参照 Magpie（`yetone/magpie`）`internal/tuidrive` 与 `internal/claudetui` 的做法，以 Rust 原生重写 CLI 适配器（就绪/忙碌/空闲/对话框判定、清洗后分段粘贴、回显确认、回车重试至会话记录出现、从会话记录读回答）；信任、登录、权限类对话框只由真人或主人授权卡作答 | §5.1–§5.4、§5.6 |
| `H-D14` | 拖文件、截图直达与自动清理 | 拖进终端的任意文件或粘贴的图片经 SFTP 上传到远端 `~/.cache/coda-harness/uploads/<terminalId>/`，再把远端路径粘贴进 TUI（图片额外确认 `[Image #n]`）；按住 Option / Alt 拖入则放进终端当前目录并长期保留；本机不生成临时副本；上传目录三级自动清理：CLI 已读入会话即删、终端会话结束即删（tmux `session-closed` 钩子在远端兜底，不依赖本机在线）、连接时与连接期间定时清扫孤儿与超期文件；文件栏支持拖进上传与拖出到本机（经本机拖拽缓存发起系统原生拖拽） | §5.7、§4.6、§6.9 |
| `H-D15` | 同步可恢复性 | 覆盖与删除前旧版本先入回收目录（本机 `<data>`、远端 `~/.cache/coda-harness/trash/`）；冲突副本不进工作树；小文本保存基准内容以自动合并不重叠修改；不跨端传播 mtime | §6.6 |
| `H-D16` | 可选会话级远端助手 | H2b 起可选：经确认上传已签名的远端助手二进制，只在 SSH 会话期间经 `exec` 通道 stdio 运行、断开即退出，提供 inotify、远端哈希与增量传输；无助手时回退无代理方案。协议 2 起可在远端缓存目录的 `run/` 下监听一个 Unix 套接字，供远程联调使用 | §6.10 |
| `H-D17` | 端口转发与自动提议 | 仅本机回环 `-L` 正向转发；识别终端输出中的 `localhost:<port>`（开发服务、远端 CLI 登录回调）时提议一键转发并打开；主机栏「端口转发」弹层主动发现远端监听端口并可手动添加，转发按工程记住、重连或重启 Coda 后自动恢复；打开本机浏览器只由用户点击 | §4.1、§7.1 |
| `H-D18` | 人机同控 | 每个终端有明确控制权：默认「我控制」，本地 Harness 只能读，单次发送须逐次弹授权卡（借用）；在对话中经授权卡交给 Harness 接管后可连续操作，经授权卡可开新会话；真人在终端按任意键或点「收回」立即收回控制权，触发收回的按键不发往远端，远端正在运行的任务继续运行；接管随发起回合结束自动交还（远程联调开启「联调期间可接管」时例外，接管持续到联调结束） | §5.5 |
| `H-D19` | 本地构建闭环 | 每个镜像绑定可保存本地构建命令；状态条「同步并在本地构建」先执行同步屏障，再交由左侧 Harness 在本机执行并在对话中展示结果；Harness 可把失败日志发回远端 CLI 修复并循环 | §6.11 |
| `H-D20` | 传输性能与前台优先 | 终端与传输共用一条 SSH 连接（不另开数据连接）；开启 `nodelay`；客户端不对终端数设硬上限（以服务器 `MaxSessions` 为准，仅在遇拒时记录观测上限作后台并发退让），短命令、SFTP 与流式后台通道各设并发上限并在通道临时紧张时退避重试；上传把 SFTP 并发用满服务端每通道 2 MiB 窗口，下载与大文件按剩余配额多通道并行；增量改动超过阈值改走 `tar` + `zstd` 打包流；终端有输入或交互延迟上升时批量传输自动降档，每台主机可设速率上限 | §4.1、§6.12 |
| `H-D21` | 工作树跟随 | 同步绑定记下仓库主工作树与当前同步的工作树；状态条「工作树」下拉列出远端仓库的全部工作树，远端新建工作树时提示「开成新工程 / 让当前工程改为同步它 / 忽略」；切换前确认本机没有未推回改动、冲突与待审，再以新工作树为准对齐——内容相同的按远端摘要跳过传输，被覆盖与删除的本机文件进回收目录，被忽略的构建缓存保留；本机 git 只移动 `HEAD`、分支引用与暂存区跟到同一提交；本机始终是同一个工程文件夹，新建终端默认进入当前工作树；嵌套在当前工作树里的其他工作树与仓库两端都不同步 | §6.1、§7.1 |
| `H-D22` | 工作树工程与工作区文件夹规范 | 一个工作树对应一个本机文件夹、一个 Harness 工程与一条同步绑定，会话随工程归属，同一工程里的会话不分绑不同工作树；两端一致的同级布局 `<仓库目录名>.worktrees/<名称>/`，名称取分支名；本机工作树一律取自本机主克隆（`git worktree add`）；`.agent/` 等本机专属目录硬排除；新建、左栏分组、归档（只归档本机 / 两端归档，分支保留、会话并入主工程）与对话内开工作树（`vpsWorktreeOpen`） | §3.4 |
| `H-D23` | 按 git 对齐与信任门的本机 git 例外 | 删除绑定时留存同步记录（每个文件最后一次两端一致的摘要，30 天），重建同一对目录时先按记录判断本机是否改过；冲突页标出两端修改时间、远端提交与较新的一端，并给出本机版本最接近的远端提交（§6.6、§6.13）。远端同步目录是 git 工作树的根目录（本机不是 git 仓库，或与远端同源）时，开启同步不再三选一，**按 git 对齐**：两端内容不同的文件用 git 判断哪一端较新——本机是远端历史里的旧版本就更新（远端已删除的删本机），只有本机改了的留在「待推回」，两端相对本机 `HEAD` 都改了的先三方合并、合并不了才进冲突；首次对齐不改动远端，本机落后时 git 再跟到远端提交（§6.13）。信任门对远端写入的受控文件，内容与本机 git 可信引用（本机从 origin 等取到的 `refs/remotes/*`、对齐前本机检出的提交）里同一路径的版本相同时不再待审；待审列表按「远端已提交 / 未提交」分组确认（§6.8）。对齐之后两端改动只检测、由主人手动同步（§6.2） | §3.2、§6.2、§6.6、§6.8、§6.13 |

### 1.3 修订依据（源码对照结论，H0.1 与 H0.3）

| 评审发现 | 源码依据 | 修正 |
| --- | --- | --- |
| 复用 `guard::localClient` 挡不住接力与配对设备 | `crates/codaRuntime/src/routes/guard.rs`：`localClient` 只限制 `RequestSource::Local`；`/api/harness` 只在 `pluginPrefixes`，仅拦配对设备的非 GET 写请求 | `H-D12`、§8.3 |
| 与「新能力须同时经对外 MCP 暴露」冲突 | `AGENTS.md`「工具化与 MCP」 | `H-D12`，`AGENTS.md` 登记例外 |
| 按是否连上 VPS 动态增减工具，与项目做法不一致且打破提示缓存前缀 | `packages/bot/src/index.ts` 的 `botToolGroups` + `loadTools` 折叠组（Science、Workspace 已采用） | `H-D12`、§8.1 |
| 普通文件夹的工程租约不跨进程，内置 Harness 与独立 Harness App 可能同时绑定同一目录 | `crates/codaCore/src/lease.rs`：跨进程互斥只覆盖含 `.coda.json` 的工程 | `H-D7`、§3.1 |
| `russh` 默认 feature 带入 `aws-lc-rs` | crates.io `russh` 默认 feature 表 | `H-D2`、§2.2 |
| 每个终端一条流会耗尽连接 | `crates/codaCore/src/gateway.rs` 只提供 HTTP/1.1（`http1::Builder`） | `H-D11`、§4.2 |
| `HarnessHost` 没有请求与流能力 | `packages/harness/src/host.ts` | §7.2 |
| `isHarnessRoutePath` 尚无调用方 | `crates/codaHarness/src/lib.rs` | §8.4 |
| `russh` 客户端默认关闭 `nodelay`（Nagle 算法开启），接收窗口 2 MiB，收到数据即补充窗口并推入每通道有界队列 | `russh` 0.66 `client::Config::default()`（`window_size: 2097152`、`nodelay: false`、`channel_buffer_size: 100`） | `H-D20`、§4.1、§6.12 |
| `russh-sftp` 默认每个文件 16 个并发写请求 × 32 KiB，在途仅 512 KiB | `russh-sftp` 4.0 `client::Config::default()` | `H-D20`、§6.12 |
| OpenSSH 服务端默认每条连接最多 10 个会话通道，每通道接收窗口固定 2 MiB | `sshd_config(5)` 的 `MaxSessions`；OpenSSH `CHAN_SES_WINDOW_DEFAULT` | `H-D20`、§4.1、§6.12 |

---

## 2. 总体架构与 Crate 边界

### 2.1 总体架构

```mermaid
flowchart TB
  subgraph frontend["前端 @coda/harness（packages/harness，经 HarnessHost v6 通信）"]
    header["顶栏统一工程下拉框（本地工程 + ☁ 镜像工程）"]
    left["左主区：本地 Coda Harness 对话（codacli）<br/>开发本地/镜像目录 + 经原生 TUI 操控右侧远端 Agent"]
    right["右栏远程面（终端 / 文件视图）<br/>远程终端(xterm.js 多 Tab) · 远端文件(SFTP)"]
  end

  subgraph runtime["crates/codaRuntime（harness feature 按构建档链接）"]
    routes["/api/harness/remote/* 原生路由<br/>relayLocalOnly / pairedLocalOnly + 严格本机守卫"]
    events["单条多路复用事件流<br/>GET /api/harness/remote/events"]
    catalog["ToolCatalog + reviewToolCall()<br/>折叠组 harnessRemote"]
  end

  subgraph harnessCrate["crates/codaHarness（纯 Rust 远端引擎）"]
    sshPool["SshSessionPool（russh + ring，应用级常驻）"]
    ptyHub["PtyHub（唯一终端应答者 + vt100 网格 + 快照/增量）"]
    adapters["TuiAdapters（claudeCode / codex / agy / generic）<br/>就绪·对话框·粘贴回显·会话记录"]
    syncEngine["SyncEngine（工作树镜像 + state.db + 回收目录）"]
    hostStore["HostStore / KnownHosts / SyncBindingStore"]
  end

  subgraph core["crates/codaCore（共用底层权威原语）"]
    vault["Vault（系统钥匙串，明文不出 Rust）"]
    io["DataRoots · WriteQueue · Leases（含跨 App 绑定锁）"]
    gw["Gateway（HTTP/1.1 回环唯一入口，禁 Upgrade）"]
  end

  subgraph vps["远端 VPS（隔离执行域，无法反向访问本机）"]
    tmux["tmux -L coda-harness -f /dev/null<br/>claude / codex / agy / shell 原生 TUI"]
    remoteDir["远端项目工作树（.git 独立）"]
    cache["~/.cache/coda-harness/<br/>uploads · trash · 可选助手"]
  end

  frontend -- "本机回环 HTTP：1 条事件流 + POST" --> gw --> routes
  routes --> events
  left --> catalog --> adapters
  adapters --> ptyHub
  routes --> harnessCrate
  hostStore --> vault
  hostStore --> io
  syncEngine --> io
  ptyHub --> sshPool
  syncEngine --> sshPool
  sshPool == "严格单向出站 SSH（无 -A / -R / X11）" ==> tmux
  sshPool == "同连接复用 SFTP / exec / 可选 -L" ==> remoteDir
  sshPool ==> cache
```

### 2.2 分层语言栈与 Crate 单向依赖边界

严格遵循 [`docs/productFamily.md`](./productFamily.md) §3.3 与 [`docs/developerWhitepaper.md`](./developerWhitepaper.md) §2.2、§2.6：

| 层级 | 目录 / Crate | 语言栈 | 核心职责与约束 |
| --- | --- | --- | --- |
| **Harness 远端原生引擎** | `crates/codaHarness` | **原生 Rust** | SSH 连接池、主机指纹校验、tmux 探针与受管会话、`PtyHub`、TUI 适配器、工作树镜像引擎与 SFTP 客户端；仅依赖 `coda-core`、`coda-contracts` 与跨平台第三方 crate（`russh` 以 `default-features = false` + `ring` 及显式算法 feature 引入，另有 `russh-sftp`、`vt100`、`notify`、`rusqlite`、`ignore` 等）；`ring` 自带 C/汇编但已在根锁文件，不新增工具链；**不引入 OpenSSL / `aws-lc`**，实施验收要求 `cargo tree -i aws-lc-sys` 与 `cargo tree -i openssl-sys` 为空；**严禁反向依赖 `coda-runtime`** |
| **宿主路由、工具装配与审查** | `crates/codaRuntime` | **原生 Rust** | 在 `harness` Cargo feature 门控下挂载 `/api/harness/remote/*` 路由（`routes/harnessRemote/`）与严格本机守卫、在 `routes/guard.rs` 清单登记、把 `harnessRemote` 工具注册进 `ToolCatalog`、执行 `reviewToolCall()` 与一次性 `ApprovedCall` 校验 |
| **底层原语与凭据权威** | `crates/codaCore` | **原生 Rust** | `DataRoots::resolve`、`WriteQueue`、`Leases`（扩展跨 App 同步绑定锁，复用其现有 Windows 命名互斥与 Unix 文件锁）、系统钥匙串 `Vault`（复用 `chunkedSecretLimit = 16 KiB` 分片存储私钥与密码）与回环 `Gateway` |
| **前端模块包** | `packages/harness`（`@coda/harness`） | **Vue 3 + TypeScript** | 侧边栏多 Tab `xterm.js` 终端、SFTP 文件栏、主机管理与同步引导弹窗、顶栏统一工作区切换（工作区内为三栏右栏的远程面，空态保留独立远程侧边栏）；不导入 `apps/*` 或其他模块包，宿主交互只经 `HarnessHost` v6 |
| **策略与跨语言契约** | `packages/bot`、`packages/contracts` | **纯逻辑 TypeScript** | `packages/bot` 登记 24 个工具的审查分级、折叠组 `"harnessRemote"`、借用 / 接管 / 开新会话授权卡、对话框代批强制授权、回合污点护栏与外传闸门；`@coda/contracts` 升级 `harnessHostVersion`（H1a-1 升至 3，引入 `checkBox` 升至 4，融合三栏编程工作台升至 5，ACP 内核接入升至 6）并同步 C4 `frontendApi.json` |

### 2.3 双安装形态与门控边界

沿用 [`docs/productFamily.md`](./productFamily.md) §3 规则，Coda Bot 内的 Harness 模块与独立 `Coda Harness` App 共用同一套后端 crate 与前端包：

| 维度 | 形态一：装入 Coda Bot 的 Harness 模块 | 形态二：独立 `Coda Harness` 桌面 App |
| --- | --- | --- |
| **构建链接与分发** | `coda-harness` 随宿主常驻链接；前端 `@coda/harness` 按需下载同版本 Ed25519 签名包（`kind: "harness"`，`harnessHostVersion = 6`） | 构建档仅链接共用核心 + `coda-harness`（不含 Work / Science 后端）；`@coda/harness` 随安装包内置 |
| **模块关闭与删除行为** | 关闭界面或删除前端包前，先弹窗提示并优雅断开活跃 SSH 连接、暂停后台同步（受管 tmux 会话在远端继续运行；保留 `<data>/harness/`、钥匙串凭据与本地镜像文件夹）；Work / Science 独立 App 通过 `--no-default-features` 完全裁剪本能力 | 常驻启用，使用独立数据目录（`data-harness`）与独立钥匙串条目 |
| **同机共存** | 两种形态数据目录不同、各存一套主机档案与同步绑定；同一本地目录的同步绑定由跨 App 绑定锁互斥，后绑定方返回 `409` 并提示占用方 | 同左 |
| **Work 覆盖层嵌入（`embedded: true`）** | 已移除（2026-12-08）：Work 画布工作台不再内嵌 Harness 覆盖层，`harnessPage` 的 `embedded` 模式一并删除 | 无 Work 覆盖层 |
| **非本机调用边界** | 线上 Web（`--mode web`）、Android、同账号接力与局域网配对设备均不得直接调用原始路由：`/api/harness/remote` 列入 `routes/guard.rs` 的 `relayLocalOnly` 与 `pairedLocalOnly`，路由再过要求 `RequestSource::Local` 的严格守卫（含 GET 与事件流）；工具组不在这些来源的回合展开，对外 `/mcp` 只认本机签发的作用域授权、全局令牌看不到（§8.1） | 同左，仅限本机桌面主人 |

---

## 3. 配置数据模型、工作区归属与切换逻辑（`H-D7`～`H-D9`、`H-D22`）

### 3.1 全局数据目录、凭据与认证

所有主机配置、指纹与同步元数据保存在经 `coda_core::storage::DataRoots::resolve` 解析的本机数据目录下，**绝不写入任何项目源码目录**：

```text
<data>/harness/
  sshHosts.json        # 非机密主机档案（hostId、alias、host、port、username、authKind、vaultHandle?、keyPath?、defaultRemoteDir?、jumpHostId?、persistencePreference、idleCloseMinutes?、helperConsent）
  localId.json         # 读不到设备标识时退回的本机短标识（§4.4 第 3 项）
  knownHosts.json      # 主机公钥（host:port → keyType + sha256Fingerprint + confirmedAt + source）
  syncBindings/
    index.json         # bindingId → localDirectory ↔ hostId:remotePath + filterMode + rules + limits + buildPresets
    <bindingId>/
      state.db         # 三方基准索引（relPath、baseSha256、size、mode、localSeenMtime、remoteSeenMtime、origin、reviewState、conflictState）
      base/            # ≤ 1 MiB 文本文件的基准内容（按 sha256 内容寻址，用于三方合并）
      conflicts/       # 冲突时另一端的版本（不进工作树）
      trash/           # 本机被覆盖或删除的旧版本（按日期分目录，默认保留 7 天）
  dragCache/           # 拖出暂存（<stageId>/，拖拽结束即删，启动与每 10 分钟清扫超过 1 小时的残留）
  syncRecords/         # 删除绑定时留存的同步记录（§6.13，保留 30 天）
  toolkitGrants.json   # 对外 MCP 授权（只存令牌摘要）；toolkitRuntime.json 记当前 /mcp 地址（见 harnessRemoteToolkitDesign.md §5）
  linkConfig.json      # 远程联调智能允许的判断模型（harnessRemoteLinkDesign.md §16.4）
  ccSessions.json      # 中栏远程 TUI 会话索引，只记元数据（harnessTermViewDesign.md §6.2）
  ccCache/<主机>/      # 中栏远程会话记录的本机缓存（TV-D20，0700 / 0600，总量 512 MiB）
<data>/harnessAgent/   # 可选远端助手包（签名声明与各架构二进制，主人同意后下载；独立于 harness/ 以免被模块包安装整理）
```

- **认证方式（`authKind`）**：
  - `agent`：经本机 ssh-agent 签名完成认证（macOS / Linux 经 `SSH_AUTH_SOCK`，Windows 经 OpenSSH 命名管道或 Pageant，以 `russh` 实际支持为准），支持 1Password、Secretive、硬件密钥等不可导出私钥的场景；**只用于认证，绝不向远端转发 agent**。
  - `keyFile`：引用本机私钥文件路径（如 `~/.ssh/id_ed25519`），仅 Rust 宿主读取，口令入钥匙串。
  - `vaultKey`：导入私钥正文（PEM / OpenSSH，通常 0.5–4 KiB）存入 `codaCore` 钥匙串（复用 `chunkedSecretLimit = 16384 B` 分片），`sshHosts.json` 只记 43 字符随机 `vaultHandle`。
  - `password`：登录密码入钥匙串。
  - 服务器要求 keyboard-interactive（如 TOTP）时运行期弹窗作答，提示文字标明「来自服务器」，答案不落盘。
- **凭据密封（白皮书 §2.3）**：前端表单只把凭据提交给本机受控路由写入钥匙串，不回传明文，不入 `settings.json`、会话 JSONL 与日志；钥匙串不可用时直接返回 `503`/`403`，绝不降级为磁盘明文。
- **复用 `~/.ssh` 生态**：可从 `~/.ssh/config` 导入非机密字段（`Host`、`HostName`、`User`、`Port`、`IdentityFile`、`ProxyJump`），按 OpenSSH 规则求值：同一指令先出现者生效，第一个 `Host` 之前的全局指令对所有主机生效，`Host` 块内的 `Include` 只在该块命中时生效且其后的指令仍属该块，`Match all` 视同全局，其余 `Match` 块逐条列出、不支持的指令按名字汇总列出（导入列表里默认收起；Harness 已有等效内置行为的保活、`IdentitiesOnly`、连接复用、日志与 `known_hosts` 维护类指令不列）；配置未写 `User` 时用本机登录名（`USER` / `USERNAME`），读不到则该条目标为「缺少用户名」不可导入，不猜测 `root`。导入只是复制，不回写该文件，之后改动配置不会自动生效：导入对话框把已存在的同名主机与配置当前的导入结果逐项比对（地址、端口、用户名、ssh-agent / 本机私钥文件认证、可映射的跳板链（含 `user@host:port` 写法的跳板）；钥匙串私钥与密码认证不比对），列为「可更新」并展示差异，由用户勾选后按差异更新（已连接的主机会断开，下次按新设置连接；跳板链补不齐时只跳过跳板一项并说明原因），默认不勾选，不自动同步。首次连接时只读参考 `~/.ssh/known_hosts`（含哈希主机名）：指纹一致时确认弹窗标明「与本机 known_hosts 一致」，不一致时按指纹变更红色阻断；Coda 永不写入该文件。
- **指纹变更恢复**：指纹变更硬阻断连接；主人可在主机设置显式「移除旧指纹并重新确认」（如 VPS 重装）。
- **跨 App 绑定锁**：`coda_core::lease` 扩展同步绑定锁，以本地目录的 `DirectoryId` 为键，放在各产品数据目录之外的用户级共享锁位置 `coda-shared/syncBindingLocks/`（Linux 在 `$XDG_STATE_HOME`，缺省 `~/.local/state`；macOS 在 `~/Library/Application Support`；Windows 在 `%LOCALAPPDATA%`，由 `coda_core::lease::syncBindingLockRoot` 给出，`acquireSyncBindingLock` / `probeSyncBindingLock` 获取与探测，进程退出即释放）；锁不写入项目目录。绑定生效期间持锁，暂停或直接删除绑定时释放。归档工作树时保留该锁直至归档结束；本机目录缺失或锁不可用时返回 `409`（`LOCAL_MISSING` / `BINDING_LOCK_UNAVAILABLE`）并在同步卡片上停为暂停态说明原因，不再报 500。

### 3.2 开启同步到本地的落点与首次初始化护栏（`H-D8`）

远程会话按工程配置：当用户在侧边栏对某台 VPS 的远端目录 `R` 点击「开启同步到本地」时，本机端限定在左侧当前已打开的工程 `A` 之内：默认是工程根目录，也可填写工程内的相对路径（工程内的绝对路径自动换成相对路径，含 `.` / `..` 或越出工程的路径直接报错），或点「浏览…」在工程目录树（以工程名为根、不列 `.git` 等隐藏目录）中选择已有子目录或新建文件夹。所选目录已存在时按「绑定当前目录」落点（`landing=current`）预检与绑定；尚不存在时按独立落点（`landing=dedicated`）由后端在开启时新建。上下级目录不能各自绑定：与已有绑定互相包含的目录在弹窗中直接提示并禁止开启，后端同样以 `409 BINDING_EXISTS` 拒绝。左侧尚未打开工程时弹窗只提示先打开工程，不能开启。远端目录可手输，也可点「浏览…」在远端目录树中逐级展开选择或新建文件夹。早期「方式 A：新建 / 指定工程之外的独立本地目录」已不再提供，此前以方式 A 建立的绑定照常运行，打开其本地目录即作为工程使用。

| 落点模式 | 适用场景 | 目标本地目录 | 首次初始化行为 |
| --- | --- | --- | --- |
| **绑定到当前已打开的工程 `A` 或其子目录** | 左侧已打开本地项目 `A`，远端目录 `R` 是同一仓库的远端副本（绑定工程根目录），或要把远端另一个目录放进 `A` 的某个子目录 | 工程根目录 `currentDirectory` 或其中的子目录（不存在时开启时新建） | 绑定前执行**双边差异预检**：<br>• 远端是 git 工作树、本机不是 git 仓库或与远端同源：**按 git 对齐**（`H-D23`、§6.13），预检列出预计「从远端更新 / 删除本机旧文件 / 保留本机改动 / 两端都改了」各几个与样本，不再三选一；<br>• 一方为空：单向补齐；<br>• 双方非空且有差异、又不能按 git 对齐（远端不是 git，或本机是另一个仓库，且没有这对目录的同步记录）：**强制三选一**——`[以远端为准覆盖本地差异]` / `[以本地为准覆盖远端差异]` / `[双向合并，冲突进入冲突列表]`，被覆盖的一方先入回收目录，**严禁未经选择直接覆写**；差异文件中属于某端未提交改动的由预检点名，所选方向会覆盖它们时明确警告（§3.4 第 7 项） |

### 3.3 工作区切换与状态联动（`H-D9`）

1. **统一收口在现有顶栏工程下拉框**：镜像目录本质仍是本地文件夹，纳入 [`packages/harness/src/harnessPage.vue`](../packages/harness/src/harnessPage.vue) 现有 `projectSelect`，不另建第二套切换器。下拉项区分：
   - 普通本地工程：`coda` · `~/Code/coda`
   - 镜像工程：`myApp` · `☁ vm-dev`，附状态点（绿=已同步、蓝=有改动未同步或传输中、黄=冲突或待审、灰=已停止 / 暂停或 VPS 未连接）。
2. **右侧 SSH 连接池应用级常驻**：连接池与 PTY 状态由 Rust 宿主按应用级生命周期托管，不绑定任何本地目录；切换左侧工作区、临时切到 Coda / Work 再切回，右侧 `claude` / `codex` TUI 均不断流（侧边栏卸载期间终端查询由 Rust 应答，见 §4.3）。休眠或网络切换导致断线时自动重连，tmux 会话重新 attach 并经快照恢复画面。
3. **三处快捷跳转**：
   - **首页空态直达**：未打开本地文件夹时，首页与 `[打开项目文件夹]` 并列 **`[连接远程 VPS]`**；连上后可只用右侧终端，要同步到本地须先打开本地工程文件夹（同步只落在当前工程）。
   - **右 → 左接力**：同步状态条的「⋯ 更多」菜单提供 **`在左侧 Harness 打开`**（镜像不在当前工程内时才列出）与 **`在访达/资源管理器打开`**。
   - **左 → 右对齐**：切到带 `☁ <hostAlias>` 的工作区时，若该 VPS 在线则高亮对应终端 Tab；未连接则顶栏浮现 `[连接主机]`（主机名已在左侧 `☁ <hostAlias>` 标签里，按钮不重复，完整说明在悬停提示与读屏文字）；连上后同步引擎自动继续检测改动，主人停止过的同步保持停止。顶栏变窄时左侧的工程名、镜像主机名先截断，顶栏不足 480px 时镜像标签只留云图标与状态点，仍放不下时左侧裁掉，不压到右侧按钮下面。
4. **绑定态 vs 独立态状态条**：已绑定时只占一行：最左「工作树 ▾」+ 状态点（悬停给出状态文字与两端完整路径）+ 短标签 `<工程名> ⇄ vm-dev:myApp`（本机一侧写当前工程的名字，不写含糊的「本工程」，也不写「左侧」——左栏收起或中右栏互换时找不到）（只在已停止 / 已暂停、未连接、同步出错时前缀状态文字）+ 需要处理的计数（远端改动、冲突、待审、待推回）+ 传输进度，右侧只有三个图标按钮：同步并在本地构建、停止 / 恢复同步（停止后重启 Coda、重新连接主机仍保持停止）、「⋯ 更多」（在左侧 Harness 打开、查看远端 Git 改动、在文件管理器打开、回收站、同步设置）；未绑定显示中性灰条 `独立远端会话 · 未与当前本地工作区同步`。打开了工程时状态条只认当前工程（含其子目录）在该主机上的绑定，落在子目录时标签写「工程名/子目录」（同主机上其他工程的绑定不显示，免得误操作），尚未打开工程时才回退到与主机默认目录一致的或该主机的任一绑定。
5. **工程的远端工作区**：当前工程的同步绑定（落在工程根目录的优先，其次落在工程子目录的）即该工程的远端工作区，记忆随绑定持久化在后端，无需另存；顶栏工程下拉的镜像状态点同样按此取。打开或切换工程（含重启 Coda 后恢复上次的工程）、绑定或主机列表就绪时，远程终端自动选中绑定所在主机（之后用户手动切换主机不会被改回）；新建终端的起始目录依次取「当前工程在该主机上的绑定远端目录」→「主机默认远端目录」→ 远端家目录，接入已有后台会话不改目录。
6. **会话与记忆隔离**：左侧 Harness 会话与附件（`.agent/`）、本地 Coda v2 会话（`.coda/`）、工作区记忆（`.memory/MEMORY.md`）与 `Leases` 随本地目录各自独立；`.agent/`、`.coda/`、`.coda.json` 与 `.memory/` 默认不向远端同步（§6.8）。

### 3.4 工作区文件夹规范与工作树工程（`H-D22`）

**一一对应**：一个工作树 = 一个本机文件夹 = 一个 Harness 工程 = 一条同步绑定。会话（`.agent/sessions/`）、附件、端口记忆、构建预设与工程记忆都按工程文件夹归属；切到某个工程的会话时，左侧工作区、同步状态条与远程主机随之切换，新建终端进入该工程绑定的远端工作树（§3.3）。同一工程里的不同会话不分绑不同工作树：一个本机文件夹只能镜像一个远端目录，否则两边写同一批文件，文件栏、Git 审阅、构建预设、信任门与端口记忆也会错位。同一文件夹内换分支走「切换工作树」（`H-D21`），并行开发走工作树工程。

**目录布局（两端一致）**：

```
<本机代码根>/                                   <远端代码根>/
  proj/            主工作树（本机主克隆）    ⇄    proj/
  proj.worktrees/  同仓库的其他工作树              proj.worktrees/
    feat-login/                              ⇄      feat-login/
    fix-ci/                                  ⇄    （远端 CLI 自建的工作树，如 proj/.claude/worktrees/<名>）
```

1. **同级放置、两端一致**：工作树放在主工作树旁的 `<仓库目录名>.worktrees/<名称>/`，Harness 在远端新建工作树时同样放在远端主工作树旁；远端 CLI 自建在其他位置的照常接受，本机仍按此布局放置，对应关系记在绑定里。不放进仓库内：避免上下级嵌套绑定、避免构建工具与 IDE 索引扫到另一份源码、不依赖 `.gitignore` 是否写全。
2. **命名**：名称取分支名，`/` 换为 `-`（`feat/login` → `feat-login`），重名时追加 `-2`、`-3`；本机文件夹名、远端目录名与分支三者对应；分离状态的工作树用短提交号。
3. **本机工作树取自本机主克隆**：一律 `git worktree add`，不另行克隆；共享对象库，提交历史经 `git bundle` 取入一次即对全部工作树可见。主克隆是全部工作树的根，不可删除或移动。
4. **构建缓存每个工作树独立**：`target/`、`node_modules/` 等留在各自文件夹（被忽略、不同步）；不跨工作树共用同一构建目录（不同分支会互相冲掉增量缓存并争用锁），需要省空间时用内容寻址缓存（如 sccache、pnpm store）。
5. **本机专属目录永不同步**（硬排除，§6.8）：`.agent/`（会话与附件）、`.coda/`、`.coda.json`、`.memory/`（可单独开启）。
6. **端口**：转发按工程记住（§4.1 第 4 项）；两个工作树同时运行同一服务时，本机端口由后端另选；远端端口由各工作树不同步的本地配置（如 `.env.local`）区分。
7. **开启同步时的未提交改动**：远端是 git 工作树时按 git 对齐（§6.13：本机相对 `HEAD` 的改动保留并进「待推回」，不覆盖），否则两端都有内容且不同时必须三选一（§3.2），`.git/` 与提交历史从不被同步改动；预检点名「内容不同且属于某端未提交改动」的文件，所选方向会覆盖它们时在选项旁与选中后明确警告，被覆盖的版本进回收目录（两端均保留 7 天）。不确定时选「双向合并」，或先提交、`git stash`。

**生命周期**：

- **新建**：入口为状态条「工作树 ▾」下拉的「在新工作树中开发…」（填分支名与起点，起点缺省为当前同步的提交，可勾选建好后在新工作树里新开远端终端）、下拉列表里每个非主工作树的「开成新工程」（远端 CLI 自建在别处的工作树同样可以，远端路径不变；已开成工程的改为「切到工程」）、远端新建工作树提醒块与「终端在别的工作树」提醒块的「开成新工程… / 改为同步…」（已开成工程的不再提醒），以及左侧对话经授权卡调用 `vpsWorktreeOpen`（§8.2）。路由为 `POST .../sync/bindings/:bindingId/worktreeProject`（`branch` 与 `path` 二选一），以该绑定为来源。步骤：
  1. 远端：分支名过 `git check-ref-format --branch`；在主工作树旁选第一个两端都不存在的名称（最多试 20 个，否则 `WORKTREE_EXISTS`）；分支已存在时若已在别的工作树检出则 `BRANCH_CHECKED_OUT`，否则 `git worktree add` 检出它；不存在时从起点 `-b` 新建。打开已有工作树时须是该仓库的工作树、不是主工作树或当前同步的、目录仍在、没有被别的绑定占用（`WORKTREE_BOUND`）。
  2. 本机：缺的提交经 `git bundle` 取入（落在 `refs/remotes/coda-remote/<分支>`）；从本机主克隆 `git worktree add`：本机没有同名分支则新建；同名分支等于或落后于远端提交且没在任何工作树检出时快进后检出；否则分离在同一提交，不改写本机分支。本机不是 git 仓库时新工程是来源目录旁的普通目录，内容只靠同步落下；来源绑定的本机目录是仓库子目录时拒绝（`LOCAL_NOT_SUPPORTED`）。
  3. 建立同步绑定：继承来源绑定的过滤规则、限额与构建预设，绑定记下来历 `worktreeOf`（本机与远端主工作树、名称、本机是否 git）。首轮以远端为准，但本机尚无基准、两端大小相同的文件先比摘要，内容相同的不传、不进回收目录，同一提交下实际只传远端未提交的改动。绑定建立失败时撤掉刚建的本机工作树，远端已建的保留并报 `WORKTREE_PARTIAL`。
  4. 广播 `sync.worktreeProject`；界面切到新工程并按需新开远端终端（起始目录随新工程的绑定落在新工作树）。来自对话工具的只把新工程加入工程列表并提示可切过去，对话本身留在原工程。
- **开发**：左栏把工作树工程排在主工程之后并缩进，以分支图标标出（悬停显示分支与主工程），更多菜单有「归档工作树…」。
- **终端与工作树对应**：同一主机上的几个终端常各在一个工作树里（如一个 Claude Code 在主工作树、另一个用 `EnterWorktree` 进了 `.claude/worktrees/x`）。终端的当前目录依次取：CLI Agent 会话记录里最近的工作目录（终端视图 `workDir` / `workBranch`：Claude Code 每条记录的 `cwd` 与 `gitBranch`，Codex `turn_context` / `session_meta` 的 `cwd` 与 `git.branch`；适配器跟踪在每轮结束或停下等人时读会话记录末尾 512 KiB，Agent 用自己的工具进出工作树时进程目录不变，只有这里准）、tmux 受管会话的窗格目录、新建时的起始目录 `cwd`，再对到该主机同步绑定列出的工作树（取包含它的最深一个）。
  - 会话横条：终端分在不同工作树、或不在当前工程同步的工作树里时，标签上标出分支（不在同步工作树里的再淡一级），悬停给出目录；都在同一处时不标。不在状态条正在显示的同步处（所在工作树不是同步的那个，或目录不在同步目录里）的终端，整个标签以虚线圈出，悬停说明点了会怎样；状态条没有在显示同步时没有参照，只圈对得上某个绑定的终端；Harness 接管中的醒目边框优先于虚线。
  - 点标签时左侧工程与会话默认不动（2026-12-07 维护者要求，取代此前「左侧工程跟过去」）：只有终端所在的绑定开着联调、有联调会话（[`harnessRemoteLinkDesign.md`](./harnessRemoteLinkDesign.md) §9.1）时，左侧才跳到那个会话（含跨工程；终端就在当前同步处、没有虚线时也跳），跳转被取消（如有未保存的改动时选了取消）时其余都不做。
  - 点虚线圈出的标签：侧边栏的同步状态条与工作树跟过去，改看终端所在的绑定。① 该终端的工作树已开成工程：状态条改看那个工程的绑定（不改文件）；② 还没开成工程：取列得出它的绑定（当前工程的优先，其次主工程的），状态条改看它，再让它改为同步这个工作树（与「工作树 ▾」里的切换相同：本机文件随之替换，被覆盖与删除的移入回收目录，本机 git 跟随），有未推回改动、冲突或待审时不切，提示原因；③ 不在列出的工作树里：取同步目录包含终端目录的最深绑定，状态条改看它；都对不上（如家目录里的 shell）时状态条回到当前工程的绑定。改看的绑定就是当前工程的绑定时即回到当前工程。状态条改看别的工程时，本机一侧写那个工程的名字，「⋯」里有「在左侧 Harness 打开」（打开绑定所属的工程）与「回到工程 <当前工程>」；改看期间新建的终端在改看绑定的远端目录启动；左侧换工程（含跳到联调会话）时改看作废，回到新工程的绑定。途中又点了别的标签时不再改工作树；同一时间只跟一个。正在看的终端仍不在状态条同步的工作树里时（如 Agent 自己换了工作树、或切换被拦下），状态条下出提醒卡「这个终端在 X（工程 B），（当前）工程 A 同步的是 Y」，给出「切到工程 B」或「开成新工程… / 让 A 改为同步它…」，以及「不再提示」（主工作树没有「开成新工程」）。反过来左侧换了工程而正在看的终端不在它同步的工作树里时，换到横条上第一个在的终端（跳到联调会话途中换的工程不按此把被点的终端换走）；刚打开（含重启后重新接入）或换主机后 20 秒内、用户还没自己选过标签（点标签、接入后台会话、新建终端）时，各终端的目录陆续读到后也按此再对齐。
  - 工作树下拉的每一行标出本机打开的终端里有几个在该工作树（「终端 n」）；文案一律写出当前工程的名字（「让当前工程 A 改为同步它」「开成新工程」「切到工程」），不用含糊的「本工程」，也不用位置词「左侧」。
- **归档**：路由为 `POST .../sync/bindings/:bindingId/archive`（`scope: "local" | "both"`、`stashRemote?`），只对带 `worktreeOf` 且本机目录仍在约定位置的工程开放（`NOT_WORKTREE_PROJECT`）；两种范围都保留两端的分支与提交（删分支交给合并流程）。
  - **前置检查**：主机已连接；在同步操作锁内先跑一轮完整同步，之后不得有暂停（`SYNC_PAUSED`）、待推回、冲突或待审（`ARCHIVE_BLOCKED`）；删除绑定前核验跨 App 同步绑定锁。含 `.coda.json` 的工作树在搬移和删除前分别申请空闲工程租约，遇占用即停止，不强制接管。用 `WriteQueue` 在本进程内独占工作树和主工程对应目标。若源会话目录中尚有 `.jsonl.pending` 或 `.jsonl.resend`，主工程待合并的同名主件旁有此类日志，或源会话文件在 30 秒内写过，均返回 `ARCHIVE_BUSY`。持锁失败、无法核验目录或会话路径含链接时同样拒绝归档。本机工作树里有嵌套仓库，或需保留的文件超过 5000 个或 64 MiB 时拒绝（`ARCHIVE_BLOCKED` / `ARCHIVE_TOO_LARGE`）。
  - **只归档本机**：删除同步绑定 → 本机没同步到远端的文件（被忽略的 `.env` 等；`target/`、`node_modules/` 等构建缓存目录与同步临时文件不保留）移入主工程 `.agent/archive/worktrees/<名称>-<UTC 时间>/files/` → 在同一卷内将会话目录整体改名至归档目录 `agent/sessions/`，复核后将未重名的主件与 `.piOriginal` 原子复制到主工程 `.agent/sessions/`，附件按原规则并入主工程，重名附件留在归档目录 → 本机 `git worktree remove --force` 并 `prune`（普通目录直接删除）。远端工作树不动，远端 CLI 可继续在其中工作，之后可重新在新工程中打开。原件与可能由旧目录句柄写入的日志留在一起。导入成功的会话额外占一份磁盘空间。导入前后均复查日志，失败时尝试将整目录还原到空缺的原路径，无法还原则保留整组归档。归档不修改会话头中的工作区归属，也不授予主工程跨工作区读取权限。两种范围均在本机文件搬移后释放文件锁，再清理远端状态。删除本机工作树前重新独占并检查，出现新的 `.agent/` 或需保留的改动时保留本机目录。Windows 上，持有工程租约时若 Git 已尝试移除工作树，后续只能删除空根目录。删除遇到共享冲突（错误 32）且确认根目录为空时，保留同步绑定锁与工作树写锁，释放本次工程租约的目录句柄，复核目录类型与创建时间后仅做一次非递归删除。此时若有新文件或仍被其他进程占用，归档返回失败并保留目录。
  - **两端归档**：另要求远端工作树未锁定（`WORKTREE_LOCKED`）；远端有未提交改动时先返回 `ARCHIVE_REMOTE_DIRTY` 并列出，主人确认后带 `stashRemote: true` 重试：`git stash push -u` 存入仓库共享的 stash（说明为「coda 归档工作树 <名称>」，可在任一工作树 `git stash list` 找回），再在远端 `git worktree remove --force` 并 `prune`。
  - **界面**：归档对话框选范围，远端有未提交改动时确认按钮变为「存入 stash 并归档」；成功后正看着该工程时先切回主工程，再移出工程列表，主工程的会话列表重读。
  - 不要在文件管理器里直接删除工作树文件夹：会留下 git 工作树记录与失效绑定，需在主克隆执行 `git worktree prune` 并在同步设置里删除绑定。

---

## 4. SSH 连接、终端管线与持久会话（`H-D2`～`H-D4`、`H-D11`、`H-D17`、`H-D20`）

### 4.1 单连接多路复用拓扑

每台已连接主机维护一条长连接 `russh::client::Handle`（SSH keepalive + 断线指数退避自动重连），在单条认证连接内复用四种通道：

1. **交互式 PTY 通道（1..N 个 Tab）**：`request_pty` + `request_shell` 或 `exec(tmux ...)`，Tab 1 跑 `claude`、Tab 2 跑 `codex`、Tab 3 跑 shell 等。
2. **结构化命令通道（按需）**：短生命周期 `exec`，供 `vpsExec`、探针、`tmux capture-pane`、会话记录增量读取、`git bundle` 与首次镜像打包使用，不干扰 TUI 画面。
3. **SFTP 子系统通道（每主机 1 条长复用）**：供镜像同步、文件栏与文件上传使用。
4. **本地正向端口转发（`-L`）**：`channel_open_direct_tcpip`，只绑定本机 `127.0.0.1:<localPort>`。终端输出出现 `localhost:<port>` / `127.0.0.1:<port>`（开发服务、远端 CLI 登录回调等）时，侧边栏提议「转发到本机并打开」，用户点击后建立。
   - **端口发现**：`GET .../hosts/:hostId/ports` 只读列出远端正在监听的 TCP 端口：有 `ss` 用 `ss -ltnp`，没有则读 `/proc/net/tcp{,6}` 并经 `/proc/*/fd` 把套接字对应到进程，再补读进程名与工作目录（`/proc/<pid>/comm`、`cwd`）。同一端口的 IPv4 / IPv6 合并，给出转发应连的远端地址（绑定 `127.0.0.1` 或任意地址时连 `127.0.0.1`，只绑 IPv6 时连 `::1`，否则连实际绑定地址）；非 root 登录只看得到自己进程的归属，其余端口照常列出、不带进程信息；远端输出按不可信文字去控制字符并截断。两者都没有（非 Linux）时返回 `method: "none"`，界面只提供手动添加。
   - **端口弹层**：面板顶栏「端口转发」按钮（有转发时带数量角标）打开弹层：「转发中」列已建转发（「打开」在本机浏览器打开、× 停止）与记住但未恢复的项（可重试或忘记）；「远端监听」把工作目录落在当前工程远端工作区（同步绑定的远端目录）里的服务标「本工程」排在最前，其次是自己进程的非特权端口，系统端口与看不到进程的端口折叠；每行可「转发」或「转发并在本机浏览器打开」，也可手动输入 `端口`、`主机:端口`（IPv6 写 `[::1]:3000`）或直接粘贴 `http://localhost:5173/...`。
   - **按工程记住**：打开工程时由用户建立的转发（含终端提议）按「工程目录 → 主机」记在本机（`localStorage` 的 `coda.harness.remotePorts`），用户停止即从当前工程的记忆删除；断线、Coda 重启只移除后端转发，主机连上或切回该工程时按原本机端口自动恢复，原端口被占用再由后端另选并更新记忆；未打开工程时转发不被记住。恢复与发现都不会打开浏览器，远端也无法触发本机打开任何地址。同一目标已有转发且未指定或指定的正是它的本机端口时直接复用，多个窗口同时恢复不会重复建立。

**连接参数**：开启 `nodelay`（`russh` 默认关闭，Nagle 算法会把按键攒包后再发，回显多等几十到上百毫秒）；接收窗口保持默认 2 MiB，不为提速调大（窗口越大，批量数据越会挤在终端输出前面），提速与降档见 §6.12。

**会话通道配额**：OpenSSH 服务端默认 `MaxSessions 10`，每条连接的终端、`exec`、流式通道与 SFTP 会话共享服务端配额（端口转发不计）。**客户端不对终端数设硬上限**，以服务器 `sshd_config` 的实际 `MaxSessions` 为准；后台通道各自保留并发上限（辅助通道 2 个、改动监听与批量传输各 2 条、会话跟读流 4 条、短命令 4 条）。打开 PTY 终端与执行短命令在远端通道临时紧张时均会短暂退避重试，避免后台短命令或刚关闭的通道造成误拒；若重试后仍被服务端拒绝，仅记录观测到的会话上限供后台并发退让（重连或后续成功突破该数量后自动清除，绝不据此锁死或拦截新建终端），并以明确文案返回 `SESSION_LIMIT`，前端右栏与中栏发起远程终端失败时统一经顶部 `toast.warning` 警告提醒展示，说明服务器 SSH 会话通道已满且与文件、后台任务共用配额，建议关闭闲置终端或在服务器 `sshd_config` 调大 `MaxSessions` 后重连。

**服务端发起通道一律拒绝**：客户端 `Handler` 对服务端发起的 `forwarded-tcpip`、`x11`、`auth-agent@openssh.com` 及未知类型通道全部**显式覆写为拒绝**（不依赖默认实现），H1a-1 验收实测。**`ProxyJump`**（H1a-2 单跳，H3 扩展为多跳）经跳板连接的 `direct-tcpip` 通道承载下一段 SSH；每台主机以 `jumpHostId` 指向直接前驱，沿它上溯得到跳板链，最多 4 跳（共 5 段连接），成环、缺失或超限以 `JUMP_HOST_INVALID` 拒绝；每一跳的主机公钥都按直连同等规则校验。用户连接目标时自动连上整条链，不必先单独连接跳板：最远的未连接跳板先连，某一跳要确认指纹或 keyboard-interactive 作答时，连接结果带回该跳的 `hostId`，前端就地弹出（注明是途经的跳板主机），确认或作答后自动接着连目标，直到目标连上；途经的某一跳指纹变化同样以 `409 HOST_KEY_CHANGED` 硬阻断，失败信封的 `data.hostId` 指向该跳，确认框可就地忘记该跳的旧指纹后重新连接目标（届时重新核对该跳的新指纹）；自动重连不打扰用户，只自动连接指纹已确认且无需交互的跳板，否则停下并点名该跳，等用户重新连接。重连时任一上游跳板在重连则等待、被用户断开则停止。

**自动重连**：断线后按 1 秒起、最长 60 秒的退避反复重试，网络类失败（连不上、握手中断、钥匙串暂时不可用）一直重试；认证失败（含途经跳板）、指纹变更、需要确认或作答时停下并说明原因，用户断开则彻底停止。窗口重新可见或系统网络恢复时前端发 `verify`：已连接的先探活，失效转入重连；正在重连的只唤醒退避等待、立即再试一次，不另起拨号，也不会让重连停掉。用户在重连途中手动连接（界面「立即重试」）会接手这次拨号，可当场确认指纹或作答，因网络原因失败时回到自动重连。连接一旦发起就独立走完：发起方中途离开（请求断开、Agent 回合被停止、下游重连被打断）时照常落到已连接、重连或失败，不会停在「正在连接」。侧边栏此时显示「连接中断，正在重连…」、最近一次失败原因与「立即重试」「停止重连」。

**跳板导入**：`~/.ssh/config` 的 `ProxyJump a,b` 映射为目标→b→a，每一跳可写成 `Host` 别名或 `[ssh://][user@]host[:port]`（IPv6 写成 `[addr]`）；不是别名的跳板以原文为别名，按 OpenSSH 规则套用配置（通配块、全局指令），写明的用户名与端口优先，导入目标时一并建档。

### 4.2 回环流式通道：单条多路复用事件流（`H-D11`）

回环网关只提供 HTTP/1.1（`crates/codaCore/src/gateway.rs`），WebView 对同一主机最多 6 个并发连接；若每个终端一条流，加上同步事件与对话流，开到第 4–5 个终端时输入请求会排队。因此：

- **一条流承载全部事件**：每个页面只开 `GET /api/harness/remote/events`。前端以 `fetch` 流读取（可带宿主请求头，不用 `EventSource`），首个事件返回 `streamId`；`POST /api/harness/remote/events/:streamId/subscribe`（`{ terminals: string[], sync: boolean, conversation?: string[], resync?: string[], seq?: number }`）原子更新订阅，服务端按单调 `seq` 丢弃乱序过期请求并对新订阅或命中 `resync` 的已订阅终端补发 `term.snapshot`，前端丢弃过期意向并在临时失败时有限次指数退避重试。事件类型：
  - `term.snapshot`：整屏快照（`vt100` `contents_formatted()` 与光标、模式状态），订阅或重连时先发；
  - `term.output`：`seq` + base64 原始字节，约 16ms 合批；
  - `term.state`：适配器状态、控制权、尺寸；
  - `sync.*`、`host.*`：同步进度、熔断、冲突、待审与连接状态；`sync.worktreeProject` 报告新建的工作树工程（`source: "ui" | "tool"`）。
- **背压**：某终端未送达积压超过阈值（如 1 MiB）时丢弃积压并改发一次 `term.snapshot` 重同步；Rust 侧始终读空 SSH 通道，`vt100` 状态不因前端慢而落后。
- **输入**：`POST /api/harness/remote/terminals/:terminalId/input`，正文 `{ inputSeq, origin: "key" | "paste" | "mouse" | "focus", data }`。同一终端前端同一时刻只有一个在途请求，期间的输入合并进下一个；服务端按 `inputSeq` 去重排序后写入 PTY。只有 `key`、`paste` 计为真人输入（§5.5）。
- **尺寸**：`POST .../resize` 同步调整远端 PTY 与 `vt100` 的 `cols × rows`；侧边栏未挂载时保持最后尺寸。
- 回环 RTT < 1ms，零改动 `gateway/guard.rs` 禁升级边界，并复用 `validateRequest` 与路由守卫。只有压测确有必要时，才另行评估对精确白名单路径开放受限 WebSocket。

### 4.3 `PtyHub`：唯一终端应答者与屏幕视图（`H-D3`）

- **唯一应答者**：远端程序发出的光标位置查询（`ESC[6n`）与设备属性查询（`ESC[c` / `ESC[0c`）只由 Rust 依 `vt100` 光标状态回答；适配器可追加特定程序需要的应答（如次级设备属性 `ESC[>c`）。前端 `xterm.js` 用 `parser.registerCsiHandler` 吞掉同类查询，不向上游作答，避免双份回复；侧边栏卸载时远端 TUI 也不会因查询无应答而卡住。除上述查询外不回答任何回读类查询（如窗口标题回报）。
- **屏幕视图**（与 Magpie `tuidrive` 同义）：
  - `now`：`vt100` 网格上的当前屏，含光标坐标与 `frameSeq`；
  - `plain`：自上次清屏标记以来绘制的文字（去转义），用于判断「粘贴后画了什么」；
  - `seen`：`plain`，或在清屏标记后 1.5s 内无新绘制时取 `now`（按键被忽略、不会再画任何东西的情形）。
  - 画面变化经 `tokio::sync::watch` 通知，`vpsTerminalWait` 零轮询。
- **历史回滚**：普通终端取 `vt100` 固定容量回滚（2000 行）；tmux 模式下 tmux 客户端在备用屏幕内自绘，外层字节流不含回滚，历史改由 `exec` 通道执行 `tmux capture-pane -p -J -S -<n>` 取得（tmux 即权威屏幕状态）。
- **宽度一致**：前端加载 `@xterm/addon-unicode11` 并启用 Unicode 11 宽度，Rust 网格固定同一宽度表；中文与 emoji 下光标坐标必须与肉眼所见一致，不一致按缺陷处理。
- **退出判定**：远端程序退出后，等其退出前输出全部读完（最多 2s）再标记 `ended`。

### 4.4 独立 `tmux` 会话持久化与配置前确认（`H-D4`）

为防止合盖休眠、Wi-Fi 切换或重启客户端使远端 CLI Agent 收到 `SIGHUP`，采用零污染受管持久化，**对远端环境的任何配置与命令均经用户确认后执行**：

1. **连接后只读探针**：`uname -sm`、`command -v tmux && tmux -V`、`tmux -L coda-harness list-sessions`、`infocmp tmux-256color`（缺失时回退 `screen-256color`），以及 `loginctl` 的 `KillUserProcesses` / `Linger` 状态（若 SSH 退出会杀掉用户进程，tmux 也无法保活，弹窗说明并给出 `loginctl enable-linger` 命令供确认执行）。探针不写文件、不改配置。
2. **首次开启持久终端前的确认弹窗**：
   - **分支 A：已安装 tmux**——弹窗说明将以 **`tmux -L coda-harness -f /dev/null`** 启动独立受管 server（**不读取、不修改 `~/.tmux.conf`**，用户自己的插件、前缀与状态栏不影响受管会话，也不触碰用户原有 tmux 服务），并列出随启动命令应用的选项：
     - `prefix None` 并清空默认键表：tmux 只做持久层，不拦截 TUI 快捷键（如 Claude Code 的 `Ctrl+B`），多终端由侧边栏原生 Tab 管理；
     - `default-terminal "tmux-256color"`（缺失时 `screen-256color`）与真彩色 `RGB` 透传、bracketed paste 透传；
     - `history-limit 50000`、`escape-time 10`、`focus-events on`、`status off`；
     - `mouse off`（让 `xterm.js` 原生选择与复制生效）、`set-clipboard off`；
     - `window-size latest`（多台电脑接入同一会话时以最近活动方尺寸为准）；
     - `session-closed` 钩子：任一会话结束时在远端清扫该会话的上传目录（§4.6）；
     - 滚轮私有键（§4.5）：`user-keys` 登记 `User0` / `User1` / `User2`，根键表绑定「滚动一行 / 退出回滚」，`assume-paste-time 0`（一次滚动连发多个私有键，默认 1 毫秒的粘贴判断会让键位失效）。

     操作按钮：`[启用持久会话（推荐）]` / `[本次使用普通终端]`，附「记住此主机的选择」（存入 `sshHosts.json`）。
   - **分支 B：未检测到 tmux**——提示断网或关闭 Harness 将中断远端 CLI Agent，提供：
     1. `[使用普通终端直接连接（不修改服务器）]`；
     2. `[查看安装命令并安装 tmux]`：按发行版展示明文命令（如 `sudo apt-get update && sudo apt-get install -y tmux` / `sudo dnf install -y tmux` / `apk add tmux`），用户可编辑并二次确认后在可见的侧边栏终端内执行（可交互输入 `sudo` 密码，绝不后台提权）；
     3. `[不再提示此主机]`。
3. **会话命名与接入**：会话名带本机短标识（由本机设备标识派生，同一台电脑上各产品形态与数据目录一致；读不到设备标识时退回数据目录里的 `localId.json`）；探针只列该 socket 下名字合规的受管会话（含其他电脑创建的，带前台程序与当前目录）。侧边栏连接成功、切换主机、窗口重新获得焦点与关闭标签后自动刷新，未在本侧边栏打开的会话作为「后台会话」排在终端标签之后，点击即 attach 接续，也可经 `DELETE .../hosts/:hostId/sessions/:name` 二次确认后直接结束。
4. **关闭 Tab**：「断开侧边栏（后台继续运行）」为默认快捷关闭，下次秒恢复；「彻底结束远端会话」执行 `tmux -L coda-harness kill-session` 并触发上传目录清理。
5. **空闲自动结束**（[`harnessTermViewDesign.md`](./harnessTermViewDesign.md) `TV-D18`）：主机设置「空闲终端自动结束」（缺省 2 小时，`0` 为不自动结束），本机接着的终端屏幕内容不变、也没有输入超过时长，且确认没在干活（Harness 未接管；CLI Agent 空闲、输入框无草稿、页脚无后台任务；远端进程树里没有别的作业，受管会话只有一个窗格，取不到或看不懂按忙）时，受管 tmux 终端按「彻底结束远端会话」结束，普通终端关闭；广播 `term.idleClosed` 并提示。只在 Coda 运行且主机连着时生效，未在本机打开的后台受管会话不处理。

### 4.5 剪贴板、链接与鼠标（`H-D10`）

- **键盘焦点**：只有用户主动点终端标签、新建或接入终端、在中栏点「去终端」时终端才取得焦点；自动重连、按工程换标签、右栏跟随中栏会话都会重新挂载终端，一律不抢焦点，正在别处输入的内容不会发往远端。点终端提醒或通知跳转过来同样算主动操作。新建、重连与展开右栏要等一会儿，期间用户已在别的输入框里打字，或又按了键、点了别处，就不再聚焦；终端还没显示出来时先留着，显示后再聚焦，最多等 3 秒。
- **OSC 52 读**：永久禁用。
- **OSC 52 写**：默认禁用（丢弃）。例外是用户在远程终端里的选中手势：远端程序开了鼠标上报，用户在该终端不带修饰键拖动或双击（Claude Code 全屏界面就在松开鼠标时自行经 OSC 52 复制），松开后 2 秒内的第一次写入才处理，一次手势只放行一次。内容按空白切段后能依次在当前屏幕上找到时直接写入本机剪贴板；找不到时列在终端下方提示条（显示字数与开头），由用户点「复制」才写入。主人可在主机设置开启「远端写入剪贴板时提示」，每次写入弹出提示并显示内容开头，由用户点击确认才写入。
- **复制**：受管 tmux 为 `mouse off`，复制走 `xterm.js` 原生选择，由前端直接写剪贴板：macOS 为 ⌘C，其他系统为 Ctrl+Shift+C、Ctrl+Insert，有选中内容时 Ctrl+C 也复制并清掉选区（没有选中时照常作为中断发给远端）；复制键不进终端输入，接管期间也不触发收回。远端程序接管鼠标时，按住 Shift（macOS 为 Option）拖动仍由终端自己选中文字；Claude Code 全屏界面里不带修饰键拖动或双击是它自己的选择，松开鼠标时它经 OSC 52 复制，按上一条直接进入本机剪贴板，不必再按复制键（它在 tmux 里提示的「paste with prefix + ]」对受管 tmux 不适用）。前端写剪贴板优先用宿主的 `remote.writeClipboard`（桌面走原生剪贴板），远端写入到达时已不在按键、点击的当下，WebView 自己的剪贴板接口可能拒绝。
- **粘贴**：macOS 为 ⌘V；其他系统为 Ctrl+V、Ctrl+Shift+V。文字按粘贴送入（程序开了 bracketed paste 时带粘贴标记），图片走 §5.7 的上传并插入远端路径；Windows / Linux 上剪贴板同时有文字与图片（如从表格复制）时按文字粘贴；没有可粘贴的内容时提示一句，不向远端发任何字节。粘贴的文字先去掉换行与制表以外的控制字符，夹带的 `ESC[201~` 不能提前结束粘贴。右键菜单随时可用（右键与 macOS 的 Control 加单击只开菜单，不上报给接管鼠标的远端程序，终端也不失焦；菜单开着时 Esc 只关菜单，按其他键先收起菜单再照常处理）：有选中文字时多出「发到 Harness 对话」「复制」，「粘贴」经宿主 `remote.readClipboard` 读文字（读不到图片，提示改用粘贴键）。接管期间粘贴与击键一样先收回控制权。Windows / Linux 上 Ctrl+V 因此不再作为 `0x16` 发给远端：需要按键本身时（vim 列选、readline 逐字输入）用右键菜单「发送 Ctrl+V」，vim 里也可用等效的 Ctrl+Q；macOS 上 Ctrl+V 照常发往远端。
- **查找**：终端聚焦时 macOS 按 ⌘F、其他系统按 Ctrl+Shift+F（Ctrl+F 照常发给 shell 与 vim）打开右上角的查找条：输入即找、不分大小写，从最新的输出往回找，Enter 上一个、Shift+Enter 下一个，显示序号或「无结果」，Esc 关闭并把焦点还给终端。普通终端用官方 `@xterm/addon-search` 直接查本地回滚。tmux 终端的历史不在本地，打开时经 `GET /terminals/:id/history` 重新取一次，连同当前屏幕铺成一个只读终端盖在原终端上，同一个插件在里面查找，命中行前后的内容可照常滚动、选中与复制；它不接任何输入。两种终端都在原终端重新得到焦点时自动收起查找条：tmux 的历史盖着原终端，看不见的按键不能发往远端；普通终端有新输出时插件会重新选中命中处，不收起的话 Ctrl+C 一直是复制、发不出中断。限制：当前屏幕部分不带颜色，打开之后的新输出要重新打开才查得到，取不到历史时提示并只查当前屏幕；备用屏程序（vim、Claude Code 全屏界面等）自己滚走的内容不在终端历史里，查不到。
- **滚轮**：远端程序开了鼠标上报（Claude Code 全屏界面、Codex 等），或停在备用屏且没开鼠标时，滚轮按滚过的距离折算行数、每行发一次滚轮上报或方向键：鼠标一格 3 行，触控板按行高跟手，单个事件最多一屏（`xterm.js` 6 原本每个事件只发一次，触控板还先乘 0.3，远端 CLI 里滑动明显发慢）。主屏本地回滚仍由 `xterm.js` 原生滚动。
- **tmux 终端的滚轮**：附着后外层一直在 tmux 自己的备用屏里，程序没开鼠标时若照常转成方向键，shell 与经典界面的 Claude Code 会翻命令历史。所以前端改发受管 tmux 的私有键（上滚 `ESC[7766~`、下滚 `ESC[7767~`，每个一行，同样按距离折算），交给 tmux 按窗格判断：窗格里的程序在备用屏（less、vim、`man` 等）就给它发方向键；否则上滚进入回滚模式（`copy-mode -e`）翻看 tmux 自己的历史，下滚到底自动退出，在提示符处下滚什么也不做。回滚模式里右上角是 tmux 的 `[当前行/历史行数]`，选中与复制仍走 `xterm.js` 原生选择。回滚模式会吞掉按键：上滚过之后，或屏幕首行贴右端正是这个位置标记时，后端在下一次真人按键、粘贴或 Harness 写入前先补退出键 `ESC[7768~`（不在回滚模式时 tmux 什么也不做），Harness 发送前还会先退出并等重绘回实时画面；停在回滚模式期间跟踪任务不据屏幕判定适配器状态。
- **网址与超链接**：输出里的 `http://` / `https://` 网址与程序输出的超链接（OSC 8）都按住 Ctrl（macOS 为 ⌘）点击才打开，悬停时提示；单击仍是聚焦与选择。网址经宿主 `openExternal` 在浏览器打开，指向远端本机的（`localhost`、`*.localhost`、`127.x`、`0.0.0.0`、`[::1]`）先按 §4.1 建立端口转发（已有同目标转发时复用），再打开本机转发地址并保留路径、查询与锚点。`file://` 与编辑器链接（如 Codex 按 `file_opener` 输出的 `vscode://file/<路径>:<行>:<列>`）一律当作远端路径，经 `files/stat` 核实后按下一条在应用内打开，不存在时提示，从不交给本机；其他协议忽略。受管 tmux 会剥掉 OSC 8（只留链接文字），`PtyHub` 的屏幕快照也不保留超链接，因此远程终端启动时统一带 `FORCE_HYPERLINK=0`：Claude Code 等用 `supports-hyperlinks` 判断的程序就把网址原样写出来，不再藏进链接文字里。
- **接管鼠标的 TUI**：Claude Code 等开了鼠标上报的程序会把点击当作自己的事件并重绘，`xterm.js` 当前悬停的链接随之被清掉。因此 Ctrl / ⌘ 按下时先在捕获阶段按已核实的缓存同步查出点中的链接，查到就直接打开，并把这次按下、松开与点击整个拦下，不上报给远端程序；没点中链接的点击照常交给程序。
- **远端程序要打开网址**：Claude Code 里单击链接、`gh auth login`、`xdg-open` 一类在远端没有浏览器，终端启动时把 `BROWSER` 指向 `${XDG_CACHE_HOME:-~/.cache}/coda-harness/bin/browser`（每次打开终端原子重写，`0700`）。这个脚本只接受 `http(s)` 网址，把它按 UTF-8 十六进制编码成私有转义 `OSC 7766 ; open ; <hex> BEL`，写到启动时记下的终端设备 `CODA_HARNESS_TTY`；在 tmux 里（启动时有 `$TMUX`）包成 DCS 直通，受管 tmux 3.3 起开 `allow-passthrough`。本机终端解出网址后：用户 3 秒内在这个终端里点过鼠标（Coda 自己拦下的 Ctrl / ⌘ 点击不算）视为本人操作，直接按上一条打开（远端本机地址先转发），一次点击只放行一个；否则只在终端下方的提示条列出「远端程序请求打开 <主机/路径>」，由用户点「打开」或「忽略」（同一网址去重，最多 3 条）。回车不算本人操作，命令输出里夹带的请求不能借回车自行打开；非 `http(s)` 与坏数据丢弃，转义本身不显示在屏幕上。旧会话要重开终端才带上 `BROWSER`。
- **文件路径**：输出里像路径的片段（含 `/` 的路径、`名称.扩展名`，以及无扩展名的约定文件名：`Makefile`、`Dockerfile` 等 `Xxxfile` 写法、`README`、`LICENSE`、`CODEOWNERS` 等仓库说明文件、`.gitignore` 这类点文件；普通单词不查；含 `:行:列` 等后缀）悬停时经 `files/stat` 批量核实，相对路径依次接到 Agent 工作目录、窗格目录与起始目录，只给远端真实存在的文件或目录加链接；按住 Ctrl（macOS 为 ⌘）点击才打开。文件在应用内只读查看框打开并定位到行，目录在远程面板的「文件」视图进入；只经 SFTP 读取，从不在本机打开或执行。
- **Markdown 文档**：查看框与「文件」视图的预览里，`.md`、`.markdown`、`.mdx` 等，以及内容含 Markdown 标题或代码块的 `README`、`CHANGELOG` 等无扩展名说明文件，默认渲染显示，头部图标按钮切回源码（选择在本次运行内沿用；带 `:行号` 打开时看源码以便定位）。渲染由宿主可选组件 `markdownView` 提供，宿主不提供时只显示源码。文档里的链接由 Harness 接管：页内锚点滚到对应标题，`http(s)` 网址按上一条打开，相对与绝对路径按文档所在目录解析成远端路径、经 `files/stat` 核实后文件换到它、目录在「文件」视图进入，其他协议忽略；相对图片经预览接口从远端读出显示，网络图片照常加载。
- **CLI 自己折的行**：Claude Code、Codex 等 TUI 按宽度自行折行（不是终端的自动折行，`xterm.js` 看不出是同一行），窄侧栏里长路径与长网址常被折断、续行还带缩进。上一行正好写到最右一列时，与下一行去掉缩进后拼起来识别（向上、向下各最多 8 行）：路径先核实拼接后的整体，不存在再退回各段；网址只在续行开头像网址的后半段（含 `/`、`?`、`=`、`&`、`%`、`#` 或数字）时拼接。

### 4.6 远端写入范围与痕迹清理（`H-D14`）

- Coda 在远端写入的位置只限 `${XDG_CACHE_HOME:-~/.cache}/coda-harness/`（`uploads/`、`trash/`、`sync/<bindingId>/stage/` 推回暂存区、可选助手 `agent/<版本>/`、`BROWSER` 转交脚本 `bin/browser`；远程联调开启时另有套接字目录 `run/` 与 `bin/coda-local`、`bin/coda-launch` 两个包装脚本）与受管 tmux socket；镜像绑定目录内的写入，以及真人经文件栏或按住 Option / Alt 拖入的文件，属于用户授权的内容，不计入。目录权限 `0700`、文件 `0600`。
- 每次连接成功后与连接期间每小时执行一次清扫：删除对应会话已不存在的上传目录、存活会话中最后使用超过 24 小时的上传文件（可调）、超过保留期的远端回收内容，以及 `sync/*/stage/` 内超过 24 小时的残留推回暂存批次（限定在缓存根目录内、不跟随符号链接）。
- 主机设置展示远端痕迹占用，并提供「清理远端痕迹」（若会结束受管 tmux 会话则另行确认）。

---

## 5. 原生 TUI 操控与人机同控（`H-D13`、`H-D14`、`H-D18`）

### 5.1 原则

- **只走原生交互 TUI**：本地 Harness 对远端 CLI Agent 的一切操作都经其原生交互界面完成，与真人敲键盘同一路径；**不使用** `claude -p`、`codex exec --json` 等无头结构化委派。真人与本地 Agent 看的是同一个会话、同一块屏幕，真人随时接管；远端 CLI 以自己的交互模式运行，其权限提示与人工确认流程保持原样。
- **回答读会话记录，状态读屏幕**：远端 CLI 在交互模式下会把会话写入自己的会话记录（transcript）；适配器从会话记录读取回答与工具调用，屏幕只用于判定状态、对话框与回显。这仍是同一个原生 TUI 会话，不是委派。
- **适配器只读不改**：适配器只描述「某个 CLI 的屏幕怎么读、消息怎么进输入框、回答写在哪」，不改写 CLI 行为、不改远端 CLI 配置；未识别的 CLI 或版本降级为 `generic`（只读屏与原始按键），并如实返回 `unknown` 状态，不猜测。

### 5.2 借鉴 Magpie 的做法与远端落地

Magpie（`yetone/magpie`，Go 实现）的 `internal/tuidrive` 与 `internal/claudetui` 已在真实交互模式下长期驱动 Claude Code 与 agy。本项目按 `AGENTS.md`「外部项目只作参考」原则，以 Rust 在 `crates/codaHarness` 原生重写下列做法，不搬运其代码与依赖：

| Magpie 做法 | Coda 远端落地 |
| --- | --- |
| 在自有终端中运行真实交互程序（固定 200×50） | 远端真实 PTY（tmux 或普通终端），尺寸跟随侧边栏；侧边栏未挂载时保持最后尺寸 |
| 终端自答 `ESC[6n` 与 `ESC[c`，驱动可追加 `Replies`（如 agy 需要 `ESC[>c` 才开始绘制） | `PtyHub` 唯一应答者 + 适配器追加应答（§4.3） |
| 三种屏幕视图 `Plain` / `Now` / `Seen`（1.5s 重绘等待） | 同义的 `plain` / `now` / `seen`（§4.3） |
| 对话框只在屏幕底部按选项行匹配（选项行下方与标题下方各有字数上限），上方出现的相同文字视为历史（如恢复的会话），不是对话框 | 适配器对话框识别采用同一规则，避免恢复会话的历史被误判为待答对话框 |
| 选项绘制后稳定 300ms 再按键，刚绘制时按下的键可能丢失 | 对话框按键（经授权后）同样等待稳定（§5.6） |
| 粘贴前清洗：去除 C0、C1、DEL 与双向控制符，CR 转 LF；开头为 `/`、`!`、`#`、`&` 时前置换行，防止被当作命令 | §5.4 第 1–2 步 |
| 按长度与行数切段，每段一次 bracketed paste，过长中段整段粘贴；等输入框回显末尾文字或 `[Pasted text #n]` 再继续 | §5.4 第 4–5 步 |
| 150ms 后回车；消息未进会话记录则最多重按 4 次（粘贴尚未吸收时落下的回车会并入粘贴）；核对会话记录中的消息完整 | §5.4 第 6 步 |
| 以 `--session-id` 启动，从 `<projects>/*/<sid>.jsonl` 读回答，从不读屏取答案 | `claudeCode` 适配器同此，经 `exec` 通道增量读取远端会话记录 |
| 图片写入进程专属临时目录后粘贴路径，确认 `[Image #n]`；消息进入会话记录即删、进程结束删、其他进程清扫超期孤儿目录 | §5.7 三级自动清理 |
| 信任文件夹等对话框「只由用户作答」，未经授权不代答 | §5.6：信任、登录、权限类一律真人或主人授权卡 |
| 程序长时间无输出时列出其子进程与运行时长，说明「在等什么」 | `vpsTerminalWait` 超时返回 `waitingOn` |
| Windows ConPTY 会丢粘贴标记，需补空格等特殊处理 | 不适用：远端是 Linux PTY，字节经 SSH 传输，本机不经 ConPTY |

### 5.3 CLI 适配器

状态机：`starting → awaitingHuman { kind } | idle ⇄ working → ended`，`kind` 取 `trust | signIn | onboarding | resume | permission | unknownDialog`。

| 适配器 | 启动 | 状态判定 | 会话记录 |
| --- | --- | --- | --- |
| `claudeCode` | 侧边栏「新建 Claude Code 终端」以 `claude --session-id <uuid>` 启动，其余沿用用户默认（不加 `--dangerously-skip-permissions`） | 空闲：输入框（屏幕最后两条 `─` 分隔线之间）可见且底栏无「esc to interrupt」；忙碌：输入框上方 4 行或下方出现「esc to interrupt」（窄终端里底栏被截成 `esc to inter…` 时按 ≥5 字的前缀认），或输入框上方 12 行内有 spinner 行（行首 `·✢✳✶✻✽*` 之一 + 空格 + 不含括号与 `·` 的动词 + `…`，如 `✶ Spelunking… (3s · thinking)`；完成后的 `✻ Crunched for 12s` 没有 `…` 不算）；对话框按底部选项行匹配 | `~/.claude/projects/*/<sid>.jsonl`，经 `exec` 通道从偏移量增量读取 |
| `codex` | 侧边栏或中栏草稿启动 `codex`，续接用 `codex resume` | 同类屏幕特征，模式串单独维护 | 按终端状态栏线程号、实际进程打开的 rollout 或已知续接标识定位，见[远程 Codex](./harnessTermViewDesign.md#67-远程-codex) |
| `agy` | 侧边栏「新建 Antigravity 终端」启动 `agy` | 输入框提示符 `>`（含各模式占位符及窄终端 `...` 截断）；忙碌：页脚出现「esc to cancel」；对话框按底部选项行匹配（信任工作区、登录方式、命令权限菜单、`/resume` 会话列表），另识别带左侧竖线与 `ctrl+k approve · alt+j manage` 快捷键条的内联权限横幅（输入框上方、状态槽内或占屏均兼容） | `~/.gemini/antigravity-cli/brain/<uuid>/.system_generated/logs/transcript.jsonl`（优先按该进程 `log/cli-*.log` 定位最新会话 UUID，绝不读取认证凭据文件；不带 `cwd`，工作树回退 tmux 窗格/起始目录） |
| `generic` | 任意 shell 或程序 | 仅 `change` / `text` | 无 |

- **手动启动识别**：用户在 shell 里自己启动 `claude` / `codex` / 交互式 `agy`（排除 `acp`、`mcp`、`-p`/`--print` 等非交互子命令与参数）时，按前台进程（`tmux display -p '#{pane_current_command}'` 或 `ps`）识别适配器，会话记录按工作目录与启动时间匹配最新文件（Claude Code 先读进程自己登记的 `sessions/<pid>.json`，`agy` 先读进程对应的 `cli-*.log` 会话 UUID），匹配不到降级为纯读屏。
- **终端标题**：未指定标题的终端用「<适配器名> <终端 id 前 4 位>」（`终端` / `Claude Code` / `Codex` / `Antigravity`），并随识别出的适配器变化（tmux 会话重新接入时先以 shell 打开，认出 Claude Code 后标题跟着变，退出后变回「终端」）；用户或工具指定的标题不变。
- **版本维护**：模式串集中维护在各适配器内，并注明最后实测的 CLI 版本；匹配失败返回 `unknown` 并附屏幕尾部，交由本地 Harness 或真人判断。

### 5.4 消息发送流水线（`vpsTerminalSend` 的 `message` 动作）

1. **清洗**：`\r\n`、`\r`、U+2028、U+2029 统一为 `\n`；删除除 `\n`、`\t` 外的 C0、DEL、C1 控制字符与双向控制符（U+061C、U+200E/F、U+202A–U+202E、U+2066–U+2069）。这同时杜绝了在内容中嵌入 `\x1b[201~` 提前结束粘贴、使后续文字被当作按键执行的注入。
2. **开头防误解**：首个非空白字符为 `/`、`!`、`#`、`&` 时前置换行，使其按普通文字处理；斜杠命令只能经独立的 `command` 动作显式发送。
3. **前置检查**：适配器须为 `idle`（`working` 时默认拒绝，传 `queue: true` 才排队）；输入框须为空（有真人草稿返回 `PROMPT_NOT_EMPTY`）；须由本回合持有接管，或本次发送已获借用授权（§5.5）。
4. **分段粘贴**：按 UTF-16 长度、字节与换行数上限切段（优先在换行处、其次在空格处切，不切开组合字符，不切开以图片文件名结尾的行），每段一次 bracketed paste；过长的中段整段粘贴（TUI 折叠显示为 `[Pasted text #n]`）。对于 `claudeCode` 适配器且开启了 bracketed paste、篇幅在常规手输范围内（不超过 80 行且不超过 8000 UTF-16 单元）的多行或超 600 单元消息，改为按行拆成不超 600 UTF-16 单元的短 bracketed paste、行间以 `Ctrl+J`（`0x0a`）换行，既保留 `\t` 又不触发 CC 的 4 行 / 800 字折叠占位与 `<pasted_content>` 外部粘贴标记；超大文本仍走整段 bracketed paste。
5. **回显确认**：等输入框显示末尾文字（内容变长或输入框进入 `─── ↑ N more ───` 滚动态）或编号更大的 `[Pasted text #n]` 再继续；等待时长随长度增加（基准 10s，每 64 KiB 加 1s），超时返回 `MESSAGE_NOT_SHOWN`。
6. **提交与核对**：150ms 后回车；会话记录未出现新的用户消息则每 3s 重按，最多 4 次；有会话记录的适配器核对消息完整，不一致返回 `MESSAGE_MANGLED`。`generic` 只回车一次，以屏幕变化为准。

返回发送后的 `frameSeq`、会话记录偏移 `transcriptOffset` 与适配器状态。原始 `text` 动作同样经第 1 步清洗，供 shell 等 `generic` 终端使用；`key` 动作使用内置语义按键表（`Enter`、`Tab`、`Shift+Tab`、`Escape`、`Backspace`、方向键、`Home`/`End`、`PageUp`/`PageDown`、`Ctrl+C`、`Ctrl+D`、`Ctrl+K`、`Ctrl+L`、`Ctrl+U`、`Ctrl+Z`、`Alt+J`），在 Rust 层转译为标准 `xterm` 序列。

### 5.5 人机同控：控制权、借用、接管与收回（`H-D18`）

每个终端 Tab 在侧边栏与对话中始终显示当前控制权：

| 控制权 | 谁在操作 | 本地 Harness 能做什么 |
| --- | --- | --- |
| **我控制**（默认） | 真人直接在侧边栏操作 | 只读：`vpsTerminalSnapshot`、`vpsAgentTranscript`、`vpsTerminalWait`；要发送须**借用**：每次 `vpsTerminalSend` 弹授权卡（展示目标终端与将发送的内容），自动模式不免卡；主人选「本轮都允许」后本回合对同一终端不再询问。一次借用只覆盖本次发送的动作，发完即回到「我控制」 |
| **Harness 接管中** | 本地 Harness（真人可随时收回） | 连续发送消息与按键，不再逐次弹卡；远端 `trust` / `signIn` / `permission` 对话框上的确认类按键仍须主人授权卡（§5.6） |

- **交给 Harness**：在对话中讨论后，Harness 调用 `vpsTerminalTakeover` 申请接管，弹授权卡（展示主机、终端与本次接管目标）；主人允许后进入「Harness 接管中」，侧边栏该 Tab 加醒目边框，顶部显示「Harness 接管中 · <目标> · [收回]」。
- **开新会话**：Harness 调用 `vpsTerminalOpen`（主机、`claudeCode` / `codex` / `agy` / `generic`、目录、是否 tmux 持久），弹授权卡；允许后新 Tab 不抢焦点，标记「由 Harness 打开」（标签上的 H 常驻；终端上方的提示条点「知道了」后本次运行内不再出现，切换标签或离开 Harness 页面再回来都不会重现），并在本回合内处于「Harness 接管中」。Harness 不能结束远端会话（`kill` 只由真人操作）。
- **立即收回**：接管期间真人在该终端按下任意键（纯修饰键与复制快捷键除外）、粘贴图片、拖入文件或点「收回」，控制权立即回到「我控制」：
  - 触发收回的那一下按键**只用于收回，不发往远端**，之后的按键照常送达；粘贴图片与拖入文件先经 `controlGate` 与后端收回控制权后再上传写入；远端正在运行的任务（如 Claude Code 正在执行的回合）继续运行，不发送 `Esc`、`Ctrl+C` 等任何中断；
  - Harness 尚未执行的动作全部取消；正在进行的粘贴立即停止，已进入输入框的文字保留且不再按回车，由真人决定；
  - Harness 当前工具调用返回 `CONTROL_RECLAIMED { applied }`（`vpsTerminalWait` 返回 `reason: "controlReclaimed"`），并在对话中说明交还时的进度；之后 Harness 仍可读画面与会话记录，但再发送须借用授权或重新申请接管，不能自行恢复接管。
- **不触发收回**：点击、滚动、选中文字、焦点事件、鼠标上报与终端查询应答都不算收回（§4.2 `origin`）。
- **接管随回合结束**：接管绑定在发起它的对话回合；回合完成、出错或主人点停止时自动交还「我控制」，远端任务照常运行。例外：远程联调开启时勾选了「联调期间可接管本绑定的终端」，联调会话里批准的接管随会话延续，持续到联调结束（[`harnessRemoteLinkDesign.md`](./harnessRemoteLinkDesign.md) §9.4）；真人按键收回后再接管仍弹卡。远端任务较长时，Harness 以 `vpsTerminalWait`（`waitFor: "idle" | "awaitingHuman"`）等待，等待期间不发起模型调用。
- **接续上下文**：重新接管时，Harness 先读取上次交还以来的会话记录增量，接上真人期间的操作。
- **发送前检查**：借用与接管都要求发送消息前输入框为空（有真人草稿返回 `PROMPT_NOT_EMPTY`）；发往远端的内容受外传闸门约束（§9）。
- **对话与终端互引**：终端内选中文字可右键「发到 Harness 对话」作为引用；对话中 Harness 起草的提示词带「发到 <终端>」按钮，由真人点击发送（属于真人输入，不需要接管）。
- **通知**：接管期间远端出现需要真人的对话框，或任务回到空闲时，发系统通知并在对话中出卡片。

### 5.6 等待真人的对话框与代批防护

- `trust`、`signIn`、`permission`（远端 Agent 请求执行命令或改文件的授权菜单）及跳过权限类免责声明：本地 Harness 发送任何会选中或确认选项的按键（`Enter`、数字、`y`、方向键加 `Enter` 等）时，`reviewToolCall()` 一律要求**主人授权卡**（卡片展示远端对话框原文与将按下的选项）；自动模式与「本轮都允许」均不放行，没有提问通道时直接拒绝。真人在侧边栏作答不受限。
- `onboarding`（主题、安全须知等纯引导页）与 `resume` 对话框可经常规审查推进。
- 对话框按键前确认目标选项已稳定绘制 ≥ 300ms。

### 5.7 文件与截图直达远端 TUI 及自动清理（`H-D14`）

远端 CLI 读不到本机的文件与剪贴板图片，因此：

- **入口**：把文件拖到终端区域，或在终端内粘贴图片（接管期间均先经 `controlGate` 与后端收回控制权后再上传写入，重连中拦截；本地 Harness 经 `vpsTerminalSend` 的 `files` 发送，传 `paste: false` 走自身租约）。拖放经宿主转发的系统拖放事件取得本机路径（§7.2）。
- **上传**：经 SFTP 直传——拖入的文件从本机路径流式读取，粘贴的图片从内存上传，本机不生成临时副本。默认放到远端 `~/.cache/coda-harness/uploads/<terminalId>/<sha256 前 8 位>-<原文件名>`（文件名清洗后使用；目录 `0700`、文件 `0600`），单个文件上限 200 MiB、单终端配额 1 GiB（可调，超出按最久未用淘汰）；大文件上传按 §6.12 调优并发并受前台优先约束。上传目录在项目目录之外，不会被同步或提交。
- **放进当前目录**：按住 Option / Alt 拖入时改为上传到终端当前所在目录（tmux 取 `#{pane_current_path}`），作为正式文件长期保留、不参与自动清理，重名时弹窗确认。
- **插入**：以 bracketed paste 把远端绝对路径粘贴进输入框（含空格时加引号）；图片在 `claudeCode` 适配器下等待输入框出现编号更大的 `[Image #n]` 确认，在 `agy` 适配器下等待输入框上方出现更大的 `N media attached` 确认，未确认则保留文字路径并提示。
- **排队与取消**：与文件栏共用传输闸门（§6.9），排队时提示条显示「等待中」。提示条上的「取消」取消整次上传：同一次粘贴或拖入的其余文件不再传，远端路径不插入，写了一半的临时文件删除，已传完的留在上传目录按下条清理（放进当前目录的保留）。
- **自动清理**（仅上传目录，无需用户操作）：
  1. **已读入会话即删**：适配器能确认 CLI 已把内容读入会话时立即删除。`claudeCode` 的图片以「含该图片的消息出现在会话记录」为准（Magpie 以此为前提删除，实施时按 CLI 版本实测确认）；非图片文件由 CLI 按路径按需读取，无法确认，转入第 2 级。
  2. **会话结束即删**：终端「彻底结束」、普通终端退出或 tmux 会话结束时删除整个 `uploads/<terminalId>/`。tmux 模式由受管 server 的 `session-closed` 钩子在远端执行清扫，不依赖本机在线或 Coda 进程存活；普通终端以包装 shell 的 `EXIT` / `HUP` trap 删除，本机在通道关闭时再补发一次删除。
  3. **孤儿与超期清扫**：按 §4.6 在连接成功时与连接期间每小时执行（会话已不存在的目录、最后使用超过 24 小时的文件）。
  4. **一键清理**：主机设置「清理远端痕迹」立即清空 `uploads/`。

---

## 6. 本地工作树镜像同步引擎（`H-D5`、`H-D6`、`H-D15`、`H-D16`、`H-D19`～`H-D21`）

### 6.1 工作树共享、`.git` 各自独立

- **只同步工作树**：`.git/` 两端各自独立，任何模式都不同步（硬底线）。两端各自持有同一仓库的克隆，本机 `git status` 会把远端未提交改动显示为本地改动，这正是「源码共享」。
- **提交历史回流**：远端 `HEAD` 前进时与远端文件改动并入同一张「远端有改动」提醒卡（§6.2），标题写「远端有 N 个新提交」（本机已取入远端提交但本机 `HEAD` 仍落后时照样提示落后的提交数，直到跟上；本机有远端没有的提交且已取入时不再提示），点「同步到本机」先落文件、再经 `exec` 通道生成只含本机缺失提交的 `git bundle`（本机 `HEAD` 与最近 16 个分支、远程跟踪引用里远端认得的提交都排除；本机已有远端提交时不传输，只移动远程跟踪引用） 流回本机并执行 `git fetch <bundle>`（只传数据，不执行任何钩子），取入 `refs/remotes/coda-remote/<分支>`；本机 `HEAD` 是远端 `HEAD` 的祖先（本机落后）时，再按 `H-D21` 的规则让本机分支与 `HEAD` 跟到远端提交、暂存区换到该提交并保留主人自己暂存的内容（工作区文件早由同步落好，不碰），并重新记下两端 `HEAD`、不当作切换分支暂停；本机合并、变基、拣选或还原进行到一半，或暂存的文件在远端提交里也改过时，只取入、不移动 `HEAD` 与暂存区，并说明原因；远端改写过历史（amend、变基）时照常更新 `coda-remote/<分支>`，本机停在改写前的提交，由主人确认后自行 `git reset`；本机有远端没有的提交时只取入，提示先把本机提交推到远端或自行合并 `coda-remote/<分支>`。本机推往远端同理（只取入、不跟随）。
- **依赖与构建产物各端独立**：跟随 `.gitignore` 时 `node_modules/`、`target/` 等天然不同步，两端各自原生构建、互不覆盖；需要拉回远端产物（如 `dist/`、`release/`、`*.apk`）时把对应目录加入例外。
- **嵌套工作树与仓库不透明**：与 `git status` 一致，当前工作树之下的其他工作树（如 `.claude/worktrees/x`、`.worktrees/x`，来自远端 `git worktree list`）与本机扫描遇到的嵌套仓库（含 `.git` 的子目录，跟随 `.gitignore` 模式）两端都不同步其中的内容；在远端刚 `git worktree add` 时，同一轮先刷新工作树列表再处理改动，检出的文件不会先落到本机。
- **工作树跟随（`H-D21`）**：绑定的 `remotePath` 始终是当前同步的工作树，第一次切换时另记 `repoRoot`（主工作树），当前工作树被删除后仍可经它列出并切回。工作树列表随每次 `HEAD` 检查在同一条 `exec` 里刷新，绑定后才出现的标为「新」（已见集合存在状态库，第一次列出的全部视为已见；删除后从中去掉，同一路径再建会再次提示）。切换（`POST …/switchWorktree`）依次：拒绝用户暂停与熔断、占用等暂停（分支切换暂停可直接切换）→ 在旧工作树上补扫一次本机 → 仍有未推回改动、冲突或待审时拒绝（`WORKTREE_BLOCKED`；当前工作树已被删除时不拦），本机合并、变基等进行到一半时同样拒绝→ 改路径并按远端摘要把内容相同的文件记为已一致 → 以远端为准跑一轮（不触发熔断，被覆盖与删除的本机文件进回收目录）→ 本机 git 跟随：缺的提交经 `git bundle` 取入，本机没有同名分支就新建、落后就快进，再把 `HEAD` 指过去；同名分支有远端没有的提交或已在本机别的工作树检出时不动它，`HEAD` 分离在远端提交上；暂存区随之换到该提交，主人自己暂存的内容保留（暂存的文件在两个提交间也变了时不跟随并说明原因），工作区文件不动。

### 6.2 手动同步与同步屏障（`H-D5`）

同步全部手动进行，不做任何自动落地或自动推送（2026-12-10 起；原实时镜像、实时双向、单写者令牌、越权写、「交回远端」提示与回合读后延迟落盘均已移除，旧绑定 `index.json` 里的 `delivery` / `writer` / `autoResume` 读入时忽略，写出时仍带常量 `delivery` 以便回退旧版本不丢绑定）。

- **只检测**：绑定生效后三个后台循环照常监听两端（§6.5），每轮只做「检测」：本机改动登记为「待推回」，远端改动按文件记入 `incoming`（新增 / 修改 / 删除 / 两端都改，附样本路径与大小），都不落盘、不传输；两端都改的文件不写进状态库，但计入待推回数与待推回清单（同步时先三方合并，合并结果随推回发往远端，推回授权卡据此列出）；远端 `HEAD` 前进另记新提交数。检测按远端视图覆盖的范围更新 `incoming`，本机单独重扫不会清掉远端改动。
- **「远端有改动」蓝色提醒卡**：`incoming` 非空或远端有新提交时，状态条上方出现一张蓝色提醒卡：标题「远端有 N 处改动、M 个新提交」，第二行写远端 `分支@提交` 与各类改动数，悬停看样本路径；按钮 **「同步到本机」** 先跑同步屏障（`handoff to: "local"`）把当前远端文件拉到本机并核对一致，再在本机落后时让本机 git 跟到远端提交（同 §6.1「提交历史回流」）；只有新提交、没有文件改动时只做后一步。右上角「暂不同步」收起该卡，改动数、提交数或远端提交变化时重新出现；状态条的「远端改动 N」计数可把它叫回来。停止、暂停或未连接时不显示。
- **「本机改动未推回」蓝色提醒卡**：待推回非空时出现，按钮「查看」打开详情的待推回页，**「推回远端」** 经同步屏障推送（`handoff to: "remote"`：先把远端改动同步到本机、检查冲突，再推回并核对一致），右上角「暂不推回」收起，待推回数变化时重新出现。
- **同步屏障**（`vpsSyncHandoff` 与上述按钮共用）：绑定已停止或在等主人确认（熔断、分支切换）时拒绝；否则排他执行一轮完整同步（熔断照常检查，超限即停下等确认）→ `to: "remote"` 时推送待推回 → 双端哈希核对一致；存在未决冲突时返回冲突清单而不覆写。「同步并在本地构建」（§6.11）与远程联调的本地构建（[`harnessRemoteLinkDesign.md`](./harnessRemoteLinkDesign.md)）同样先过屏障。
- **停止记忆**：状态条「停止同步」把用户暂停写进状态库（`meta.userPaused`），重启 Coda、重新连接主机后保持停止（只在界面显示「已停止」，不检测改动）；点「恢复同步」才重新检测。没有被停止的绑定在 Coda 重启或主机重连后自动继续检测（只检测，仍不自动同步），不再有「重新连接后自动恢复」选项。
- **本地 Harness 与 Agent**：对话里的 Harness / agy 只能经 `vpsSyncHandoff` 显式同步：`to: "local"` 直接执行，`to: "remote"` 经工具推回时把主人确认过的完整未截断待推回清单与内容指纹（普通文件 ≤ 4 MiB 算 SHA-256，超出退化核对大小/修改时间/可执行位；预览为空时同样传空清单）传入屏障；`pushPending` 在远端未变检查前后逐项核对，一旦对账后新出现待推回、原本为空变为非空或内容变化，拒绝推送并返回 `409 SYNC_PENDING_CHANGED`（工具最多重新预览并弹卡一次）。真人在同步面板点击「推回远端」仍按当前待推回直接推送，无需批准清单。本机 `write` / `edit` 写镜像目录只会进入待推回，不再申请写者。

### 6.3 三档同步过滤模式（`H-D6`）

| 模式 | 过滤逻辑 | 适用场景 | 交互与提示 |
| --- | --- | --- | --- |
| **1. 跟随 `.gitignore`（默认推荐）** | 解析仓库内各级 `.gitignore` 与 `.git/info/exclude`（`ignore` crate） | 跨 OS 开发（Mac / Win ↔ Linux VPS） | 附「同步 `.env*` 环境文件」开关与文件树右键「强制同步 / 排除同步」例外 |
| **2. 全量直同步** | 不应用 `.gitignore`，同步选定目录下全部普通文件（安全硬排除除外） | 同 OS / 同架构双端，或无原生二进制的脚本、素材、数据仓库 | 本机与 VPS 的 OS 或 CPU 架构不一致时展示一行风险提示（`node_modules` / `target` 跨 OS 覆盖），不阻断，可单独排除子目录 |
| **3. 自定义规则** | 标准 `.gitignore` 语法的白 / 黑名单 | 精细控制子目录或大文件 | 规则语法即时校验与命中预览 |

- **两端规则对称**：只用仓库内规则与绑定自定义规则，**不读任一端的全局 `core.excludesFile` 与用户级忽略文件**（两端全局规则不同会导致一端忽略、另一端误判为删除）；规则集在本机计算后下发远端使用。
- 全部模式默认排除 `.DS_Store`、`Thumbs.db`、`desktop.ini` 与 §6.8 硬排除项。

### 6.4 熔断与自动暂停（`H-D6`）

熔断只在手动同步（「同步到本机」「推回远端」「同步并在本地构建」、`vpsSyncHandoff`）要落地时检查，首轮对齐与切换工作树不受熔断限制：同步批次在传输前汇总，触发任一条件即**暂停该绑定**并在侧边栏弹出提醒卡（标题「改动较多：远端变更 / 删除 N 个文件」，悬停列出样本路径，按钮 `[继续同步]` `[排除…]` `[跳过这批]`）。批次在落地前即被搁置：「继续同步」立即照常同步这一批；「排除…」把规则加入排除后同步其余改动；「跳过这批」不动任何文件、清除暂停——远端新增与变更不拉取（远端再改动时重新提示）、远端删除在本机保留并记入待推回：

- **新增 / 变更**：单批超过 2,000 个文件或 500 MiB（可调或关闭）。
  > 检测到 `<dir>` 新增 4,300 个文件（680 MiB）
- **删除**：单批删除超过 200 个文件或超过已跟踪文件的 5%（可调）。
- **分支切换**：任一端 `.git/HEAD` 非快进变化（切分支、rebase、reset）时检测循环也会暂停，提示「X 切换到 `<branch>`」，按钮 `[以远端为准同步]`（立即把远端内容同步到本机，本机被覆盖的版本进回收目录）`[以本机为准]`（本机差异列入待推回，不改远端）；工具与接口另有 `stayPaused`（「先不处理」）。

### 6.5 同步引擎运行机制

1. **首次镜像加速**：远端具备 `tar` 与 `zstd` / `gzip` 时经 `exec` 通道按规则集流式打包；本机**逐条目校验后**经 `WriteQueue` 落盘（拒绝绝对路径、`..`、越界符号链接、硬链接、设备文件与非法文件名），不整包解压。远端不具备时回退 SFTP 并发拉取；增量传输的选路与降档见 §6.12。
2. **本机侧检测**：macOS 与 Windows 对同步根注册单条原生递归监听（FSEvents / ReadDirectoryChangesW）并在事件层过滤 `.git` 内部、`.codaSync-*` 临时文件与规则集，避免逐目录注册耗尽文件描述符；Linux 保持非递归目录树监听。`notify` 事件经 250ms 合批，先比大小与时间、变化时再算 `sha256`；Windows 事件缓冲溢出或 macOS FSEvents 要求重扫时立即做一次目录对账，另每 10 分钟全量对账。
3. **远端侧检测**（无助手时按可用性依次选用，不向 VPS 安装常驻进程）：`inotifywait -m -r`（先检查 `fs.inotify.max_user_watches`）→ 仓库内 `git status --porcelain=v2 -z --untracked-files=all`（利用索引缓存）→ `find -newer <标记文件> -printf` 单次流式输出；**不用 SFTP 逐目录扫描**（每个目录一次网络往返）。空闲时退避，每次 `vpsTerminalWait` / `vpsExec` 结束及适配器 `working → idle` 时立即检查一次。检测结果只更新提醒与计数（§6.2），不落盘。
4. **三方基准**：`state.db` 记录上次一致时的 `baseSha256`、大小与 mode；主人同步时单边改动或删除直接落地，双边改动按 §6.6 处理。
5. **不跨端传播 mtime**：落盘使用本机当前时间，`state.db` 各记各端看到的时间，避免 `cargo`、`make` 因源文件时间早于产物而漏编。
6. **与本地 Agent 的竞态**：本机写入一律经 `coda_core::storage::WriteQueue`（仅在单文件落盘替换的临界区按目标文件持锁，不在网络传输期占用锁）。远端改动只在主人或工具显式同步时落地，本地 Harness 回合中途不会被后台同步改动文件（原「回合读后延迟落盘」随之移除）。
7. **占用**：绑定生效期间持有 §3.1 跨 App 绑定锁；目录同时被其他 Coda 进程以工程租约占用时遵循 `Leases` 冲突提示。

### 6.6 可恢复性与冲突处理（`H-D15`）

- **回收目录**：本机覆盖或删除前，旧版本移入 `<data>/harness/syncBindings/<bindingId>/trash/<日期>/`；远端移入 `~/.cache/coda-harness/trash/<bindingId>/<日期>/`。默认保留 7 天，本机回收目录另设 2 GiB 配额，超限时从最旧批次开始淘汰且永不删除最新一批（单批自身超配额时仍保留）；远端按 §4.6 清扫；侧边栏可按批次恢复。
- **冲突副本不进工作树**：双边改动同一文件时，本机工作树保留本机版本，远端版本存入 `<data>/…/conflicts/`（不会被编译器或打包器扫到，也不会被同步回远端），侧边栏标黄并提供 diff 与「保留本机 / 采纳远端 / 手动合并完成」。
- **冲突来历**（`sync/conflictOrigin.rs`，`POST .../conflictOrigins`，一次至多 30 项，只读）：同步详情「冲突」页为每项列出「本机 修改于 <时间>」与「远端 已提交 <分支>@<提交> · <提交时间>」（远端未提交为「未提交 · 修改于 <时间>」），两端时间相差超过 1 分钟的较新一端标「较新」，并把对应的「保留本机 / 采纳远端」设为推荐按钮；展开时给出远端该文件最近 12 个提交版本里与本机版本最接近的一个（「完全相同」或「相差 N 行」，它早于远端最近的提交时提示「本机像是旧版本」）。有两项以上远端较新时顶部给「采纳远端较新的 N 项」，确认后逐项采纳远端（本机版本进回收目录）。时间只作提示：本机时间是文件最后写入本机的时间（从远端同步来的即当时的落地时间），两台机器的时钟可能有误差；来历读取失败不影响处理冲突。
- **自动合并**：≤ 1 MiB 的文本文件在 `base/` 保存基准内容，双边改动不重叠时自动三方合并并记入同步日志；重叠时才进入冲突。

### 6.7 跨平台路径与文件属性

- Windows 拦截保留设备名（`CON`、`NUL`、`AUX` 等）与非法字符（`:`、`*`、`?`、`"`、`<`、`>`、`|`），长路径统一以 `\\?\` 前缀写入。
- 大小写不敏感文件系统上，远端仅大小写不同的双文件暂停并告警；Unicode NFC / NFD 形式不同但显示相同的文件名同样按冲突处理，不自动改名。
- 可执行位：Windows 无法表达时以 `state.db` 中的 mode 为准回传，不把 `0755` 改成 `0644`。
- 符号链接：根内相对链接照常同步；Windows 未开启开发者模式无法创建时记为跳过并提示。

### 6.8 安全硬排除与同步工作区信任门（`H-D10`）

**硬排除**（任何模式都不可关闭，在界面「安全保护清单」中展示）：

- `.git/` 整个目录；
- `.coda/`、`.coda.json`（工程身份不随同步跨机复制）、`.agent/`（左侧 Harness 的会话与附件，本机专属）、`.memory/`（可单独开启同步，默认隔离）；
- 指向同步根之外的符号链接（绝对路径或 `..` 逃逸）、硬链接、设备文件与 FIFO，跳过并记录提示。

**信任门**：同步过来的内容可能在本机被执行（`postinstall`、`build.rs`、`.cargo/config*` 中的 `rustc-wrapper` / `runner`、`Makefile`、`.vscode/tasks.json` 的 `folderOpen` 任务等），也可能被本地 Agent 当作项目指令读取。因此：

- **可执行配置清单**：`package.json`、各语言锁文件（`bun.lock`、`package-lock.json`、`pnpm-lock.yaml`、`yarn.lock`、`Cargo.lock`）、`Cargo.toml`、`build.rs`、`.cargo/config*`、`rust-toolchain*`、`Makefile`、`CMakeLists.txt`、`.npmrc`、`.yarnrc*`、`bunfig.toml`、`.envrc`、`.tool-versions`、`pyproject.toml`、`setup.py`、`requirements*.txt`、`.pre-commit-config.yaml`、Git 钩子目录与配置（`.husky/**`、`.githooks/**`、`lefthook.yml`）、`.vscode/**`、`.idea/**`、`.devcontainer/**`（可在设置中扩展）。
- **Agent 指令文件清单**：`AGENTS.md`、`CLAUDE.md`、`.claude/**`、`.cursor/**`、`.cursorrules`、`**/SKILL.md`。
- **待审效果**：远端改动命中上述清单时，`state.db` 将其标为「待审」，侧边栏显示「待审 N」；本地 Harness 在该工作区运行 shell、构建或安装类命令前，或加载被改动的指令文件前，`reviewToolCall()` 弹出 diff 确认卡，主人确认后清除待审。「变更」页的提交会运行仓库钩子，有待审项时直接拒绝，提示先到同步面板审阅。同步落在工程子目录时，在工程根目录（或其他包含该子目录的目录）运行命令同样先弹卡，卡片注明「子目录 <名>/」，路径相对该子目录；工程根目录自己的指令文件不属于同步，不会被扣下。本机编辑器与终端不受拦截，状态条持续提示。无论同步详情（含「全部确认」与分组确认）还是 `reviewToolCall()` 放行，确认请求都逐项携带展示时的版本标记（`version`），后端在绑定操作锁下只清除版本仍匹配的待审项并返回未匹配的 `stale` 路径；若确认期间远端又改写待审文件，详情页提示「内容已变化，请重新查看」并重拉列表，工具确认门直接拒绝放行。

- **本机 git 例外（`H-D23`）**：远端写入的受控文件落地后，若同步根是本机 git 工作树的根目录，就拿落地内容与本机可信提交里同一路径的版本比对（`git hash-object --no-filters` 对 `git cat-file --batch-check <提交>:<路径>`）：可信提交只有本机 git 从远程（origin 等）取到的 `refs/remotes/*`（按提交时间取最新 24 个，Coda 自己的 `coda-remote/*`、`coda-local/*` 除外）与首次按 git 对齐前本机检出的提交（状态库 `trustHead`）。相同即视为本机早已有这份内容，不列待审；被本机 git 跟随移动过的分支、Coda 从远端主机取入的提交都不算可信来源。删除与自动合并的结果照常待审。
- **按提交分组确认**：同步详情「待审」页读取待审项时顺带在远端查一次 `git status` 与内容摘要，把远端工作区与 `HEAD` 一致且仍是落地内容的标为「远端已提交（`<分支>@<提交>`）」，其余为「远端未提交的改动」，每组可一次确认。

### 6.9 侧边栏 SFTP 文件栏与拖进拖出（`H-D14`）

- **「远端文件」Tab**（H2a）：基于同一连接的 SFTP 子系统，浏览整台 VPS 任意路径，预览文本与图片，并可对任意目录右键「同步此目录到本地工作区」。远程终端里点开的目录、查看框的「在远端文件中显示」会切到本标签进入该目录并选中文件（§4.5）。
- **拖进**：从访达 / 资源管理器拖到文件栏某个目录即上传到该目录（经宿主转发的系统拖放事件取得本机路径），重名时确认。
- **拖出**：网页界面无法直接把远端文件交给系统。按下拖动时先把选中项下载到本机拖拽缓存 `<data>/harness/dragCache/`（显示进度），完成后由宿主发起系统原生文件拖拽（桌面外壳经 `drag` crate 发起，macOS 与 Windows 均支持，Linux 沿用「不支持」；宿主 `startFileDrag` 对应路由 `POST /stages/drag`）；合计超过 50 MiB 时改为「下载到…」。拖拽结束（放下或取消）后删除缓存，应用启动时清扫超过 1 小时的残留。交互细节实施时在双平台实测校准。
- **排队、取消与重试**：同一台主机的上传、下载、拖出暂存与终端上传共用一把传输闸门，逐个进行。文件栏在前端按主机排队，轮到才发请求（等待中的请求若都发出去会占满 WebView 对本机的 6 条并发连接）；被终端上传等挡住时由后端在 `files.progress` / `upload.progress` 里报 `queued`，界面都显示「等待中」。取消经 `POST /hosts/:hostId/files/cancel`（正文 `opId`：文件栏操作的 `opId`，或终端上传的 `uploadId`；已结束时返回 `cancelled: false`），与其他远程路由一样只限本机。取消只置信号，由传输自己停下：关闭句柄，删除写了一半的临时文件（远端或本机的 `.<随机>.part`）、本次新建而仍为空的目录与整个拖出暂存，已传完的文件保留，原请求以 409 `TRANSFER_CANCELLED` 结束，期间界面显示「正在取消…」。上传与下载失败时可「重试」，沿用原主机、目录与路径；首次已传完的文件会按同名项再问是否覆盖。限制：取消时连接恰好已断，远端临时文件无法删除。
- **不做 OS 级挂盘**：整台服务器的浏览只在文件栏内进行；不采用网络文件系统、WinFsp、macFUSE 或系统云盘框架（`H-D5`）。

### 6.10 可选会话级远端助手（`H-D16`，H2b）

- **形态**：`crates/codaHarness` 内的独立 bin（远端助手，不进 `codacli` 内核），沿用统一发布链与同一更新密钥签名，签名 `kind` 与 `cli` 等现有类型隔离；首次使用前弹窗说明用途、体积与位置，经确认后上传到 `~/.cache/coda-harness/agent/<版本>/` 并校验 SHA-256 与签名。
- **运行**：只在 SSH 会话期间经 `exec` 通道 stdio（JSON 行协议）运行，通道关闭即退出，不装服务、不留常驻进程。
- **能力**：inotify 实时监听、按同一规则集过滤、远端计算哈希、分块增量传输与目录列举。
- **回退**：未确认、架构不支持或校验失败时回退 §6.5 无代理方案。
- **实现（H2b，as built）**：独立 crate `crates/codaHarness/agent`（`coda-harness-agent`，`[profile.agent]` 体积优先构建，两个 musl 目标各约 1.1–1.4 MB），签名类型 `harnessAgent` 与 `cli`、模块包隔离，覆盖版本、协议号与各架构的大小和 SHA-256；发布时由 `packHarnessAgent.ts` 随模块包一同上传，应用在主人同意后下载、验签并存入 `<data>/harnessAgent/`，每次上传前与启动前重新核对 SHA-256。同意按主机保存（`GET` / `POST /hosts/:id/helper`），缺省不使用；出错或校验失败时同一轮回退无代理方案并在当前连接内暂停重试 10 分钟。所有路径拒绝 `..`、绝对路径、符号链接父目录与 NUL；仅开发构建可用环境变量加载未签名本地构建。
- **远程联调（协议 2）**：本机发 `linkOpen` 后，助手在 `<缓存根>/run/`（`0700`）下监听一个 Unix 套接字（`0600`，按 `SO_PEERCRED` 核对 UID，最多 32 个客户端），把远端 `coda-local` 的请求作为 `link` 事件转给本机、把本机的 `linkSend` 帧原样转回；不解释请求内容，仍不打开网络套接字、不 fork、不后台化；`linkClose`、标准输入 EOF 或协议错误时关闭监听并删除套接字。协议 1 的旧助手开不了联调。详见 [`harnessRemoteLinkDesign.md`](./harnessRemoteLinkDesign.md) §4。

### 6.11 本地构建闭环（`H-D19`）

- **构建预设**：每个镜像绑定可保存一条或多条本地命令（如 `bun install && bun run build:desktop`），存入 `syncBindings/index.json`，不写进项目目录。
- **「同步并在本地构建」**：状态条按钮先执行同步屏障（把远端改动同步到本机并核对一致），再把「在本机执行 <预设>」作为一条消息发给左侧 Harness 对话（镜像落在当前工程子目录时注明在该子目录下执行，不切换工作区），由 Harness 经本机终端工具 `bash`（§8.5）执行并在对话中展示输出；命令照常经 `reviewToolCall()` 与信任门（远端改动了可执行配置时先弹 diff 卡）。
- **闭环**：构建或测试失败时，主人可让 Harness 把关键错误整理后发回远端 CLI（借用或接管），远端修复后再次「同步并在本地构建」；接管模式下 Harness 可自动循环，主人随时收回。发回远端的内容受外传闸门约束（§9）。

### 6.12 传输性能与前台优先（`H-D20`）

终端、同步、文件栏与上传共用 §4.1 的一条 SSH 连接，不另开数据连接。

- **瓶颈在往返延迟，不在加密**：单条通道吞吐约等于「在途数据上限 ÷ 往返延迟」。AES-GCM（硬件加速）与 ChaCha20-Poly1305 的加解密远快于网络；不启用 SSH 自带的 zlib 压缩（单线程且慢），压缩由打包流的 `zstd` 完成。
- **单通道理论上限**（按库默认值；实际还受带宽与丢包限制）：

  | 往返延迟 | 下载（接收窗口 2 MiB） | 上传（`russh-sftp` 默认在途 512 KiB） | 上传（调优后用满 2 MiB） |
  | --- | --- | --- | --- |
  | 20 ms | 约 100 MiB/s | 约 25 MiB/s | 约 100 MiB/s |
  | 80 ms | 约 25 MiB/s | 约 6 MiB/s | 约 25 MiB/s |
  | 200 ms | 约 10 MiB/s | 约 2.5 MiB/s | 约 10 MiB/s |

- **上传**：把 `russh-sftp` 的并发写请求调到用满 OpenSSH 服务端每通道固定的 2 MiB 窗口，并按在途量放宽单请求超时（默认 10 秒，慢线路上排队的请求会被误判超时）。
- **下载与大文件**：不调大全连接共用的接收窗口，改为按 §4.1 剩余配额开 2–4 条通道并行（SFTP 分段读写或多个打包段），合计吞吐按通道数倍增，完成后核对 `sha256`。
- **小文件与增量选路**：SFTP 每个文件要「打开、读写、关闭」多次往返，逐个传输时 200 ms 延迟下 1000 个文件约需 10 分钟。一批改动不超过 20 个文件且合计不超过 1 MiB 时，经 SFTP 流水线传输（最多 32 个文件同时在途）；超过时按文件清单经 `exec` 通道 `tar` + `zstd` 打包流一次传完（只需一次往返加传输时间，源码通常可压缩 3–5 倍），本机同样逐条目校验后落盘（§6.5 第 1 步）。切分支、生成代码、全仓库格式化等批量改动由此受益。阈值实施时实测校准。
- **大文件**：无增量差分（Windows 没有 `rsync`），改动后整文件重传；单文件超过 100 MiB 时首次同步前确认并显示进度。分块差分只由 H2b 可选远端助手提供（§6.10）。
- **前台优先**：同一条 TCP 连接按顺序送达，批量数据会排在终端输出前面。以下任一情况视为前台活跃：真人或 Harness 最近 3 秒内向终端输入、交互往返延迟（以 SSH keepalive 测量）升到基线 2 倍以上。前台活跃时批量传输降档：只保留 1 条批量通道、SFTP 在途请求降到 256 KiB、暂停启动新的打包段（打包流按段执行，每段压缩后不超过 4 MiB）；前台空闲后逐步恢复。
- **不能靠慢读限速**：`russh` 收到数据即补充接收窗口，并把数据推入每通道有界队列（默认 100 条），队列满时会阻塞整条连接的读循环，终端随之卡住。因此批量通道的读取方必须及时取走数据（落盘慢时先进本机缓冲），限速只通过请求量、打包段与并行通道数实现。
- **限速与诊断**：每台主机可设速率上限（MB/s，默认不限）；状态条显示当前速率与预计剩余时间；主机诊断显示往返延迟、实测吞吐与会话通道占用；远端拥塞控制算法为 `cubic` 且往返延迟较高时，提示可在服务器开启 BBR（只提示，不修改服务器）。

---

### 6.13 首次按 git 对齐（`H-D23`）

远端同步目录是 git 工作树的根目录时，开启同步默认按 git 对齐（`initial: "git"`；前端在预检给出 `gitAlign` 时发送，未指定方向时后端同样默认）。本机是另一个仓库（远端认不出本机 `HEAD` 与任何本机引用的提交）或远端不是 git 时回到三选一；指定 `git` 而不能对齐时 `409 INITIAL_REQUIRED`。

- **判定**（`sync/gitAlign.rs`）：先照常比对两端（同大小比摘要），内容一致的直接记为基准。对内容不同、只在本机或只在远端的路径，在远端一次 `git log --raw --full-history -- <路径…>` 取出各路径历史上出现过的对象名，本机用 `git ls-tree HEAD` 与 `git diff --name-only HEAD`（按 git 规则比，换行转换等过滤器生效）判断本机是否相对 `HEAD` 改过：
  - 本机没改（本机不是 git 仓库时按文件内容算对象名），且这份内容在远端该路径的历史里出现过：本机是旧版本，**从远端更新**；远端已删除的**删除本机文件**（进回收目录），不再复活。
  - 本机改过、远端仍是本机 `HEAD` 的版本：只有本机改了，**保留本机版本、进「待推回」**。
  - 本机改过、远端也不是 `HEAD` 版本：两端都改了，以 `HEAD` 版本为基准写入基准库，交给常规对账先**三方自动合并**，合并不了才进冲突（远端删除、本机改动的记为「修改 / 删除」冲突）。
  - 判断不了的照双向合并：只在远端的拉取，只在本机的进「待推回」，内容不同的进冲突。本机删掉、远端没动的已跟踪文件从远端恢复——**首次对齐从不改动远端**，本机的改动都留给主人确认后推回。
- **落地**：判定写成状态库的基准记录（未知的一端记为「已变化」），再跑一轮常规对账（不触发熔断），拉取、删除、合并与冲突都走既有路径，回收目录、信任门照常生效。
- **本机 git 跟随**：本机是 git 仓库且其 `HEAD` 是远端 `HEAD` 的祖先（本机落后）时，对齐后经 `git bundle` 只取入缺的提交，再按 `H-D21` 的规则让本机分支快进、`HEAD` 跟过去（暂存区换到该提交、保留主人暂存的内容，工作区不动）；本机领先或两端分叉时不跟随，预检提示「本机 git 有远端没有的提交」，建议先把本机提交推到远端。对齐前本机检出的提交记为信任门的可信来源（§6.8）。
- **预检**：`SyncPreflight.gitAlign` 给出从远端更新、删除、保留、两端都改了、已一致的数量与每类至多 6 个样本，以及是否跟随、本机是否领先；开启时按当时的两端重新判定。
- **同步记录**（`sync/record.rs`）：删除绑定时把状态库里每个文件最后一次两端一致时的摘要留存到 `<data>/harness/syncRecords/`（按「主机 + 远端目录 + 本机目录」，保留 30 天，同一对目录只留最新一份）。重建同一对目录时先按记录判定、记录说明不了的再按 git：本机文件仍是记录里的内容（本机没改过）→ 从远端更新或随远端删除；远端仍是记录里的内容、本机改过 → 保留本机、进「待推回」；两端都变了 → 冲突。这样旧绑定当年同步过来的远端未提交草稿（远端历史里没有）也能认作旧版本。有记录时远端不是 git 工作树、或本机是另一个仓库也能对齐（不做 git 跟随）。预检给出按记录判断的数量与记录时间（`byRecord`、`recordAt`），远端不是 git 时对话框标题为「按上次同步记录对齐」；新绑定首次对齐用过即删除记录。删除绑定时一并清掉远端 `find -newer` 回退用的标记文件。

## 7. 前端 `@coda/harness` 界面交互与 `HarnessHost` 契约演进

### 7.1 页面布局与交互流

整体视觉遵循 [`docs/designSystem.md`](./designSystem.md) 的密集开发者风格（`data-density="dense"`），在 [`packages/harness/src/harnessPage.vue`](../packages/harness/src/harnessPage.vue) 现有结构上扩展：

1. **首页空态**：`[打开项目文件夹]` 旁并列 **`[连接远程 VPS]`**；最近工程列表中镜像工程带 `☁ <hostAlias>`。
2. **顶栏**：`projectSelect` 统一呈现本地工程与镜像工程；会话顶栏左侧的镜像标签只留云图标与同步状态点（主机、远端路径与同步状态在悬停提示里），紧挨着是当前会话的后台服务胶囊「▶ N 个进程」，点开列出服务并可打开本机地址、查看输出、停止（§8.5）；最右是右栏两个面的开关 **「远程终端（VPS）」·「检视」**（远程开关带在线连接数与同步状态点，点亮着的那个收起右栏，设计规范 D70）；当前工作区绑定的 VPS 未连接时显示 `[连接主机]` 胶囊。
3. **右侧统一可调宽侧边栏**（替代单一 `harnessMemorySide`，支持拖拽调宽与半屏/全屏）：
   - 右栏分检视面（文件 / 变更 / 记忆）与远程面，各用各的顶栏；远程面顶栏一行：**`终端` · `文件`** 视图切换、主机选择、延迟、端口转发、「⋯」与面板动作；
   - **终端视图**：主机选择器的连接状态点在选择框内（编辑主机在下拉选项行尾的齿轮里，编辑别的主机不切换当前选择），已连接时旁边显示延迟，添加、导入主机、「外部 Agent 授权…」与断开连接收在「⋯」里；单独一行的会话横条（一行放不下时鼠标竖向滚轮左右滚动横条，拖动标签途中也可滚；已打开的终端标签在前，可左右拖动排序，按主机记在本机，tmux 终端按会话名记、重新接入后归位；终端在不同工作树时标签带分支，不在状态条同步的地方时虚线圈出、点击后状态条与工作树跟过去，左侧只在终端所在的绑定有联调会话时跳到该会话；远端后台受管会话以「程序 · 目录」弱化标签排在后，点击即 attach；最右侧 `+` 只新建 Claude Code / Codex / Shell）；贴底的关联状态条最左侧是「工作树 ▾」分支下拉（远端是 git 仓库时出现，列出分支、位置与「当前 / 主工作树 / 新 / 已锁定 / 目录已删除」标记，点选一行即「让当前工程改为同步它」，先说明影响再确认；行尾「开成新工程 / 切到工程」；行上标出有几个终端在该工作树；远端新建工作树、正在看的终端在别的工作树时各有提醒卡），其后是状态点、同步关系与需要处理的计数，右侧只有「同步并在本地构建」、停止 / 恢复同步与「⋯ 更多」三个图标按钮（§3.3 第 4 项）；状态条上方的提醒（出错、暂停、构建、同步结果、新工作树、远端改动与待推回等）每条一块，固定两行（图标 + 单行标题 + 右上角 ×，第二行简短补充与按钮），宽度随内容、横排换行，长文字省略、完整说明在悬停提示里；每个终端 Tab 显示控制权（「我控制」/「Harness 接管中」）；主画布为 `xterm.js` 终端，支持拖入文件或粘贴图片（§5.7）、选中文字右键「发到 Harness 对话」，出现 `localhost:<port>` 时浮现转发提议气泡，面板顶栏「端口转发」弹层发现远端监听端口、手动添加并管理按工程记住的转发（§4.1 第 4 项）；Harness 接管中时终端加醒目边框，顶部显示「Harness 接管中 · <目标> · [收回]」（§5.5）。
   - **文件视图**：SFTP 目录树、面包屑、拖进上传与拖出到本机（§6.9）、右键「同步此目录到本地工作区」「排除/强制同步」。
4. **弹窗引导流**：
   - **新增/编辑主机**：别名、地址、端口、用户名、认证方式（ssh-agent / 本机密钥路径 / 导入私钥 / 密码）、可选跳板机与默认目录（主机已连接时可点「浏览…」从远端目录树选择），以及「从 `~/.ssh/config` 导入」；凭据直交本机 Rust 写入钥匙串，再次打开只显示「已保存在系统钥匙串（点击替换）」。
   - **从 `~/.ssh/config` 导入与更新**：还没有任何主机时（首次打开），远程面板的空态直接内嵌本机配置的主机列表（配置里没有主机时退回「添加主机」空态，首页「连接远程 VPS」也随之改为先展示该列表）；之后经面板顶栏「⋯」里的导入打开同一列表的对话框。列表带「全选 / 取消全选」，新主机默认勾选，「可更新」的已有主机逐项展示差异、默认不勾，未成功的条目逐条展示原因，暂不支持的配置汇总在默认收起的提示里，不挤占主机列表。
   - **首次连接指纹确认**：展示公钥算法与 SHA-256 指纹（与本机 `known_hosts` 一致时标明）；指纹变更红色告警并阻断。经跳板连接时，途经的各跳与目标在同一次连接里依次弹出确认（跳板的确认框写明「正在经跳板连接 <目标>」），全部确认后自动连上目标。
   - **tmux 持久会话确认**：按 §4.4 展示受管参数或安装命令。
   - **开启同步**：本机目录（限当前工程内：工程名前缀 + 工程内相对路径，或「浏览…」工程目录树选择 / 新建；未打开工程时提示先打开；与已有绑定互相包含时提示并禁止）、远端目录（手输或「浏览…」远端目录树，可新建文件夹）、过滤模式与初始化方向；对话框末尾说明开启后只检测、手动同步（§6.2）。
   - **借用 / 接管 / 开新会话授权卡**（在左侧对话中）、**待审 diff 卡**、**熔断提醒卡**、**冲突处理面板**、**远端助手确认**（H2b）。

### 7.2 `HarnessHost` 契约演进（`harnessHostVersion`：`2 → 3 → 4 → 5 → 6`）

- 严守模块隔离红线：`packages/harness` 不导入 `apps/*`，不绕过宿主契约。
- `@coda/contracts/desktop` 的 `harnessHostVersion` 由 `2` 升至 `3`（同步 `crates/codaHarness/src/lib.rs` 中 `harnessSpec.expectedHostVersion = 3` 与 `apps/desktop/web/src/lib/harness.ts`）。现有 `HarnessHost` 没有请求与流能力，v3 一次加入通用 `remote` 桥：
  - `request(method, path, body?, signal?)`：经宿主授权请求本机路由；
  - `stream(path, onEvent, signal)`：`fetch` 流读取事件流（带宿主请求头）；
  - `revealInFileManager(path)`、`openExternal(url)`（只允许 `http(s)`）；
  - `onFileDrop(handler)`：转发桌面外壳的系统拖放事件（本机路径与落点坐标）；
  - `startFileDrag(paths)`：对本机拖拽缓存中的文件发起系统原生拖拽。
- v4 在 `components` 中加入设计规范 §15.2 的自有原语 `checkBox`（导入列表、持久化确认与同步设置等 Harness 内全部勾选框统一使用，不再用原生勾选框），同步 `harnessSpec.expectedHostVersion = 4`。
- v5 融合三栏编程工作台（新增 `useWorkspaceFiles`、`isMediaFile`、`pendingDirectory`、`leaseClientId`、`narrowScreen`、`confirmDialog`、`dropdownMenu`、`dropdownItem`、`popoverPanel`、`textInput` 与 `AgentHandle` 会话控制方法），同步 `harnessSpec.expectedHostVersion = 5`。
- v6 随外部 ACP 内核接入新增 `acp` 桥（[`harnessAcpDesign.md`](./harnessAcpDesign.md) §6.3），同步 `harnessSpec.expectedHostVersion = 6`。

  H1b 至 H3 与远程工具包只新增路由与可选宿主成员（如 `AgentHandle.send`、`markdownView`、`remote.writeClipboard`、会话后台服务桥 `services`），不改契约版本。
- 前端依赖：`@xterm/xterm`、`@xterm/addon-fit`、`@xterm/addon-unicode11`、`@xterm/addon-webgl`（不可用时回退默认渲染）、`@xterm/addon-search`（§4.5 查找）；不引入 `addon-clipboard`（OSC 52 按 §4.5 自管）。仅桌面构建与按需模块包引入；线上 Web（`--mode web`）继续映射到 `harnessUnavailable.ts`。

---

## 8. 原生工具契约、路由清单与宿主登记（`H-D12`）

### 8.1 暴露与门控

- **折叠组**：在 `packages/bot` 的 `botToolGroups` 登记 `"harnessRemote"`，默认只占一行组摘要，模型以 `loadTools({ groups: ["harnessRemote"] })` 展开；回合内工具列表稳定，不随连接状态增减。
- **展开条件**：回合来自本机桌面主人（`RequestSource::Local`，Harness 页或 Coda 对话），且 Harness 模块已安装启用；接力、配对设备、例行任务、群聊协作与连接器回合不展开（在 `toolsForSender()` 之外另加来源判定）。
- **对外 MCP**：全局 MCP 令牌的会话不暴露（`AGENTS.md`「工具化与 MCP」登记的例外）。2026-12-06 起经作用域授权开放（[`harnessRemoteToolkitDesign.md`](./harnessRemoteToolkitDesign.md)）：agy 会话由 Coda 随会话签发授权并经 ACP `mcpServers` 注入；其他 MCP 客户端由主人在远程面板「⋯ → 外部 Agent 授权」签发 `coda_hrt_` 令牌，限定工具子集、主机范围与本机工程目录。外部来源需要主人授权的调用只在 Harness 页面弹卡（外部授权收件箱），接管随外部会话结束交还，发往远端的文字做密钥特征扫描、本机路径限授权目录；外部 Agent 自己的本机工具不归 Coda 审查，签发时由主人确认这一剩余风险。
- **执行域标注**：工具卡片与授权卡统一标注「本机」或「远端 `<hostAlias>`」。
- **回合污点护栏与外传闸门**：默认开启（§9）。

### 8.2 `harnessRemote` 原生工具

| 工具名 | 职责 | 关键入参 / 输出 | `reviewToolCall()` 分级 |
| --- | --- | --- | --- |
| `vpsListSessions` | 列出已连接主机、终端 Tab（`terminalId`、标题、适配器与状态、尺寸、控制权）与镜像绑定（不含凭据） | 无敏感入参 | 只读（自动放行） |
| `vpsTerminalOpen` | 在指定主机开新终端会话 | `hostId`、`adapter: "claudeCode" \| "codex" \| "agy" \| "generic"`、`cwd?`、`persistence?: "tmux" \| "plain"`、`title?`；返回 `terminalId`，本回合内处于「Harness 接管中」 | **每次弹授权卡** |
| `vpsTerminalTakeover` | 申请接管或主动交还 | `terminalId`、`goal`（申请时展示在授权卡与侧边栏）、`release?: true`；返回控制权状态 | 申请**每次弹授权卡**；交还自动放行 |
| `vpsTerminalSnapshot` | 读取终端画面 | `terminalId`、`view?: "screen" \| "history"`、`historyLines?`（上限 200）、`sinceFrameSeq?`（只返回变化行）；返回文本画面、光标、`cols×rows`、`frameSeq`、适配器状态与控制权 | 只读（自动放行）；污点源 |
| `vpsTerminalSend` | 经原生 TUI 发送消息、文件、斜杠命令、原始文字或语义按键 | `terminalId`、`actions: Array<{ message?, files?, command?, text?, key?, repeat?, queue? }>`；返回 `applied`、`frameSeq`、`transcriptOffset`、适配器状态；错误码 `CONTROL_RECLAIMED`、`PROMPT_NOT_EMPTY`、`MESSAGE_NOT_SHOWN`、`MESSAGE_MANGLED` | 本回合持有接管时自动放行；「我控制」时为借用，**每次弹授权卡**（自动模式不免卡，可选「本轮都允许」）；`trust` / `signIn` / `permission` 对话框上的确认类按键**一律主人授权卡**（§5.6）；内容受外传闸门约束 |
| `vpsTerminalWait` | 零轮询等待状态或画面 | `terminalId`、`waitFor: "idle" \| "awaitingHuman" \| "text" \| "change"`、`matchPattern?`、`timeoutMs?`（默认 60000，上限 300000），响应 `CancellationToken`；返回触发原因（含 `controlReclaimed`）、适配器状态、会话记录新增摘要、屏幕尾部，超时附 `waitingOn`（远端子进程与运行时长） | 只读等待（自动放行）；污点源 |
| `vpsAgentTranscript` | 增量读取原生 TUI 会话自身的会话记录 | `terminalId`、`sinceOffset?`、`limit?`；返回规范化条目（角色、文字、工具调用摘要）与 `nextOffset`，截断并脱敏 | 只读（自动放行）；污点源 |
| `vpsExec` | 经同一连接非交互执行命令（探测环境、查远端 `git status` 等），不干扰 TUI | `hostId`、`command`、`cwd?`、`timeoutMs?`；返回脱敏截断的 `stdout`、`stderr` 与 `exitCode` | 远端命令执行（同 `shell` 分级，消费一次性 `ApprovedCall`）；命令内容受外传闸门约束；输出为污点源 |
| `vpsSyncStatus` | 查询绑定状态、待同步的远端改动（`counts.incoming`）与新提交数、待推回、熔断、冲突与待审清单 | `bindingId?` / `directory?` | 只读（自动放行） |
| `vpsSyncHandoff` | 手动同步（同步屏障）：`to: "local"` 把远端改动同步到本机并核对一致，`to: "remote"`（缺省）再推回本机待推回改动 | `bindingId?` / `directory?`、`to?: "local" \| "remote"`、`timeoutMs?`（下限 1000ms）；存在未决冲突时返回冲突清单而不覆写；工具路径推回在屏障内核对主人批准清单，不符返回 `SYNC_PENDING_CHANGED` | `to: "local"` 按工作区写入过审；`to: "remote"` 经屏障核对完整批准清单并每次弹卡（最多重弹一次），内容受外传闸门约束 |
| `vpsWorktreeOpen` | 在来源绑定的远端仓库新建工作树（或打开已有的远端工作树），并在本机主克隆旁建立同名工作树工程与新的同步绑定（§3.4） | `bindingId?` / `directory?`（来源绑定，二选一）、`branch?` / `path?`（二选一）、`base?`；返回新 `bindingId`、`localDirectory`、`remotePath` 与本机检出情况；对话留在原工程，可用 `vpsTerminalOpen` 以 `remotePath` 为 `cwd` 在新分支上工作 | **每次弹授权卡**（说明两端将新建什么）；打开已有远端工作树（`path`）时结果里的分支名取自远端，该次结果计为污点源 |
| `vpsWorktreeArchive` | 归档工作树工程：停止同步、本机未同步文件与会话并入主工程、删除本机工作树；`scope: "both"` 时远端工作树一并删除（分支与提交两端保留） | `bindingId?` / `directory?`、`scope: "local" \| "both"`、`stashRemote?`；不能归档本对话所在的工程（`ARCHIVE_SELF`）；完成后广播 `sync.worktreeArchived`（`source: "tool"`），界面据此把它移出左侧工程列表 | **每次弹授权卡** |
| `vpsHostConnect` | 连接或断开已保存的主机 | `hostId`、`action: "connect" \| "disconnect"`；指纹未信任或需要录入凭据时返回 `NEEDS_OWNER`（只由主人在侧边栏处理） | 连接自动放行；断开**每次弹授权卡** |
| `vpsFilesList` / `vpsFileRead` | 列远端目录 / 预览远端文件（文本截断、图片直接返回图像） | `hostId`、`path?`、`showHidden?` / `hostId`、`path` | 只读（自动放行）；污点源 |
| `vpsFilesTransfer` | 本机与远端之间上传、下载文件或文件夹 | `hostId`、`direction: "upload" \| "download"`、`localPaths` + `remoteDir` / `remotePaths` + `localDir`、`overwrite?` | **每次弹授权卡**（列出文件与目的地）；下载结果为条件污点源 |
| `vpsFilesMkdir` / `vpsFilesDelete` | 远端新建文件夹 / 删除文件或文件夹（根目录、家目录及其上级拒绝） | `hostId`、`path` / `hostId`、`paths`（≤ 50） | 新建自动放行；删除**每次弹授权卡** |
| `vpsPortsList` / `vpsPortForward` | 发现远端监听端口与本机现有转发 / 开关本机回环端口转发（不替主人打开浏览器） | `hostId` / `hostId`、`action: "open" \| "close"`、`remotePort?`、`remoteHost?`、`localPort?`、`forwardId?` | 查看只读（污点源）；开关**每次弹授权卡** |
| `vpsGitReview` | 只读审阅远端仓库：状态或单个文件差异 | `hostId`、`path`、`file?`、`origPath?`、`staged?`、`untracked?` | 只读（自动放行）；污点源 |
| `vpsSyncDetail` | 同步面板明细：冲突、待推回与待审、回收批次、工作树列表、单文件两端差异 | `bindingId?` / `directory?`、`view`、`relPath?`、`source?`；列表最多 50 项 | 只读（自动放行）；污点源 |
| `vpsSyncControl` | 停止 / 恢复同步检测（停止后重启、重连仍保持停止）、拉取或推送提交历史、切换同步的工作树 | `bindingId?` / `directory?`、`action`、`path?` | 停止与恢复自动放行；提交历史与切换工作树**每次弹授权卡** |
| `vpsSyncResolve` | 处理冲突（保留本机 / 采用远端 / 已手动合并）、从回收目录恢复、答复熔断与分支切换暂停 | `bindingId?` / `directory?`、`action`、`relPath?`、`batchId?`、`pauseAction?`、`rules?` | **每次弹授权卡**（附两端差异摘要）；批准信任门待审改动不做成工具 |

`vpsWorktreeArchive` 起的 13 个工具与执行器抽象 `RemoteCaller`、只给真人的操作清单见 [`harnessRemoteToolkitDesign.md`](./harnessRemoteToolkitDesign.md) §2–§3。

### 8.3 原生路由分区（`/api/harness/remote/*`）

全部路由挂在 `/api/harness/remote/*` 下，使用 `{ code, data, message }` 信封。**守卫**：先过 `devicePolicy`（`/api/harness/remote` 已列入 `relayLocalOnly` 与 `pairedLocalOnly`），再过新增的严格本机守卫（要求 `RequestSource::Local` 且 `appPage && desktop && localClient && localOwner`，GET 与事件流同样适用）；不复用对非本机来源放行的 `localClient`。

- **主机与凭据**：
  - `GET/POST /api/harness/remote/hosts`、`PATCH/DELETE /api/harness/remote/hosts/:hostId`、`POST /api/harness/remote/hosts/import`（`~/.ssh/config` 导入预览与确认）
  - `POST .../hosts/:hostId/connect`（首次返回 `HOST_KEY_UNTRUSTED`，确认后携带指纹重连）、`POST .../hosts/:hostId/disconnect`、`GET .../hosts/:hostId/probe`、`GET .../hosts/:hostId/usage`（中栏顶栏查看远程终端账号额度）、`DELETE .../hosts/:hostId/sessions/:name`（结束受管会话：本机已接入时按该终端 `kill` 关闭，否则直接在远端结束，会话已不存在视为成功）
  - `GET/DELETE .../hosts/:hostId/footprint`（远端痕迹占用与清理）、`GET/POST .../hosts/:hostId/helper`（远端助手的主机级同意，§6.10）
- **事件流**：`GET /api/harness/remote/events`、`POST /api/harness/remote/events/:streamId/subscribe`
- **终端**：
  - `GET/POST /api/harness/remote/terminals`（`launch: "shell" | "claudeCode" | "codex" | "agy"`、`persistence: "tmux" | "plain"`、`attachSession?`，续接与启动参数 `resumeSession?`、`model?`、`effort?` 见 [`harnessTermViewDesign.md`](./harnessTermViewDesign.md)）、`DELETE .../terminals/:terminalId`（`mode: "detach" | "kill"`）
  - `POST .../terminals/:terminalId/{input,resize,reclaim,files}`（`reclaim` 真人收回控制权，`files` 上传文件并粘贴路径，`keep: true` 放入终端当前目录）、`GET .../terminals/:terminalId/history`
- **SFTP 与端口转发**：`POST .../hosts/:hostId/files/{list,preview,stat,upload,download,stage,cancel,mkdir,delete}`（路径一律放在 JSON 正文里；`stage` 下载到本机拖拽缓存供拖出，`cancel` 取消传输（§6.9），`stat` 批量查询路径类型供终端文件路径链接，§4.5）、`POST .../stages/drag`（经桌面外壳发起原生拖拽，拖拽结束才返回）、`DELETE .../stages/:stageId`；`GET/POST .../hosts/:hostId/forwards`（仅 `-L` 本机回环）、`DELETE .../forwards/:forwardId`、`GET .../hosts/:hostId/ports`（只读发现远端监听端口）
- **远端 Git 审阅**：`POST .../hosts/:hostId/git/{status,diff}`（只读，H3）
- **镜像同步**：`GET/POST .../sync/bindings`、`POST .../sync/preflight`、`GET/PATCH/DELETE .../sync/bindings/:bindingId`、`POST .../sync/bindings/:bindingId/{pause,resume,handoff,resolvePause,resolveConflict,approveReview,restore,diff,conflictOrigins}`、`GET .../sync/bindings/:bindingId/{conflicts,trash,pending}`、`POST .../sync/bindings/:bindingId/historyPull`（`git bundle` 回流）、`GET .../sync/bindings/:bindingId/worktrees` 与 `POST .../sync/bindings/:bindingId/{switchWorktree,dismissWorktrees}`（工作树跟随，§6.1）、`POST .../sync/bindings/:bindingId/{worktreeProject,archive}`（工作树工程的新建与归档，§3.4）
- **远程工具包**：`GET .../toolkit/approvals`、`POST .../toolkit/approvals/:approvalId`（外部授权收件箱）、`GET/POST .../toolkit/grants`、`DELETE .../toolkit/grants/:grantId`（对外 MCP 授权管理），见 [`harnessRemoteToolkitDesign.md`](./harnessRemoteToolkitDesign.md) §4、§5
- **远程联调与自检（12 条，已登记 `frontendApi.json`）**：`GET .../hosts/:hostId/selfCheck` 及 11 条 `/link*` 路由（含 `L-D13` 的 `GET/POST .../link/config`），见 [`harnessRemoteLinkDesign.md`](./harnessRemoteLinkDesign.md)
- **远程终端会话视图（11 条，已登记 `frontendApi.json`）**：`GET .../terminals/:id/conversation{,/item,/subagent}`、`POST .../terminals/:id/compose`、`GET/POST .../cc/sessions`、`PATCH/DELETE .../cc/sessions/:id`、`GET .../cc/sessions/:id/conversation`、`POST .../cc/attach`、`POST .../hosts/:id/cc/history`，见 [`harnessTermViewDesign.md`](./harnessTermViewDesign.md)；另有按工作区批量扫描历史的 `POST .../hosts/:id/cc/history/batch`（已登记清单）

合计 93 条路由（以 `routes/harnessRemote/mod.rs` 的 `Op::lookup` 为准），全部已登记 `packages/contracts/frontendApi.json`。

### 8.4 实施阶段宿主登记清单（对齐白皮书 §2.5、§3.4、§6.1）

| 登记位置 | 要求 | 说明 |
| --- | --- | --- |
| `crates/codaHarness` 与 `crates/codaRuntime/src/routes/harnessRemote/` | **必须** | 仅在 `harness` feature 启用时编译与挂载；路由匹配先经 `isHarnessRoutePath` 判定，非 Harness 独立 App 零残留 |
| `crates/codaRuntime/src/routes/guard.rs` | **必须** | `relayLocalOnly` 与 `pairedLocalOnly` 加入 `/api/harness/remote`；新增严格本机守卫 |
| `crates/codaRuntime/src/routes/mod.rs` 与 `packages/contracts/frontendApi.json` | **必须** | 全部路由纳入 `Route::lookup` 与 C4 清单并通过 `validate:inventory` |
| `crates/codaRuntime/src/builtinTools/` 与 `registry/tools.rs` | **必须** | 注册 24 个工具规格与执行器（按终端、文件与同步分模块，经 `RemoteCaller` 分派），消费一次性 `ApprovedCall` 并响应 `CancellationToken` |
| `packages/bot/src/index.ts`（`reviewToolCall`、`builtinToolPlugins`、`botToolGroups`） | **必须** | 登记 24 个工具分级（`vpsTools`）、折叠组 `"harnessRemote"`、借用 / 接管 / 开新会话授权卡、对话框代批强制授权、回合污点护栏与外传闸门，重编 `crates/codaPluginHost` 内嵌策略 |
| `apps/desktop/web/src/components/bot/botToolLabels.ts` | **必须** | 24 个工具的 `[动词, 宾语]` 进度标签 |
| `packages/contracts/src/desktop.ts`、`crates/codaHarness/src/lib.rs`、`apps/desktop/web/src/lib/harness.ts` | **必须** | `harnessHostVersion` 由 `2` 升至 `3`，落地 `remote` 通用桥（之后演进到 6，§7.2） |
| `crates/codaCore/src/lease.rs` | **必须（H2a）** | 跨 App 同步绑定锁 |
| `apps/desktop/shell` | **必须** | 经 `drag` crate 实现 `Shell::startFileDrag`（`src/fileDrag.rs`），并把系统拖放事件经宿主转发给 `@coda/harness`（平台差异收在外壳） |
| 根 `Cargo.toml` / `crates/codaHarness/Cargo.toml` | **必须** | `russh` 关闭默认 feature 并显式启用 `ring` 与算法 feature（按实施时版本 feature 表核对），`cargo tree -i aws-lc-sys` 为空 |


### 8.5 本机终端与会话后台服务

Harness 对话（codacli 内核）在本机工程目录里运行命令，并能把开发服务器、文件监视、测试页服务等长驻进程留在后台，挂在发起它的会话上跨回合运行。agy（外部 ACP 内核）自己起的后台命令不在此列。

- **开放条件**：Harness 页面发来的 Work 回合在正文里带 `harness: true`，它只用来区分页面；是否开放由宿主按来源判定（`Profile::hasHarnessShell`）：`RequestSource::Local` 的本机主人回合、非受限、非子任务（`subAgent` 的子回合不给）、非只聊天。配对设备、账号接力与 Work 画布会话都不开放。工作目录为当前工程目录。远程联调的来信回合（[`harnessRemoteLinkDesign.md`](./harnessRemoteLinkDesign.md) §9.2）同样开放，但从第一步起带污点，本机 shell 一律弹卡。
- **工具**：
  - `bash`（`ShellMode::Work`）：限时规则与 Coda 对话相同，即整条命令最长 600 秒、连续 120 秒无输出即停、输出只留末尾 16000 字。
  - `bash` 带 `background: true` 时改为启动后台服务。命令本身即服务，不加 `&` / `nohup`。启动后最多等 3 秒收集首屏输出，识别到本机地址后再等 0.3 秒即返回服务编号、PID、首屏输出与本机地址；启动阶段就退出的命令返回退出码，不留在列表里。
  - `bashOutput`：带 `id` 时返回自上次读取以来的新输出；不带时列出本会话全部服务。
  - `bashStop`：停止服务并移出列表，已退出的服务同样移除。
  - 三个工具都只在 Harness 回合里开放，属会话内控制原语，不经对外 MCP 暴露。
- **审查**：
  - 后台启动与普通命令同一条 `bash` 审查链：`reviewToolCall()` 命令分级、删除确认、回合污点护栏与信任门（`syncGate`）。
  - `bashOutput` 与 `bashStop` 只读或停止本会话自己起的服务，任何模式直接放行，污点下也放行。
  - `bashOutput` 的结果记入本机内容指纹，受外传闸门约束。
- **生命周期**：
  - 进程组一直由宿主持有：Unix 守护群长忽略 SIGTERM，宿主退出或被杀时整组 SIGKILL；Windows Job 随句柄关闭结束。
  - 每会话同时运行上限 5 个，全机 20 个。
  - 主进程退出即结束组内剩余后代，标为「已退出」保留在列表，由主人或 `bashStop` 移除。
  - 停止时先向整组发 SIGTERM，3 秒内主进程未退出则强制结束整组（Windows 直接终止 Job）。
  - 会话文件被删除（删除会话）后约 2 秒内停止，会话归档时立即停止，退出 Coda 时随宿主结束。
  - 切换会话、切换工程与回合结束都不停止。
  - 服务只在内存登记，宿主重启后不按旧记录恢复。
- **输出与地址**：
  - 每个服务保留最后 512 KiB，去掉终端控制序列，回车按覆盖当前行处理。
  - 地址只认回环地址（`localhost`、`127.0.0.0/8`、`[::1]`），`0.0.0.0` 与 `[::]` 换成 `localhost`，带账号密码的不认，每个服务最多 5 个。
- **路由**：
  - `GET /api/agent/services`、`GET /api/agent/services/output`、`POST /api/agent/services/stop` 走工作台历史管理面，按目录、会话文件与租约核验；`GET /api/agent/services/sessions` 只带目录，返回该工程内挂着运行中服务的会话文件名。
  - 另要求 `RequestSource::Local` 且为本机主人页面。
  - `/api/agent/services` 列入 `relayLocalOnly` 与 `pairedLocalOnly`。
- **界面**：
  - 会话顶栏的服务胶囊（`packages/harness/src/sessionServices.vue`）有运行中的服务时常驻显示，点开列出命令、目录、运行时长或退出码与本机地址，可打开地址（经 `remote.openExternal`）、查看输出、停止或移除。
  - 回合进行中或有服务运行时每 3 秒刷新，否则 15 秒；对话中后台启动的 `bash` 卡片标「后台运行」。
  - 左栏会话行挂着运行中服务时，时间位置换成光标闪烁的终端标志（优先于回合进行中的转圈）；左栏按工程经 `services/sessions` 轮询，回合进行中 3 秒一次，否则 10 秒，回合开始或结束时立即重取。
  - 宿主经可选的 `services` 桥接入，不提供时不显示。

---

## 9. 单向隔离安全架构与红线清单（`H-D10`）

隔离目标：**允许本地 Coda Harness 同时操作本机与远端，但远端 VPS 及其中任何进程 / CLI Agent 都不能读取、探测或控制本机，主人开启的远程联调除外**（[`harnessRemoteLinkDesign.md`](./harnessRemoteLinkDesign.md)）；同步内容与远端输出一律视为不可信输入。

| 威胁向量 | 潜在攻击场景 | 防御措施 |
| --- | --- | --- |
| **1. SSH 反向通道与密钥窃取** | 远端盗用本机 SSH Agent，或借 `-R` 访问本机回环网关、对外 MCP、本机模型服务 | 不实现 `-A` / `-R` / X11，并对服务端发起的 `forwarded-tcpip`、`x11`、`auth-agent@openssh.com` 及未知通道显式拒绝；ssh-agent 只用于本机认证；仅 `127.0.0.1` 正向 `-L`；凭据只在钥匙串，明文不出 Rust |
| **2. 中间人劫持** | 假冒 VPS 窃取口令或篡改源码 | 强制校验 `knownHosts.json`；首次连接人工核对（可参考本机 `known_hosts`）；指纹变更硬阻断，只能由主人显式移除旧指纹后重新确认 |
| **3. 终端转义与粘贴注入** | 伪造 OSC 52 读写剪贴板；借 OSC 8 或回读类查询触发本机协议或伪造输入；粘贴内容嵌入 `\x1b[201~` 提前结束粘贴 | OSC 52 读永久禁用、写默认禁用（开启后逐次确认）：只有用户刚在该终端拖动或双击、远端程序开着鼠标上报时，松开后 2 秒内的第一次写入才处理，内容能在当前屏幕上找到才直接写入，否则列在提示条等用户点「复制」；链接都要 Ctrl / ⌘ 点击，只有 `http(s)` 交给浏览器，`file://` 与编辑器链接只在应用内只读查看远端文件，其他协议忽略；远端程序经 `BROWSER` 发来的打开请求（OSC 7766，tmux 里经 `allow-passthrough` 直通）只认 `http(s)`，只有用户 3 秒内点过该终端才直接打开、一次只放行一个，否则列在提示条等用户确认；只有 `PtyHub` 回答光标位置与设备属性查询，不回答标题回报等回读查询；发送前按 §5.4 清洗控制字符 |
| **4. 同步目录逃逸与 Git 投毒** | 远端写入指向本机 `~/.ssh` 的符号链接，或篡改 `.git/hooks`、`.git/config` 使本机 git 执行命令 | `.git/` 永不同步；拒绝越界符号链接、硬链接与设备文件；首次镜像逐条目校验；本机写入一律经 `WriteQueue` 原子落盘与跨平台文件名校验 |
| **5. 跨设备 / 接力越权** | 配对设备、局域网访客或接力会话调用本机已连的 VPS，或借 Harness 回合在本机跑命令 | 本机终端与会话后台服务只在本机主人的顶层 Harness 回合开放（§8.5），`/api/agent/services` 同样列入两份清单；`/api/harness/remote` 列入 `relayLocalOnly` 与 `pairedLocalOnly`，路由（含 GET 与事件流）过严格本机守卫；工具组不在非本机回合展开；对外 `/mcp` 只认本机签发的作用域授权（`/mcp` 同样列入 `relayLocalOnly` / `pairedLocalOnly` 且要求回环 `Host`），全局令牌看不到 `vps*` |
| **6. 经远端输出的提示词注入** | 远端终端输出、会话记录或命令输出隐藏指令，诱导拥有本机工具的本地 Harness 执行危险命令或外传文件 | **回合污点护栏默认开启**：回合内一旦读取 `vpsTerminalSnapshot`、`vpsTerminalWait` 画面、`vpsAgentTranscript`、`vpsExec` 输出或镜像工作区中「待审」的文件，本回合后续的本机高危操作（本机 shell、工作区外读写、对外发送或上传）即使在自动模式也必须弹授权卡；完全访问模式下主人自己发起的回合不再逐次弹卡（主人已选择不确认，2026-12-07 起），远程联调来信回合（`InitialTurnGuard::remoteOrigin`）仍逐次弹卡，外传闸门与信任门不受权限模式影响；工具卡片区分「本机」与「远端」执行域 |
| **7. 同步内容在本机被执行** | 远端改 `package.json` 的 `postinstall`、`build.rs`、`.cargo/config*`、`.vscode/tasks.json` 等，本机构建或打开即执行 | §6.8 信任门：命中可执行配置清单的远端改动进入待审，本地 Harness 在该工作区运行 shell、构建或安装类命令前弹 diff 确认卡 |
| **8. 指令文件注入** | 远端 Agent 改写 `AGENTS.md`、`CLAUDE.md` 或 skills，本地 Harness 以本机权限读取 | §6.8：指令文件清单命中即待审，本地 Harness 加载前经主人确认 |
| **9. 本地 Agent 代批远端授权** | 本地 Harness 在远端 Claude Code / Codex 的权限菜单上直接确认，绕过远端的人工授权 | §5.6：`trust`、`signIn`、`permission` 对话框上的确认类按键一律要求主人授权卡，自动模式与「本轮都允许」不放行 |
| **10. 借刀外传本机数据** | 远端输出诱导本地 Harness 读取本机文件（如 `~/.ssh`、其他项目），再粘贴进远端终端，或经远端命令、推回发往远端 | **外传闸门**（默认开启）：`vpsTerminalSend`、`vpsExec`、文件上传与推回的内容若包含本回合从镜像目录以外读到的本机内容（按片段比对），一律弹主人授权卡并标出疑似来源文件，接管模式与「本轮都允许」均不豁免 |
| **11. 远程联调（主人开启）** | 远端借联调读本机机密、写入后在本机执行、借命令卡藏指令、刷卡刷来信、经来信注入主会话或借回复外传 | 默认关闭，主人按同步绑定开启并勾选风险说明；通道由本机经助手发起，不实现 `-R`；读写只限该绑定的本机工作区，排除 `.git/`、硬排除、密钥类文件与追加排除，读出内容过密钥扫描；本机命令默认每条弹主人卡（只在 Coda 桌面，主人不在即拒绝），主人可按绑定改为智能允许或有时限的完全访问，硬性禁止、删除目标不确定、待审项与隐藏字符任何模式都不免，待审项未清不能执行（`L-D13`）；来信回合从第一步起带污点，只能操作同一主机；回复过外传闸门；限额与连续 10 轮暂停。详见 [`harnessRemoteLinkDesign.md`](./harnessRemoteLinkDesign.md) §11 |

**工程纪律红线（对齐 `AGENTS.md` 与白皮书 §6.3）**：

- **不新增测试模块**：严禁新增 `.test.ts`、`.spec.ts`、`check*.ts` 等测试或自检文件，不引入测试框架；验证通过 `bun run typecheck`、`cargo check/clippy --workspace --locked`、`cargo tree -i aws-lc-sys` 与独立 `CODA_DEV_ROOT` 实机运行完成（涉及跨平台依赖与打包时在 Windows x64 与 macOS arm64 双端实测）。防丢数据依靠运行时回收目录、熔断与屏障，而不是测试。
- **多语言边界**：新增文案默认简体中文，未经用户明确要求不翻译或改造多语言模块。
- **公开仓库边界**：代码、注释与文档中严禁写入真实主机别名、IP、本机路径或凭据标识。

---

## 10. 分阶段实施路线与验收标准

### 10.1 分期里程碑

| 阶段 | 核心交付范围 | 开工条件 | 验收标准 |
| --- | --- | --- | --- |
| **H0–H0.3（立项与修订）** | 立项并登记文档索引；按源码对照（§1.3）、愿景对齐与传输性能核对三轮修订，形成 `H-D1`～`H-D20` | 用户确认立项范围 | 2026-12-05 完成（仅文档） |
| **H1a-1（SSH 引擎与终端侧边栏）** | `russh` + `ring` 连接池与自动重连；认证（ssh-agent、密钥文件、导入私钥、密码、keyboard-interactive）；`~/.ssh/config` 导入与 `known_hosts` 参考、指纹确认；普通 PTY 终端；`PtyHub` 唯一应答者、屏幕视图与快照/增量；单条多路事件流与输入单飞队列；`nodelay` 与会话通道配额；路由守卫与清单登记；`HarnessHost` v3 通用桥；侧边栏多 Tab `xterm.js`、空态 `[连接远程 VPS]`、跨工作区保活 | H0.3 完成 | macOS arm64 与 Windows x64 编译通过；`cargo tree -i aws-lc-sys` / `openssl-sys` 为空；实机连 Linux VPS 流畅运行 `claude` / `codex` 真彩色 TUI；同时开 6 个终端输入不卡顿，超过远端会话上限时给出提示而非报错；中文 / emoji 光标对齐；侧边栏卸载期间远端 TUI 的终端查询不阻塞；接力与配对设备对全部 `/api/harness/remote/*`（含 GET 与事件流）返回 `403`；服务端发起的转发、agent、X11 通道被拒；明文凭据不出 Rust<br>**进度**：已合入 `dev` 并默认开放；macOS arm64 与 Windows x64 已能构建运行桌面；待实机验收：真实 VPS 上 `claude` / `codex` TUI 流畅度 |
| **H1a-2（持久会话、转发与文件拖入）** | tmux 持久化（`-f /dev/null`、受管选项、确认弹窗、`capture-pane` 历史、detach / kill）；单跳 `ProxyJump`；`-L` 转发与自动提议；文件与截图拖进终端及三级自动清理；上传并发调优与前台优先；远端痕迹管理；外壳接入系统拖放转发 | H1a-1 完成 | 断网、休眠、切工作区后自动重连并秒恢复 tmux 画面；`Ctrl+B` 等快捷键直达 TUI；用户 `~/.tmux.conf` 未被读取或修改；拖入截图后远端 Claude Code 显示 `[Image #n]`，拖入任意文件后远端得到可用路径；上传 200 MiB 文件期间开始在终端输入，回显在 1 秒内恢复流畅；会话结束（含本机离线时）上传目录被清理，孤儿清扫生效<br>**进度**：已合入 `dev`；待实机验收：真实线路上传期间输入流畅度、systemd `KillUserProcesses` / linger 提示、外壳拖放转发在 macOS / Windows 上的实测 |
| **H1b（原生 TUI 操控与人机同控）** | `claudeCode` / `codex` / `generic` 适配器；消息发送流水线；会话记录增量读取；人机同控（借用逐次授权、接管、立即收回、开新会话）；对话框代批防护；污点护栏与外传闸门默认开启；`vpsListSessions`、`vpsTerminalOpen`、`vpsTerminalTakeover`、`vpsTerminalSnapshot`、`vpsTerminalSend`、`vpsTerminalWait`、`vpsAgentTranscript`、`vpsExec` 8 个工具及折叠组、审查与标签登记 | H1a-2 完成 | 本地 Harness 经原生 TUI 向远端 Claude Code / Codex 发送多行指令（含以 `/` 开头的文字）一次送达且会话记录核对完整；`working → idle` 判定准确，`vpsTerminalWait` 不因转圈刷新而卡住；「我控制」下每次发送都弹借用授权卡，接管与开新会话须授权；接管中真人按任意键立即收回，触发键不发往远端、远端任务继续运行，Harness 返回已执行步数且不能自行恢复接管；远端权限菜单上的确认按键一律弹主人授权卡；读过镜像目录外的本机文件后向远端发送其内容时弹卡；接力回合看不到该工具组<br>**进度**：已合入 `dev`；待实机验收：真实 Claude Code 权限对话框与工作中状态、真实 CLI 长粘贴折叠、Codex 信任与审批对话框、授权卡在对话中的表现 |
| **H2a（镜像、拖出与本地构建闭环）** | 工作树镜像（现为全手动同步，§6.2）与显式推回；当前工程内落点与 git 感知预检；三档对称过滤；三类熔断与 `HEAD` 暂停；回收目录；信任门与待审；跨 App 绑定锁；`git bundle` 历史回流；SFTP 文件栏（拖进与拖出）；本地构建预设与「同步并在本地构建」；增量打包选路、多通道并行、速率上限与传输诊断；`vpsSyncStatus` / `vpsSyncHandoff` | H1b 完成 | macOS 与 Windows 实测零驱动镜像大仓，远端改动经「同步到本机」到达本机并可原生构建测试；推回经屏障后两端哈希一致；「同步并在本地构建」先拉齐再构建并在对话中展示结果；一次改动 1000 个小文件时经打包流整批到达；批量同步期间开始在终端输入，回显在 1 秒内恢复流畅；从文件栏拖文件到桌面成功且缓存被清理；远端改 `package.json` / `AGENTS.md` 后本机构建或加载前弹 diff 卡；远端 `git clean -fdx` 触发删除熔断且可从回收目录恢复；两个 App 绑定同一目录时后者被拒<br>**进度**：已合入 `dev`：远端文件栏（拖进、拖出、下载到…、新建与删除）、镜像同步引擎（熔断、待审、回收目录、冲突、`git bundle` 回流、跨 App 绑定锁）、`vpsSyncStatus` / `vpsSyncHandoff` 与信任门；待实机验收：macOS / Windows 外壳原生拖出（外壳已在双平台构建，拖出未实测）、真实授权卡与 `AGENTS.md` 暂不载入提示、大工作树耗时与界面观感 |
| **H2b（三方合并与可选助手）** | 基准内容三方自动合并；冲突副本出工作树；远端变更分级探测；可选会话级远端助手（含 musl 静态构建）；原实时双向与单写者令牌已随全手动同步移除（§6.2） | H2a 稳定运行 | 双边并发改同一文件不丢数据（不重叠时自动合并、重叠时进入冲突且工作树无副本文件）；切分支自动暂停；助手随通道关闭退出、无残留进程<br>**进度**：已合入 `dev`：三方自动合并、远端变更分级探测（inotifywait → git status → find）、可选会话级远端助手（签名 musl 静态构建、主机级同意、失败回退）；待实机验收：aarch64 助手实机、真实发布密钥与更新源下载链路、同意卡与面板点击、窗口大小与离线重连表现 |
| **H3（按需增强）** | 多跳 `ProxyJump`；远端 `git diff` 审阅视图；衔接 M6 独立 `Coda Harness` App 发布验收（不含任何 OS 级挂盘） | H2b 稳定并按实际反馈触发 | 不破坏 `H-D10`<br>**进度**：多跳 `ProxyJump`（最多 4 跳）与远端 Git 只读审阅视图已合入 `dev`；M6 独立 `Coda Harness` App 发布验收尚未开始，须待用户同意并在真实设备上进行，不承诺时间；待实机验收：跨不同真实服务器的跳板链、需交互认证的跳板、长链断网与休眠唤醒、审阅窗口观感 |

### 10.3 已知限制

以下为已合入实现与设计目标之间、需要在设计层面记住的差异；每项在对应提交说明里有验证细节。

- **远端变更探测**：`find` 探测模式（远端既无 `inotifywait` 也不是可用 Git 仓库）下，远端删除要等 60 秒一次的全量对账才能发现；已同意并启用远端助手时改为助手 inotify 监听，约 3 秒。
- **手动同步的检测**：远端改动列表（`incoming`）只在内存，重启 Coda 后由下一轮检测重新得出；样本最多 20 条；「暂不同步」「暂不推回」的收起只在本次打开期间有效。远端新增后又删掉的文件随下一轮检测从提示里消失；改了又改回原样的文件修改时间已变，仍列为「修改」，直到下一次同步（内容相同，落地后清掉）。本机单独改符号链接指向会被判为两端都改；远端助手给远端 Agent 的说明仍写「同步会带到本机」（`localRun` 执行前先过同步屏障，语义仍成立，改写需重出签名助手）。
- **会话后台服务**：
  - Windows 没有整组的优雅退出信号，停止时直接终止 Job。
  - 服务只在内存登记，宿主重启后列表清空（进程已随宿主结束）。
  - 删除会话靠会话文件消失来发现，最长约 2 秒延迟。
  - 子任务（`subAgent`）没有本机终端；agy 会话自己起的后台命令不进顶栏。
  - 自行 `setsid` 脱离进程组的后代不受管。
  - 只在 Linux 上实测，macOS 与 Windows 待实机验收。
- **信任门只拦 `bash`**：会执行代码的插件工具与工作区外目录里的命令不受信任门约束；用 `read` 读取待审文件暂不算污点来源；首次镜像来的可执行配置与指令文件同样待审，新镜像里第一次运行 `bash` 会先弹卡。
- **同步记录**：只在删除绑定时留存、只记每个文件最后一次两端一致的内容；本机在删除绑定后改回了那份内容会被当作没改过；本机目录换了位置、或在别的电脑上重建时用不上。冲突来历的「最接近版本」只比对远端最近 12 个提交里不超过 512 KiB 的文本版本。
- **按 git 对齐**：本机不是 git 仓库、也没有同步记录时，只能按「内容是否出现在远端该路径的历史里」判断本机是否旧版本——本机刚好改回某个历史版本也会被当作旧版本更新（旧内容进回收目录）；远端历史只看非合并提交，合并时手工解决出来的版本认不出，按冲突处理。本机领先时本机提交改过的文件按冲突处理，不自动推回。同步目录是仓库子目录时（任一端）不按 git 对齐：远端子目录回到三选一，本机子目录（例如工程里的 `vps/`）按非 git 处理；信任门的本机 git 例外要求同步根是本机 git 工作树的根目录，本机不是 git 仓库时远端改过的受控文件照常待审。
- **三方自动合并**：仅限不超过 1 MiB 的 UTF-8 普通文本且基准内容在库；两侧改动范围重叠或相邻一律进冲突；每个两端都改动的文件要经 SFTP 读一次远端内容；最近合并记录只在内存、重启后清空；待审差异对合并文件展示旧本机版本与合并结果的对比，暂无基准对比视图。
- **本机切分支**：本机 `git checkout` 时文件事件可能先于 `.git/HEAD` 变化到达，这段时间的本机改动先列入待推回，HEAD 核对后再按分支切换暂停处理。
- **远端助手**：aarch64 只验证过构建；远端缺少 `sha256sum` / `shasum` 时不使用助手；完整性依赖启动前的哈希核对；监听数不足的降级路径未实测；发布构建机须经 rustup 安装 Rust（`packHarnessAgent.ts` 构建前自动补装两个 musl 目标）。
- **多跳**：各跳恢复按跳依次进行，链越长恢复越慢（4 段约 15 秒）；跨不同真实服务器与交互认证跳板需实机验收。
- **Git 审阅视图**：只读，不提供暂存、提交或丢弃；工作区 `.gitattributes` 的 clean / smudge 过滤器在查看脏文件时仍可能在远端运行；未跟踪文件不统计行数；非 UTF-8 文件名按有损解码展示。
- **工作树跟随**：新工作树最迟在下一次 `HEAD` 检查（约 5 秒）出现；当前工作树被删除时切换不拦未推回改动（无处可推），被新工作树覆盖的本机文件照常进回收目录；嵌套仓库在本机只在跟随 `.gitignore` 模式下识别，远端只认 `git worktree list` 列出的工作树（远端不是 git 仓库根、改用 `find` 列出时，子模块与另行克隆的嵌套仓库仍会同步）；本机 git 跟随只在本机工程本身是 git 仓库时进行，取入提交失败或同名分支分叉时如实提示而不改本机分支。
- **文件栏与拖出**：每台主机同一时刻只跑一批传输；同名冲突确认后重传整个含冲突的顶层目录；桌面外壳的原生拖出已在 macOS / Windows 构建，尚未实测。
