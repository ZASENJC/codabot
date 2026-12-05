# Coda Harness 远程 VPS 侧边栏、真实 TUI 操控与本地双向镜像立项设计

> 状态（2026-12-05）：**H0 立项定稿**（决策 `H-D1`～`H-D12` 已拍板，尚未进入源码实施；H1a–H3 按第 9 节分期推进）。
> 权威边界：全仓通用红线服从 [`AGENTS.md`](../AGENTS.md)，客户端单 Rust 宿主、凭据隔离、锁语义与跨语言契约服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)，客户端构建链去 Bun 与原生内置工具规范服从 [`docs/nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md)，产品系列归属与双安装形态规则服从 [`docs/productFamily.md`](./productFamily.md) 第 1–6 节，前端视觉与交互服从 [`docs/designSystem.md`](./designSystem.md)。本文档是 **Coda Harness 远程 VPS 工作区、真实 SSH TUI 侧边栏、本地双向实时同步与单向隔离架构** 的唯一立项与架构设计文档。

---

## 1. 产品定位与已定立项决策（H0）

### 1.1 目标场景与核心价值

日常 AI 编程中，开发者常将远程 Linux VPS 作为高隔离、长在线的算力与外部 CLI Agent（如 Claude Code、Codex、远端 `codacli`）运行环境，但构建打包、本地安装包验证、真机/桌面临时测试以及拖拽截图素材等操作仍离不开本机（macOS / Windows）。

本次立项将 **Coda Harness** 升级为 **「本地安全控制面 + 远端真实 CLI/TUI 沙箱 + 本地原生构建镜像」** 协同工作台，打通四大核心闭环：

1. **侧边栏真实 SSH 终端与 CLI Agent 运行**：在 Harness 右侧边栏直接建立远程服务器 SSH 连接，以完整交互式真彩色 TUI 终端运行服务器上的 `claude`、`codex` 或任意 shell 工具，支持独立 `tmux` 会话保活（配置前弹窗确认）。
2. **本地 Harness 真实操控远端 TUI**：本地 Coda Harness（`codacli` 内核）不仅可做常规本地开发，还能直接「看见」侧边栏终端实时画面并向同一真实 TUI 发送文本、粘贴块与语义按键，配合真人随时接管防撞，实现人机与双端 Agent 协同。
3. **本地一键双向同步构建与拖拽**：把远端 VPS 项目目录一键同步为本机真实原生文件夹（零系统驱动，macOS 与 Windows 体验一致），在本地以 SSD 原生速度跑构建、安装、临时测试与拖入/拖出文件，并支持用本地 Coda Harness 直接接着在该目录继续开发、与远端 CLI Agent 无缝接力。
4. **严格单向隔离边界**：允许本地 Coda Harness 同时操作本机与远端 VPS，但从协议层、终端层、同步层与凭据层**彻底杜绝远端 VPS 及远端 Agent 读写、探测或跨设备反控本地电脑**。

### 1.2 H0 关键立项决策（2026-12-05）

| 编号 | 议题 | 决定 | 落实章节 |
| --- | --- | --- | --- |
| `H-D1` | 平台与安装形态 | 仅支持桌面端（Windows x64、macOS arm64、Linux x64，优先保障 **macOS 与 Windows 开箱即用零驱动**）；同时服务 Coda Bot 内置 Harness 模块与未来独立 `Coda Harness` App，严守 M7（不进线上 Web、不进移动端） | §2.2、§2.3 |
| `H-D2` | SSH 引擎与加密栈 | 在 `crates/codaHarness` 采用**纯 Rust 异步 SSH 栈**（`russh` + `russh-sftp`，加密后端选用 `ring`/纯 Rust 方案，规避 `aws-lc` 与 OpenSSL 跨平台工具链坑）；单条 SSH 连接多路复用多 PTY Tab、`exec`、SFTP 与按需 `-L` 正向端口转发 | §2.2、§4.1 |
| `H-D3` | 真实 TUI 显示与操控 | 采用 **Single PTY, Dual Consumer（单 PTY 双消费）**：同一远端 PTY 字节流并行喂给前端侧边栏 `xterm.js`（零失真真彩色 TUI）与 Rust 内存 `vt100` 虚拟终端状态机；本地 Harness 通过 `vpsTerminalSnapshot` / `vpsTerminalSend`（支持 bracketed paste 与语义按键）/ `vpsTerminalWait` 真实操控 TUI，并带真人敲键自动让权防撞 | §4.2、§4.4、§7.1 |
| `H-D4` | 会话持久化与确认机制 | 最佳持久化方案采用远端独立 socket `tmux -L coda-harness`（绝不修改用户 `~/.tmux.conf` 或已有 tmux 会话）；**首次为某主机配置持久化前必须弹窗列明参数或安装命令，经用户确认后执行**；未装 `tmux` 时透明提供普通终端直连或显式确认安装命令 | §4.3 |
| `H-D5` | 本地文件打通主力策略 | **主力采用纯 Rust 零驱动「双向实时本地镜像同步」**（原生 APFS/NTFS 文件夹，本地构建/安装/测试 100% 原生速度，Finder/资源管理器直接拖文件，且可直接由本地 Harness 接着开发）；**补充侧边栏 SFTP 拖拽文件栏**浏览整台 VPS 任意目录；OS 级虚拟挂盘留作 H3 按需增强（避免 macFUSE 降安全级与 Windows 强制驱动门槛） | §5.1、§5.5 |
| `H-D6` | 同步排除开关与漏排兜底 | 提供三档模式由用户选择：**「跟随 `.gitignore`（默认推荐，源码共享、各端保留本机 `node_modules/` 与 `target/` 实现同工作区跨 OS 共存）」**、**「全量直同步（不过滤 `.gitignore`，跨 OS 时温和提示产物覆盖风险但不阻断）」** 与 **「自定义规则 + 右键强制同步/排除例外」**；另设单批突发文件数/体积阈值**自动熔断弹窗**，防止漏排卡死宽带 | §5.2、§5.3 |
| `H-D7` | 三层解耦配置归属 | 将「VPS 服务器档案」「同步映射关系与基准索引」「本地工作区目录」三层拆开：前两者统一存放在本机全局数据目录 `<data>/harness/`（私钥、密码、口令仅进 `codaCore` 系统钥匙串），**绝不向任何项目源码目录写入同步脏配置** | §3.1 |
| `H-D8` | 同步本地目录落点与防覆写护栏 | 开启工作区同步时提供双模式：**方式 A（新建或指定独立本地目录，默认 `~/CodaRemote/<hostAlias>/<dirName>`，防止项目 B 灌入当前打开的项目 A）**与 **方式 B（直接绑定到当前已打开的本地工作区，原地升级为双向同步）**；方式 B 若双边非空且有差异，强制三选一初始化方向（以远端为准 / 以本地为准 / 保留双方标冲突），绝不静默覆盖 | §3.2 |
| `H-D9` | 优雅工作区切换与连接保活 | 同步落盘的本地目录统一纳管进 Harness 左上角现有工程下拉框（带 `☁ <hostAlias>` 与同步态指示灯）；**右侧 SSH 连接池应用级常驻，切换左侧工作区或暂离 Harness 均不断线**；首页空态直接提供 `[连接远程 VPS]` 入口，同步栏提供一键 `[在左侧 Harness 打开]` | §3.3、§6.1 |
| `H-D10` | 严格单向隔离红线 | 允许本地 Harness 同时操控本机与远端，但物理与协议层彻底禁止远端 VPS/Agent 触碰本机：硬禁 SSH `-A`、`-R`、X11；禁 `xterm.js` OSC 52 读剪贴板与危险 URI；同步层硬隔离 `.git/hooks/*`、高危 `.git/config` 项、目录外 symlink、`.coda/` 与锁文件；所有远端接口仅限 `localOwner && localClient` 本机桌面调用 | §5.4、§8 |
| `H-D11` | 回环流式通道安全边界 | 严格遵守 `crates/codaCore/src/gateway/guard.rs` 现行「拒绝 HTTP Upgrade/隧道」安全防线：首期 PTY 输出下行采用本机回环 HTTP 分块 SSE/NDJSON 流（`GET .../stream`），按键输入与尺寸调整走 `POST .../input` 与 `POST .../resize`（回环延迟 < 1ms），零放宽回环网关安全面 | §4.2 |
| `H-D12` | 原生工具化与统一审查 | 远端操控与同步工具全部以原生 Rust 实现于 `crates/codaHarness` 并经 `crates/codaRuntime` 注册进 `ToolCatalog`（工具组 ID `"harnessRemote"`，严禁在 `packages/tools/*` 新建 TS 工具子包）；全部工具经 `packages/bot` `reviewToolCall()` 审查并消费一次性 `ApprovedCall`，仅在 Harness 本机桌面上下文动态暴露 | §7 |

---

## 2. 总体架构与 Crate 边界

### 2.1 总体架构

```mermaid
flowchart TB
  subgraph frontend["前端 @coda/harness（packages/harness，经 HarnessHost v3 通信）"]
    header["顶栏统一工程下拉框（本地工程 + ☁ 同步工程）"]
    left["左主区：本地 Coda Harness 对话（codacli）<br/>可开发本地/同步目录 + 操控右侧 TUI"]
    right["右侧边栏（可切换 Tab）<br/>工程记忆 · 远程终端(xterm.js 多Tab) · 远端文件(SFTP 拖拽)"]
  end

  subgraph runtime["crates/codaRuntime（harness feature 按构建档链接）"]
    routes["/api/harness/remote/* 原生路由<br/>复用 guard::localClient + localOwner 守卫"]
    catalog["ToolCatalog + reviewToolCall()<br/>按需暴露 harnessRemote 工具组"]
  end

  subgraph harnessCrate["crates/codaHarness（纯 Rust 远端引擎）"]
    sshPool["SshSessionPool（russh 单连接多路复用，应用级常驻）"]
    ptyHub["PtyHub（字节流双消费：SSE 推前端 + vt100 虚拟屏状态机）"]
    syncEngine["SyncEngine（notify + SFTP/流式归档 + SQLite 基准索引）"]
    hostStore["HostStore / KnownHosts / SyncBindingStore"]
  end

  subgraph core["crates/codaCore（共用底层权威原语）"]
    vault["Vault（macOS Keychain / Windows 凭据管理器，明文不出 Rust）"]
    io["DataRoots · WriteQueue · Leases"]
    gw["Gateway（本机回环唯一入口，保持禁 Upgrade 边界）"]
  end

  subgraph vps["远端 VPS（隔离执行域，无法反向访问本机）"]
    tmux["独立 tmux -L coda-harness<br/>claude / codex / shell 真实 TUI"]
    remoteDir["远端项目目录（源码双向同步，构建缓存独立）"]
  end

  frontend -- "本机回环 HTTP + SSE" --> gw --> routes
  left --> catalog --> harnessCrate
  routes --> harnessCrate
  hostStore --> vault
  hostStore --> io
  syncEngine --> io
  ptyHub --> sshPool
  syncEngine --> sshPool
  sshPool == "严格单向出站 SSH（禁 -A / 禁 -R / 禁 X11）" ==> tmux
  sshPool == "同连接复用 SFTP / exec / 可选 -L" ==> remoteDir
```

### 2.2 分层语言栈与 Crate 单向依赖边界

严格遵循 [`docs/productFamily.md`](./productFamily.md) §3.3 与 [`docs/developerWhitepaper.md`](./developerWhitepaper.md) §2.2、§2.6：

| 层级 | 目录 / Crate | 语言栈 | 核心职责与约束 |
| --- | --- | --- | --- |
| **Harness 远端原生引擎** | `crates/codaHarness` | **原生 Rust（100%）** | SSH 连接池、主机指纹校验、`tmux` 持久化探针、PTY/`vt100` 双消费状态机、双向同步引擎与 SFTP 客户端；仅依赖 `coda-core`、`coda-contracts` 与纯 Rust 跨平台第三方 crate（`russh`、`russh-sftp`、`vt100`、`notify`、`rusqlite`、`ignore` 等，加密统一走 `ring` 路线，**不引入 OpenSSL / `aws-lc` / C 驱动依赖**）；**严禁反向依赖 `coda-runtime`** |
| **宿主路由、工具装配与审查** | `crates/codaRuntime` | **原生 Rust（100%）** | 在 `harness` Cargo feature 门控下挂载 `/api/harness/remote/*` 路由（`routes/harnessRemote/`）、将 `harnessRemote` 工具注册进 `ToolCatalog`、执行 `reviewToolCall()` 与一次性 `ApprovedCall` 校验 |
| **底层原语与凭据权威** | `crates/codaCore` | **原生 Rust（100%）** | `DataRoots::resolve`、`WriteQueue`、`Leases`、系统钥匙串 `Vault`（复用既有 `chunkedSecretLimit = 16 KiB` 分片存储 SSH 私钥与密码）与回环 `Gateway` |
| **前端模块包** | `packages/harness`（`@coda/harness`） | **Vue 3 + TypeScript** | 侧边栏多 Tab `xterm.js` 真实终端、SFTP 拖拽文件栏、VPS 连接管理与同步引导弹窗、顶栏统一工作区切换；不导入 `apps/*` 或其他模块包，所有宿主交互经 `HarnessHost` v3 |
| **策略与跨语言契约** | `packages/bot`、`packages/contracts` | **纯逻辑 TypeScript** | 在 `packages/bot/src/index.ts` 登记 `harnessRemote` 工具风险分级与审查规则；在 `@coda/contracts` 升级 `harnessHostVersion = 3` 并同步 C4 `frontendApi.json` 路由清单 |

### 2.3 双安装形态与三态门控边界

沿用 [`docs/productFamily.md`](./productFamily.md) §3 规则，Coda Bot 内的 Harness 模块与独立 `Coda Harness` App 共用同一套后端 crate 与前端包：

| 维度 | 形态一：装入 Coda Bot 的 Harness 模块 | 形态二：独立 `Coda Harness` 桌面 App |
| --- | --- | --- |
| **构建链接与分发** | `coda-harness` 随宿主常驻链接；前端 `@coda/harness` 按需下载同版本 Ed25519 签名包（`kind: "harness"`，`harnessHostVersion = 3`） | 构建档仅链接共用核心 + `coda-harness`（不含 Work / Science 后端）；`@coda/harness` 随安装包内置 |
| **模块关闭与删除行为** | 关闭界面（`settings.harness.enabled = false`）或删除前端包前，先弹窗提示并优雅断开活跃 SSH 连接与暂停后台同步任务（保留 `<data>/harness/` 主机档案、钥匙串凭据与本地已同步文件夹，不删除用户文件）；Work/Science 独立 App 通过 `--no-default-features` 完全裁剪本能力 | 常驻启用，使用独立数据目录（`data-harness`）与独立系统钥匙串条目 |
| **Work 覆盖层嵌入（`embedded: true`）** | Work 工作区顶部切出的嵌入 Harness 覆盖层复用同一 `harnessPage.vue`，可折叠唤出同一全局常驻 SSH 侧边栏 | 无 Work 覆盖层 |
| **非本机调用边界** | **线上 Web（`--mode web`）、Android 移动端、跨端接力与局域网配对受限设备一律禁止使用本能力**（路由层由 `guard::localClient` + `caller.localOwner` 硬返回 `403`） | 同左，仅限本机桌面主人 |

---

## 3. 配置数据模型、工作区归属与切换逻辑（`H-D7`～`H-D9`）

### 3.1 全局数据目录与凭据分层布局

所有 VPS 配置、主机指纹与同步元数据一律保存在经 `coda_core::storage::DataRoots::resolve` 解析的本机全局数据目录下，**绝不写入任何项目源码目录**，保持用户本地与远端 Git 工作树零污染：

```text
<data>/harness/
  sshHosts.json                  # 非机密主机档案列表（hostId、alias、host、port、username、authKind、vaultHandle、tmuxPolicy、defaultRemoteDir、jumpHostId）
  knownHosts.json                # 经主人显式确认的 SSH 服务器公钥指纹库（host:port → keyType + sha256Fingerprint + confirmedAt）
  syncBindings/
    index.json                   # 映射总表（bindingId → localDirectory ↔ hostId:remotePath + syncMode + exceptions + autoResume）
    <bindingId>/
      state.db                   # rusqlite 三方同步基准索引（relPath、localMtime、remoteMtime、size、sha256、conflictState）
```

- **凭据密封规则（严守白皮书 §2.3）**：SSH 私钥正文（PEM/OpenSSH 格式，通常 0.5–4 KiB）、私钥口令（passphrase）与登录密码全部存入 `codaCore` 系统钥匙串（复用 `chunkedSecretLimit = 16384 B` 分片机制），`sshHosts.json` 只记录 43 字符随机 `vaultHandle`。前端表单仅提交凭据给本机受控路由写入钥匙串，不回传明文，不入 `settings.json`、不入会话 JSONL、不入日志；钥匙串不可用时直接返回 `503`/`403`，绝不静默降级为磁盘明文。
- **可选本机私钥文件引用**：对于习惯直接使用本机 `~/.ssh/id_ed25519` 的开发者，额外支持「引用本机密钥文件路径（仅 Rust 宿主读取，口令入钥匙串）」模式，兼顾零导入成本与明文不出 Rust。

### 3.2 开启同步到本地的两种落点与首次初始化护栏（`H-D8`）

当用户在侧边栏对某台 VPS 的远端目录 `R` 点击「开启同步到本地」时，弹窗根据当前左侧是否已打开本地工作区 `A`，明确给出两种落点（彻底避免把远端项目 B 误同步进正在开发的本地项目 A）：

| 落点模式 | 适用场景 | 目标本地目录 | 首次初始化行为 |
| --- | --- | --- | --- |
| **方式 A：新建 / 指定独立本地目录**（当左侧未打开目录，或远端目录与左侧不是同一项目时**默认选中**） | 左侧正在开发项目 A，想把 VPS 上的项目 B 同步到本地测试或接力开发；或从空态首页直连 VPS 拉取项目 | 默认建议 `~/CodaRemote/<hostAlias>/<remoteDirName>`，支持一键调起系统目录选择器改为任意本机空目录 | 校验目标目录为空（或确认覆盖）后执行首次流式拉取，并自动登记进 Harness 最近工程列表 |
| **方式 B：绑定到当前已打开的工作区 `A`** | 左侧已经打开本地项目 `A`，VPS 上的目录 `R` 就是同一个仓库的远端副本 | 直接绑定当前 `currentDirectory`（无需切换工作区，原地升级为双向同步工作区） | 绑定前先执行**双边差异预检**：<br>• 若一方为空：单向补齐；<br>• 若双方均非空且有差异：**强制弹窗三选一**——`[以远端为准覆盖本地差异]` / `[以本地为准覆盖远端差异]` / `[双向合并，冲突文件保留双方副本]`，**严禁未经选择直接覆写** |

### 3.3 优雅工作区切换与状态联动（`H-D9`）

1. **统一收口在现有顶栏工程下拉框**：
   - 所有同步落盘的本地目录本质仍是真实本地文件夹，自动纳入 [`packages/harness/src/harnessPage.vue`](../packages/harness/src/harnessPage.vue) 现有的左上角 `projectSelect` 下拉框，不另建第二套平行切换器。
   - 下拉项按是否绑定远端同步清晰区分视觉状态：
     - 普通本地工程：`coda` · `~/Code/coda`
     - 已绑定同步工程：`myApp` · `☁ vm-dev`（右侧附轻量状态点：绿=实时同步中、蓝=同步传输中、黄=存在待解冲突、灰=VPS 未连接）
2. **右侧 SSH 连接池应用级常驻（切换工作区绝不断线）**：
   - SSH 连接池与 PTY 终端状态由 Rust 宿主按应用级生命周期托管，**不绑定任何单个本地目录**。
   - 用户在左侧从本地项目 A 切换到同步项目 B，或临时切回 Coda Bot / Work 再切回 Harness，右侧边栏中正在运行的 `claude` / `codex` TUI 均保持连接不断流、画面零丢失。
3. **三处无缝快捷跳转**：
   - **首页空态直达**：未打开任何本地文件夹时，Harness 首页与 `[打开项目文件夹]` 并列提供 **`[连接远程 VPS]`** 按钮；连上后可直接纯用右侧 SSH TUI，或在选定远端目录后一键「同步并打开为工作区」。
   - **右 → 左一键接力**：在右侧边栏给远端目录建立同步后，同步状态条常驻主动作按钮 **`[在左侧 Harness 打开]`** 与 **`[在访达/资源管理器打开]`**，点一下即切换左侧工作区，直接用本地 Coda Harness 在同步目录里接着编码、构建与验收。
   - **左 → 右智能对齐**：在左上角下拉框切换到一个带有 `☁ <hostAlias>` 绑定的工作区时，若该 VPS 已在线则侧边栏自动高亮对应终端 Tab；若尚未连接则在顶栏浮现一键胶囊 `[连接 <hostAlias> 并恢复同步]`。
4. **绑定态 vs 独立态显式状态条（防左右错位误判）**：
   - **已绑定同项目**：侧边栏顶部显示绿色关联条 `同步中 · 本机工作区 ↔ vm-dev:/srv/myApp`；
   - **未绑定（左侧为项目 A、右侧连着其他 VPS/目录）**：侧边栏顶部显示中性灰条 `独立远端会话 · 未与当前本地工作区同步`，本地 Harness 仍可操控右侧 TUI，但用户与模型均明确两边目录不互通。
5. **会话与记忆天然隔离**：
   - 本地 Coda v2 会话记录（`.coda/`）、工作区记忆（`.memory/MEMORY.md`）与 `Leases` 锁随本地工作区目录各自独立，不同项目绝不串台；同时 `.coda/` 与 `.memory/` 默认不向 VPS 同步，远端仓库保持干净。

---

## 4. 真实 SSH 终端、持久会话与 TUI 操控引擎（`H-D2`～`H-D4`、`H-D11`）

### 4.1 单连接多路复用拓扑

每台已连接主机在 `crates/codaHarness` 内维护一条长连接 `russh::client::Handle`（开启 SSH keepalive 心跳与断线重连提示），在单条 TCP+认证连接内原生复用四种通道，零重复握手：

1. **交互式 PTY 通道（1..N 个 Tab）**：`open_session_channel` + `request_pty(term: "xterm-256color", cols, rows)` + `request_shell` / `exec(tmux ...)`，用于侧边栏多 Tab 真实 TUI（如 Tab 1 跑 `claude`、Tab 2 跑 `codex`、Tab 3 跑日志/shell）。
2. **结构化命令通道（按需创建）**：短生命周期 `open_session_channel` + `exec`，供 `vpsExec`、环境探测与首次同步流式打包使用，绝不干扰侧边栏 TUI 画面。
3. **SFTP 子系统通道（每主机 1 条长复用）**：`request_subsystem("sftp")`，供双向实时同步与侧边栏文件树拖拽上传/下载使用。
4. **按需本地正向端口转发（`-L`）**：基于 `channel_open_direct_tcpip`，仅允许本机 `127.0.0.1:<localPort>` 正向访问远端服务预览端口；**底层根本不实现也不注册 `tcpip_forward`（`-R`）或 `agent_forwarding`（`-A`）回调**。

### 4.2 Single PTY, Dual Consumer 与本机回环流式通道（`H-D3`、`H-D11`）

```mermaid
sequenceDiagram
  participant VPS as 远端 VPS PTY (tmux/TUI)
  participant Hub as Rust PtyHub (russh + vt100)
  participant UI as 前端侧边栏 xterm.js
  participant Agent as 本地 Harness Agent (codacli)

  VPS-->>Hub: 原始 PTY 字节块 (ANSI/真彩色/光标控制)
  par 双路实时消费
    Hub-->>UI: GET /api/harness/remote/terminals/:id/stream (本机回环 SSE 分块)
  and
    Hub->>Hub: vt100::Parser 同步更新内存二维字符网格 + 光标 + 帧序号
  end
  Note over UI,Hub: 真人按键 → POST .../input（标记 lastHumanInputAt，触发防撞冷却）
  Agent->>Hub: vpsTerminalSnapshot / vpsTerminalWait
  Hub-->>Agent: 返回渲染后的干净屏幕文本、光标位置与状态
  Agent->>Hub: vpsTerminalSend (经 reviewToolCall 审批 + 自动 bracketed paste)
  Hub->>VPS: 写入真实 PTY 输入字节
  VPS-->>Hub: TUI 实时刷新画面，前端侧边栏同步可见
```

- **遵守 `gateway/guard.rs` 禁升级铁律（`H-D11`）**：`crates/codaCore/src/gateway/guard.rs` 现行策略显式拒绝 HTTP Upgrade 与隧道以收敛本机回环攻击面。首期侧边栏终端下行输出采用 `GET /api/harness/remote/terminals/:terminalId/stream`（`text/event-stream` 或分块 NDJSON，携带单调递增 `seq` 与 base64 原始字节块，支持重连补发最近环缓冲），上行按键与终端尺寸调整分别走 `POST .../input` 与 `POST .../resize`。在 `127.0.0.1` 回环上单次 RTT < 1ms，零改动 `gateway/guard.rs` 安全边界，且天然复用全部现有 `validateRequest`、`guard::localClient` 与 `caller.localOwner` 守卫。*(后续仅当大吞吐压测确有必要时，再单独评估对精确白名单路径开放受限本地 WebSocket 升级。)*
- **双消费 `vt100` 状态机规格**：
  - 每次前端 `xterm.js` 尺寸变化通过 `POST .../resize` 同步给远端 PTY 的同时，**同步调整 Rust 侧 `vt100::Parser` 的 `cols × rows`**，确保本地 Harness 看到的折行、菜单高亮与光标坐标与用户肉眼所见严格一致；
  - 保留固定容量滚动回溯（如 `2000` 行）与单调递增 `frameSeq`，供 `vpsTerminalWait` 零轮询监听画面变化（基于 `tokio::sync::watch`）。

### 4.3 独立 `tmux` 会话持久化与配置前弹窗确认（`H-D4`）

为防止合盖休眠、Wi-Fi 切换或重启客户端导致远端运行中的 Claude Code / Codex 收到 `SIGHUP` 中断，设计零污染的受管持久化策略，且**任何对远端环境的配置与命令均在弹窗经用户明确确认后才执行**：

1. **连接后只读探针**：SSH 建连后先静默执行只读探测（`uname -sm`、`command -v tmux && tmux -V`、列举已有 `tmux -L coda-harness list-sessions`），**不写入任何文件、不修改任何远端配置**。
2. **首次开启持久终端前的确认弹窗**：
   - **分支 A：VPS 已安装 `tmux`**
     - 弹窗透明说明将启用独立受管 socket **`tmux -L coda-harness`**（**绝不修改 `~/.tmux.conf`，不触碰用户原有默认 tmux 服务**），并列出将随启动参数应用的会话内优化选项：
       - `default-terminal "tmux-256color"` 与真彩色 `RGB` 透传；
       - `history-limit 50000`；
       - `escape-time 10`（消除 TUI / Vim 按 `Esc` 粘滞延迟）；
       - `mouse on` 与 `focus-events on`；
       - `status off`（隐藏多余底部 tmux 状态条，把垂直空间留给侧边栏原生 UI 与 Claude Code / Codex 自身状态栏）；
       - 保留终端 bracketed paste 支持。
     - 操作按钮：`[启用持久会话（推荐）]` / `[本次使用普通终端]`，并附勾选框「记住此主机的选择」（存入本地 `sshHosts.json`，随时可在主机设置修改）。
   - **分支 B：VPS 未检测到 `tmux`**
     - 弹窗提示「当前主机未安装 `tmux`，断网或关闭 Harness 将中断远端正在运行的 CLI Agent」，提供三个透明选项：
       1. `[使用普通终端直接连接（不修改服务器）]`；
       2. `[查看安装命令并安装 tmux]`：按探测到的发行版展示**明文安装命令**（如 `sudo apt-get update && sudo apt-get install -y tmux` / `sudo dnf install -y tmux` / `apk add tmux`），用户可编辑并二次确认后，在可见的侧边栏终端内明文执行（可交互输入 `sudo` 密码，绝不后台静默提权）；
       3. `[不再提示此主机]`。
3. **关闭 Tab 生命周期明确拆分**：
   - 点击 Tab 关闭按钮时，对运行中的持久会话提供清晰选择：**「断开侧边栏（后台继续运行）」**（默认快捷关闭，下次打开秒恢复原 TUI 画面）vs **「彻底结束远端会话」**（执行 `tmux -L coda-harness kill-session`）。

### 4.4 真实 TUI 输入适配与人机防撞机制

- **多行 Prompt 安全粘贴**：向 Claude Code / Codex 等现代 TUI 发送多行文本时，若直接逐字符发送 `\n` 极易被当成提前提交。`vpsTerminalSend` 默认检测终端是否开启 bracketed paste 模式（或显式传 `paste: true`），自动包裹 `\x1b[200~` … `\x1b[201~`，再按需附加独立的 `Enter` 键。
- **语义按键映射表**：内置标准按键名（`Enter`、`Tab`、`Shift+Tab`、`Escape`、`Backspace`、`Up`/`Down`/`Left`/`Right`、`Home`/`End`、`PageUp`/`PageDown`、`Ctrl+C`、`Ctrl+D`、`Ctrl+L`、`Ctrl+U`、`Ctrl+Z`），统一在 Rust 层转译为标准 `xterm` 序列，避免大模型手拼错误转义码。
- **人机抢占防撞**：
  - 每次前端真人输入（`POST .../input`）更新该终端的 `lastHumanInputAt`；
  - 若距离最近真人输入不足 `2500ms`，或用户在侧边栏主动点了 **`[锁定为人工接管]`** 开关，Rust 端立即拒绝本地 Harness 的 `vpsTerminalSend` 并返回明确状态 `HUMAN_ACTIVE`（提醒模型等待用户操作完毕）；
  - 当 Harness 正在执行 `vpsTerminalSend` / `vpsTerminalWait` 时，侧边栏顶部渲染柔和的脉冲指示条 **`Harness 正在操控终端 · 点击或按键立即接管`**，任意真人按键瞬间夺回控制权。

---

## 5. 双向实时本地镜像同步引擎与跨 OS 共存设计（`H-D5`、`H-D6`）

### 5.1 「同工作区跨 OS 共存」核心原理

本机（macOS arm64 / Windows x64）与远端 VPS（通常为 Linux x86_64/arm64）共享同一个项目仓库时，默认「跟随 `.gitignore`」模式并非剥夺本地构建能力，而是实现 **「源码实时共享、依赖与构建缓存各自本机独立」**：

- **本机同步目录**：实时同步的完整源码 + 本机安装的 `node_modules/` + 本机编译出的 `target/` / `.tauriDev/`；
- **远端 VPS 目录**：实时同步的完整源码 + VPS 安装的 Linux `node_modules/` + VPS 编译出的 Linux `target/`；
- 两端在各自工作区里原生跑 `cargo` / `bun` / `pytest` 均享受 100% 本地 SSD 速度，且彻底规避跨 OS 二进制互相覆盖引起的「同步乒乓」；
- 若用户需要把远端编出的最终安装包或构建产物（如 `dist/`、`release/`、`*.apk`）自动拉回本地测试，只需在例外列表中放行对应产出目录即可。

### 5.2 三档同步过滤模式与漏排熔断（`H-D6`）

新建或编辑同步映射时，用户在前端自由切换三档过滤策略：

| 模式 | 过滤逻辑 | 适用场景 | 交互与提示 |
| --- | --- | --- | --- |
| **1. 跟随 `.gitignore`（默认推荐）** | 解析项目各级 `.gitignore` 与 `.git/info/exclude`（Rust `ignore` crate），自动跳过绝大多数语言/框架构建产物与缓存 | 跨 OS 开发（Mac/Win ↔ Linux VPS），零手写规则即可避免漏排与产物打架 | 附快捷开关「同步 `.env*` 环境文件」与侧边栏文件树右键「强制同步 / 排除同步」例外清单 |
| **2. 全量直同步** | 不应用 `.gitignore` 过滤，将选定目录下所有普通文件（安全硬底线除外）双向同步 | 高性能大容量开发机、同 OS/同架构双端、或无原生二进制的脚本/素材/数据仓库 | 仅当探测到本机与 VPS 的 OS 或 CPU 架构不一致时，展示一行温和风险提示（提示 `node_modules`/`target` 跨 OS 覆盖与乒乓风险），**不阻断用户选择**，且支持单独排除指定子目录 |
| **3. 自定义规则** | 使用标准 `.gitignore` 语法手工编排白/黑名单规则 | 精细控制特定子目录或大文件同步策略的进阶工作流 | 提供规则语法即时校验与命中预览 |

**防漏排突发熔断机制**：
- 无论处于哪种模式，每次同步批次在真正传输前先汇总变更文件数与总字节数；
- 当单个目录单次新增/变更超过阈值（默认 **> 2,000 个文件** 或 **> 500 MiB**，可在同步设置调整或关闭）时，自动**暂停该目录同步**并在侧边栏弹出非阻塞提醒卡：
  > 检测到 `<dir>` 新增 4,300 个文件（680 MiB） — `[继续同步]` `[一键加入排除规则]`
- 既免去用户提前背写忽略清单的负担，又在真的漏排时于流量发出前秒级止损。

### 5.3 同步引擎核心运行机制

1. **首次建镜像加速**：建立绑定后的首次全量拉取，优先检测远端是否具备 `tar` + `gzip`/`zstd`，通过同一 SSH 连接的 `exec` 通道按过滤清单流式打包直传本机并校验解压（比 SFTP 逐文件拉取快一个数量级）；远端不具备时自动回退 SFTP 并发管道传输。
2. **双端变更监测**：
   - **本机侧**：基于纯 Rust `notify` crate 监听目标目录文件系统事件，经 `250ms` 防抖合批后核对 `sha256` 推送变更；
   - **远端侧**：提供轻量事件驱动探测（首选基于 `exec` 通道运行极轻只读事件/目录变更扫描，不向 VPS 安装常驻守护进程或二进制，SSH 断开即零残留退出；远端无 `inotifywait`/受限时自动降级为自适应低频元数据增量扫描，默认 1–2s 步进并在空闲时退避），并在每次 `vpsTerminalWait` 或 `vpsExec` 结束时触发一次即时同步检查，确保远端 Claude Code / Codex 刚落盘的改动毫秒级回流本地。
3. **三方基准索引与无损冲突处理（`state.db`）**：
   - 本地 `state.db` 记录每个相对路径上次成功同步的基准快照（`baseSha256`、`localMtime`、`remoteMtime`、`size`、`mode`）；
   - **单边改动 / 删除**：精准同步到另一端；所有本地磁盘写入均经 `coda_core::storage::WriteQueue` 持锁原子落盘（`WriteMode::Atomic`），若该目录正被其他 Coda 进程持有活跃工程租约则遵循 `Leases` 冲突提示；
   - **双边并发改动同一文件（三方均与基准不同）**：**绝不静默覆盖**！同步引擎自动在本地保留本机原文件，同时将远端版本落盘为同行旁路副本（如 `<name>.remoteConflict.<shortId><ext>`）并在侧边栏标黄提示，由用户或本地 Harness 查看 diff 后一键选择「保留本机 / 采纳远端 / 手动合并完成」。
4. **跨平台路径与大小写兼容（macOS / Windows ↔ Linux）**：
   - 同步前校验相对路径合法性：在 Windows 上自动拦截保留设备名（`CON`、`NUL`、`AUX` 等）与非法字符（`:`、`*`、`?`、`"`、`<`、`>`、`|`）；在大小写不敏感文件系统（macOS APFS 默认 / Windows NTFS）上检测到远端 Linux 存在仅大小写不同的双文件（如 `Foo.ts` 与 `foo.ts`）时，暂停冲突条目并在侧边栏告警，防止静默互相覆盖。

### 5.4 安全与稳定性硬排除底线（不可静默突破）

即便用户开启「全量直同步」，以下极少量路径默认强制隔离（在界面「安全保护清单」透明展示，严守 `H-D10`）：

- **本机宿主状态与锁文件**：`.coda/`、`.coda.json`（仅同步工作区若本身非 Coda 工程）、`.coda/lease.{lock,json}`、`.memory/`（可按需单独开启同步，默认本机隔离）、`.git/index.lock`、`.git/*.lock`；
- **防远端反控本机执行钩子**：
  - `.git/hooks/*` 强制不同步回本机；
  - 若同步 `.git/` 目录，同步层对 `.git/config` 执行安全字段过滤/告警，**剥离或阻断可执行命令配置项**（`core.fsmonitor`、`core.sshCommand`、`core.pager`、`core.editor`、`core.hooksPath`、`diff.external`、`credential.helper`、`alias.*` 中的 `!` 外部命令等），防止远端仓库借本地一次 `git status` 反向在本机执行恶意命令；
  - **禁止指向同步根目录之外的符号链接**：遇到越界绝对路径或 `..` 逃逸的 symlink，同步层拒绝在本机创建对应符号链接并在日志/侧边栏记录跳过提示，严防本地程序读取同步目录时穿透访问 `~/.ssh` 等敏感路径。

### 5.5 侧边栏 SFTP 拖拽文件栏与 H3 可选 OS 级挂盘

- **H2 同步交付侧边栏「远端文件」Tab**：基于同一条 SSH 连接的 SFTP 子系统，提供整台 VPS 任意路径的轻量目录树浏览器，支持从 macOS Finder / Windows 资源管理器直接拖入上传、拖出或一键下载、预览文本/图片，并支持对任意目录右键「一键同步到本地工作区」。
- **H3 按需增强（OS 级轻量虚拟挂载）**：如后续确有把 VPS 非项目大目录直接挂为系统盘符的强需求，在不引入 macFUSE 内核扩展的前提下：macOS 侧可在 `crates/codaHarness` 内嵌轻量回环 NFSv3 服务 + 系统内置 `mount_nfs`（强制 `noexec,nosuid,nodev` 并拦截目录外 symlink）；Windows 侧仅在探测到用户已安装 WinFsp 时开放挂盘，不强制捆绑第三方驱动安装器。

---

## 6. 前端 `@coda/harness` 界面交互与 `HarnessHost` 契约演进

### 6.1 页面布局与交互流

整体视觉遵循 [`docs/designSystem.md`](./designSystem.md) 的密集专业开发者风格（`data-density="dense"`），在 [`packages/harness/src/harnessPage.vue`](../packages/harness/src/harnessPage.vue) 现有结构上平滑扩展：

1. **首页空态（未打开工作区时）**：主按钮 `[打开项目文件夹]` 旁并列新增次主按钮 **`[连接远程 VPS]`**；下方最近工程列表中同步工程带 `☁ <hostAlias>` 标记。
2. **顶栏扩展**：
   - 左上角 `projectSelect` 统一呈现普通本地工程与带 `☁` 同步徽标的本地同步工程；
   - 右上角在现有「工程记忆」图标旁新增 **`「远程终端（VPS）」`** 切换按钮（带在线连接数/活跃同步小点）；若当前工作区绑定了某台未连接的 VPS，顶栏中间显示轻胶囊 `[连接 <hostAlias>]`。
3. **右侧统一可调宽侧边栏**（替代原有单一 `harnessMemorySide`，支持拖拽边缘调宽与一键半屏/全屏放大）：
   - 顶部分段 Tab：**`工程记忆` · `远程终端` · `远端文件`**；
   - **`远程终端` Tab**：
     - 顶部主机选择器 + 新建/管理主机入口 + 多终端 Tab 栏（如 `claude`、`codex`、`shell`、`+ 新建终端`）；
     - 顶部关联状态条：绿色显示当前双向同步关系 + `[在左侧 Harness 打开]` / `[打开文件夹]` / `[暂停/设置同步]` / `[端口转发 -L]`；未绑定时显示中性提示条 + `[同步当前目录到本地]`；
     - 主画布：`xterm.js` 真彩色终端（强制禁用 OSC 52 剪贴板读取、禁用非 `http(s)` 超链接协议；当 Harness 操控中时顶部浮现柔和状态条支持一键/任意键人工接管）。
   - **`远端文件` Tab**：SFTP 目录树 + 路径面包屑 + 原生文件拖入上传/下载 + 右键「同步此目录到本地工作区」「切换为排除/强制同步」。
4. **弹窗引导流**：
   - **新增/编辑 VPS 主机弹窗**：主机别名、地址、端口、用户名、认证方式（本机密钥路径 / 导入私钥 / 密码）、可选跳板机与默认目录；提交时凭据直交本机 Rust 写入系统钥匙串，再次打开仅显示「已保存在系统钥匙串（点击替换）」。
   - **首次连接指纹确认弹窗**：展示服务器公钥算法与 SHA-256 指纹，确认后写入 `knownHosts.json`；指纹变更时弹出红色高危告警强阻断连接。
   - **`tmux` 持久会话配置确认弹窗**：按 §4.3 展示透明配置明细或安装命令，确认后执行。
   - **开启同步本地弹窗**：按 §3.2 选择落点（方式 A 独立目录 / 方式 B 绑定当前工作区）、三档过滤模式与冲突初始化方向。

### 6.2 `HarnessHost` 契约演进（`harnessHostVersion`: `2 → 3`）

- 严格遵守模块隔离红线（`packages/harness` 绝不直接导入 `apps/*` 或绕过宿主契约）；
- `@coda/contracts/desktop` 的 `harnessHostVersion` 由 `2` 升至 `3`（同步更新 `crates/codaHarness/src/lib.rs` 中 `harnessSpec.expectedHostVersion = 3`），防止旧版未同步签名包误加载；
- `packages/harness/src/host.ts` 的 `HarnessHost` 扩展受控 `remote` 能力桥（或复用宿主 `apiBaseUrl` 授权请求辅助），封装主机管理、终端流订阅、SFTP 拖拽传输、同步控制与系统文件管理器打开（`revealInFileManager`）；
- `@coda/harness` 仅在桌面构建与按需模块包中引入 `xterm` 前端依赖，线上 Web（`--mode web`）继续映射到 `harnessUnavailable.ts`，零体积增量。

---

## 7. 原生工具契约、路由清单与宿主登记（`H-D12`）

### 7.1 `harnessRemote` 原生工具契约与 `reviewToolCall()` 分级

全部远端操控工具由 `crates/codaHarness` 实现执行内核、由 `crates/codaRuntime` 注册进 `ToolCatalog`，工具名严格遵循全仓小驼峰规范。

**动态上下文按需暴露原则**：仅当当前会话位于 **本机桌面 Harness（`surface == "harness" && localOwner && localClient`）** 且宿主存在至少一台已配置或已连接 VPS 时才向该回合暴露本组工具（普通纯本地会话与 Coda Bot 日常闲聊零额外 Token 开销；严禁在非本机、配对设备、跨端接力或对外 MCP 默认暴露，避免跨设备遥控跳板风险）。

| 工具名 | 核心职责 | 关键入参 / 输出 | `reviewToolCall()` 风险分级 |
| --- | --- | --- | --- |
| `vpsListSessions` | 列出当前已连接的 VPS 主机、打开的终端 Tab（含 `terminalId`、标题、尺寸、是否人工接管中）及本地同步绑定状态（不含任何凭据） | 无敏感入参；返回主机摘要、终端列表与绑定路径对照 | 只读（自动放行） |
| `vpsTerminalSnapshot` | 读取指定侧边栏真实终端的 `vt100` 渲染画面 | `terminalId`、`scrollbackLines?`（上限 200）；返回干净二维文本画面、光标坐标 `(row, col)`、`cols×rows`、`frameSeq` 与是否 `humanActive` | 只读（自动放行） |
| `vpsTerminalSend` | 向指定侧边栏真实 TUI 发送文本、粘贴块或语义按键序列（支持在真实终端里操作 Claude Code / Codex） | `terminalId`、`actions: Array<{ text?, paste?, key?, repeat? }>`；受真人防撞检查，返回发送后最新 `frameSeq` | 远端终端输入（走 `reviewToolCall()` 审查；默认自动模式下可平滑放行或由用户设为逐次确认，受限模式强制弹卡） |
| `vpsTerminalWait` | 零轮询等待指定终端画面稳定或命中目标文本/正则 | `terminalId`、`quietMs?`（默认 1500）、`matchPattern?`、`timeoutMs?`（上限 60000）；支持 `CancellationToken` 随时取消，返回触发原因与最新屏幕快照 | 只读等待（自动放行，受挂钟超时与取消保护） |
| `vpsExec` | 经同一 SSH 连接非交互执行结构化命令（适合快速探测环境、查远端 `git status` 或启动检查，不干扰侧边栏 TUI） | `hostId`、`command`、`cwd?`、`timeoutMs?`；返回脱敏截断的 `stdout`、`stderr` 与 `exitCode` | 远端命令执行（同 `shell` 审查分级，经 `reviewToolCall()` 审查，消费一次性 `ApprovedCall`） |
| `vpsSyncStatus` | 查询指定绑定或当前工作区的同步状态、待传队列、熔断告警与冲突文件清单 | `bindingId?` / `directory?`；返回同步态、上次同步时间与冲突路径列表 | 只读（自动放行） |
| `vpsSyncTrigger` | 触发一次即时双端同步检查并等待当前变更落盘，便于本地 Harness 确认远端代码已完整回流后再跑本地构建测试 | `bindingId?` / `directory?`、`waitSettled?`、`timeoutMs?` | 同步协调（按工作区写入语义过审；存在未决冲突时直接返回冲突清单而不覆写） |

### 7.2 原生路由分区草案（`/api/harness/remote/*`）

全部新增路由统一挂在 `/api/harness/remote/*` 下（落入 `coda_harness::isHarnessRoutePath` 判定域，保证非 Harness 独立 App 完整裁剪），全部复用 `guard::devicePolicy` + `guard::localClient` + `caller.localOwner`（配对设备与接力请求一律返回 `403`）及 `{ code, data, message }` 信封：

- **主机与凭据管理**：
  - `GET /api/harness/remote/hosts`、`POST /api/harness/remote/hosts`、`PATCH /api/harness/remote/hosts/:hostId`、`DELETE /api/harness/remote/hosts/:hostId`
  - `POST /api/harness/remote/hosts/:hostId/connect`（含首次指纹校验返回 `HOST_KEY_UNTRUSTED` 与确认携带指纹重连）、`POST /api/harness/remote/hosts/:hostId/disconnect`
  - `GET /api/harness/remote/hosts/:hostId/probe`（只读探测 OS/架构、`tmux` 状态与受管会话列表）
- **真实终端与持久会话**：
  - `GET /api/harness/remote/terminals`、`POST /api/harness/remote/terminals`（支持指定 `persistence: "tmux" | "plain"` 与 `attachSession?`）、`DELETE /api/harness/remote/terminals/:terminalId`（区分 `mode: "detach" | "kill"`）
  - `GET /api/harness/remote/terminals/:terminalId/stream`（`Out::Raw` 本机回环 SSE 实时 PTY 字节流）
  - `POST /api/harness/remote/terminals/:terminalId/input`、`POST /api/harness/remote/terminals/:terminalId/resize`、`POST /api/harness/remote/terminals/:terminalId/takeover`（切换人工接管锁定态）
- **SFTP 文件浏览与端口转发**：
  - `GET /api/harness/remote/hosts/:hostId/files`、`POST .../files/upload`、`GET .../files/download`、`POST .../files/mkdir`、`DELETE .../files`
  - `GET /api/harness/remote/hosts/:hostId/forwards`、`POST .../forwards`（仅 `-L` 本地回环正向转发）、`DELETE .../forwards/:forwardId`
- **本地双向镜像同步**：
  - `GET /api/harness/remote/sync/bindings`、`POST .../sync/preflight`（方式 B 绑定前双边差异预检）、`POST .../sync/bindings`、`PATCH .../sync/bindings/:bindingId`、`DELETE .../sync/bindings/:bindingId`
  - `POST .../sync/bindings/:bindingId/{pause,resume,trigger,resolveBurst,resolveConflict}`
  - `GET /api/harness/remote/sync/events`（SSE 推送同步进度、熔断告警与冲突状态给前端）

### 7.3 实施阶段完整宿主登记清单（对齐白皮书 §2.5、§3.4、§6.1）

H1–H2 实施时必须同步闭合以下全部登记点：

| 登记位置 | 要求 | 说明 |
| --- | --- | --- |
| `crates/codaHarness` 与 `crates/codaRuntime/src/routes/harnessRemote/` | **必须** | 仅在 `harness` feature 启用时编译与挂载，非 Harness 独立 App `--no-default-features` 零残留 |
| `crates/codaRuntime/src/routes/mod.rs` 与 `packages/contracts/frontendApi.json` | **必须** | 全部 `/api/harness/remote/*` 路由纳入 `Route::lookup` 与 C4 `frontendApi.json` 并通过 `validate:inventory` |
| `crates/codaRuntime/src/builtinTools/` 与 `registry/tools.rs` | **必须** | 注册 `harnessRemote` 7 个原生小驼峰工具规格与执行器，消费一次性 `ApprovedCall` 并响应 `CancellationToken` |
| `packages/bot/src/index.ts`（`reviewToolCall`、`builtinToolPlugins`） | **必须** | 逐项登记 7 个工具的审查策略与只读/可控分级，重编 `crates/codaPluginHost` 同步内嵌策略 |
| `apps/desktop/web/src/components/bot/botToolLabels.ts` | **必须** | 为 7 个工具登记 `[动词, 宾语]` 对话进度行标签 |
| `packages/contracts/src/desktop.ts`、`crates/codaHarness/src/lib.rs`、`apps/desktop/web/src/lib/harness.ts` | **必须** | `harnessHostVersion` 同步由 `2` 升至 `3`，更新 `HarnessHost` 契约与宿主实现 |
| 相关文档（`docs/productFamily.md`、`docs/projectMap.md`、`crates/codaHarness/readme.md`、`packages/harness/readme.md`、`crates/codaRuntime/readme.md`） | **必须** | 随每个里程碑落地实时更新现状与已知限制 |

---

## 8. 单向隔离安全架构与红线清单（`H-D10`）

本立项的隔离目标明确：**允许本地 Coda Harness 同时操作本地与远端，但远端 VPS 及其内部的任何进程/CLI Agent 绝不可读取、探测或跨设备控制本地电脑**。针对 6 类潜在逃逸路径建立纵深防御：

| 威胁向量 | 潜在攻击场景 | 硬性防御措施 |
| --- | --- | --- |
| **1. SSH 反向通道与密钥窃取** | 远端恶意进程盗用本机 SSH Agent 私钥，或借 `-R` 访问本机 Coda 回环网关、对外 MCP、Ollama/Magpie 服务 | `russh` 客户端底层**不注册** Agent Forwarding（`-A`）、Remote Port Forwarding（`-R`）与 X11 转发处理器；仅支持本机 `127.0.0.1` 正向 `-L` 转发；SSH 凭据全入 `codaCore` 系统钥匙串，明文不出 Rust，钥匙串故障直接报错不降级 |
| **2. 中间人劫持（MITM）** | 假冒 VPS 主机窃取登录口令或篡改同步源码 | 强制校验 `knownHosts.json` 主机公钥指纹；首次连接必须人工核对确认，指纹变更直接硬阻断 |
| **3. 终端转义序列反控** | 远端输出伪造 OSC 52 窃取/投毒本机剪贴板，或借 OSC 8 / 终端应答序列（DA/DSR）触发本机协议或伪造键盘输入 | 侧边栏 `xterm.js` 禁用 OSC 52 剪贴板自动读写（复制仅走用户显式选中/快捷键）、超链接白名单仅限 `http://` / `https://`、严格限制危险控制序列响应 |
| **4. 同步目录逃逸与 Git 钩子投毒** | VPS 在仓库里写入指向本机 `~/.ssh` 的 symlink，或写入恶意 `.git/hooks/post-checkout` / `.git/config` 的 `core.fsmonitor`，同步回本地后触发本机代码执行 | 同步层严限绑定目录边界，**拒绝创建指向同步根外部的 symlink**；硬性屏蔽 `.git/hooks/*` 并对 `.git/config` 危险执行项做过滤/阻断；所有本地落盘走 `WriteQueue` 原子写与跨平台非法文件名核验 |
| **5. 跨设备/接力越权跳板** | 配对设备、局域网访客或外部接力会话调用本机已连上的 VPS | 所有 `/api/harness/remote/*` 路由与 `harnessRemote` 工具硬性校验 `RequestSource::Local && localOwner && localClient`，非本机一律返回 `403`，默认不暴露至对外 `/mcp` |
| **6. Prompt Injection 借本地 Harness 反控本机** | 远端终端输出或代码注释隐藏恶意指令，诱导同时拥有本机工具的本地 Harness 执行危险本机 shell 命令或外传本机敏感文件 | ① 工具命名与审批卡片明确区分「本机」与「远端」执行域；② 本地 `shell` 与 `files` 写操作持续受 `reviewToolCall()` 审查保护；③ 提供可选**单向安全护栏开关**（开启后，回合内一旦读取过 `vpsTerminalSnapshot` / `vpsExec` 等远端不可信输出，本回合后续触发高危本地命令或工作区外操作时强制弹窗人工确认） |

**工程纪律红线（对齐 `AGENTS.md` 与白皮书 §6.3）**：
- **不新增测试模块**：H1–H3 实施期间严禁新增 `.test.ts`、`.spec.ts`、`check*.ts` 等测试或自检文件，不引入测试框架；验证通过显式 `bun run typecheck`、`cargo check/clippy --workspace --locked` 与独立 `CODA_DEV_ROOT` 实机运行完成（改动涉及跨平台依赖与打包时在 Windows x64 与 macOS arm64 双端实测）。
- **多语言边界**：新增文案默认使用简体中文，未经用户明确要求不自行翻译其他语言或改造多语言模块。
- **公开仓库边界**：代码、注释与文档中严禁写入任何真实主机别名、IP、本机路径或凭据标识。

---

## 9. 分阶段实施路线（H0 → H3）与验收标准

### 9.1 分期里程碑

| 阶段 | 核心交付范围 | 开工条件 | 验收标准 |
| --- | --- | --- | --- |
| **H0（立项定稿）** | 本文档（[`docs/harnessRemoteDesign.md`](./harnessRemoteDesign.md)）定稿，并同步登记至 [`docs/docMap.md`](./docMap.md)、[`docs/readme.md`](./readme.md)、[`docs/productFamily.md`](./productFamily.md)、[`crates/codaHarness/readme.md`](../crates/codaHarness/readme.md) 与 [`packages/harness/readme.md`](../packages/harness/readme.md) | 用户确认 `H-D1`～`H-D12` 立项范围 | 立项文档与全仓文档索引同步完成，0 断链、0 规则冲突（2026-12-05 已完成） |
| **H1a（纯 Rust SSH 引擎与真实 TUI 侧边栏）** | ① `crates/codaHarness` 实现 `russh` 连接池、`known_hosts` 指纹校验、`codaCore::Vault` 钥匙串凭据存储、只读环境探针与独立 `tmux -L coda-harness` 持久化；<br>② 实现 `PtyHub`（SSE 下行 + `POST` 上行/resize + `vt100` 双消费状态机）与 `/api/harness/remote/{hosts,terminals}/*` 路由（含 C4 清单）；<br>③ `@coda/harness` 升级 `HarnessHost` v3，落地空态 `[连接远程 VPS]`、统一右侧边栏多 Tab `xterm.js` 真实 TUI、`tmux` 首次配置确认弹窗及跨工作区连接保活 | H0 完成；工作树无冲突未提交改动 | macOS arm64 与 Windows x64 编译通过；在实机连上远端 Linux VPS 流畅运行 `claude` / `codex` 真彩色 TUI；断网/切工作区后重连秒恢复 `tmux` 画面；核验无 `-A`/`-R`/OSC 52 泄漏、明文凭据不出 Rust、配对/非本机请求返回 `403` |
| **H1b（本地 Harness 真实操控 TUI 闭环）** | ① 在 `crates/codaHarness` 与 `crates/codaRuntime` 实现并登记 `vpsListSessions`、`vpsTerminalSnapshot`、`vpsTerminalSend`（bracketed paste + 语义按键）、`vpsTerminalWait`、`vpsExec` 5 个原生工具及 `reviewToolCall()` / `botToolLabels`；<br>② 落地真人敲键自动让权防撞、侧边栏「Harness 操控中 · 点击接管」状态条与可选远端输出污点强确认护栏 | H1a 完成 | 本地 Harness 在同一真实 TUI 侧边栏里成功向远端 Claude Code / Codex 粘贴多行指令、识别选项菜单并交互推进，真人按键可瞬间接管不打架，全部调用走通 `reviewToolCall()` 与取消超时保护 |
| **H2（零驱动双向实时本地镜像同步 & SFTP 文件栏）** | ① `crates/codaHarness` 落地 `SyncEngine`（首次流式拉取加速、`notify` + 远端轻探测、`state.db` 三方基准冲突检测、安全底线硬过滤、突发文件数/体积熔断弹窗）；<br>② 落地方式 A/B 同步落点与首次绑定三选一防覆写弹窗、三档过滤开关（`.gitignore` / 全量 / 自定义）、顶栏 `☁` 同步工程统一纳管与 `[在左侧 Harness 打开]` 快捷跳转；<br>③ 补齐 `vpsSyncStatus` / `vpsSyncTrigger` 工具、侧边栏 SFTP 拖拽文件栏与按需 `-L` 正向端口转发 | H1b 完成 | macOS 与 Windows 双端实测零驱动同步大仓，源码双向秒级互通且本机可原生满速构建安装测试；拖入图片/文件秒同步至 VPS；本地 Harness 可直接切入同步目录接力开发；双边并发改同一文件触发冲突保留不丢数据；验证 `.git/hooks` 与目录外 symlink 拦截生效 |
| **H3（按需增强与生态深化）** | 可选 macOS 纯 Rust 回环 NFSv3 零驱动轻量挂盘（仅浏览/拖文件、`noexec`）与 Windows 探测 WinFsp 可选挂盘；SSH `ProxyJump` 多跳与 `~/.ssh/config` 导入向导；远端 `git diff` 独立审阅视图；衔接 M6 独立 `Coda Harness` 桌面 App 正式发布验收 | H2 稳定运行并按实际使用反馈触发 | 增强能力按需开启、不抬高零驱动主链路门槛，且不破坏任何 `H-D10` 单向隔离红线 |

### 9.2 后续实施时须同步更新的现行文档清单

当 H1a–H2 逐步进入源码实施阶段时，须随对应阶段提交同步更新：
- [`AGENTS.md`](../AGENTS.md)：「模块边界 · 工作台、Harness 与 Science 模块包」与「文件、数据与凭据」（补充 Harness 远程 SSH 凭据与同步目录隔离红线）。
- [`docs/productFamily.md`](./productFamily.md)：§4.4（Coda Harness 现状与目标）、§5（代码归属表更新 `crates/codaHarness` 职责）与 §7（更新 H1–H2 进度状态）。
- [`docs/projectMap.md`](./projectMap.md) 与 [`docs/developerWhitepaper.md`](./developerWhitepaper.md) §2.2：同步 `coda-harness` 新增依赖与原生路由计数。
- [`crates/codaHarness/readme.md`](../crates/codaHarness/readme.md)、[`crates/codaRuntime/readme.md`](../crates/codaRuntime/readme.md) 与 [`packages/harness/readme.md`](../packages/harness/readme.md)：同步公开模块、路由、工具与 `harnessHostVersion = 3` 契约说明。
