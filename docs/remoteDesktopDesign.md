# Coda Bot 宿主机桌面远程控制立项设计

> 状态（2026-12-07）：**RD0.2 设计已合入 `dev`；RD1a（常驻）与 RD1b（Windows 局域网仅查看）已在立项分支实现待验收，RD1c–RD5 未启动（严格按 §1.4 止损判据待维护者拍板）**。主轴为「在现有账号接力之上自研宿主机桌面远控」，视频流分「本地直连 / 自建服务器」两种方案；已按 2026-12-07 独立评审补上查看端设备身份（`RD-D15`）、构建档归属（`RD-D16`）、信令待确认与查看端候选、可度量的延迟验收，并把 RD1 拆为 RD1a–RD1d，先做仅查看；第二轮源码复核后补上事件流心跳与建连后改走 DataChannel、双向指纹固定与 PIN 参数、Android 构建不链接媒体 crate（处理记录见 §13）。维护者已于 2026-12-07 拍板 §11 A 组：立项并严格按 §1.4 止损，决策 `RD-D1`～`RD-D16` 定稿；B 组在对应阶段开工前确定。RD1a（无窗仅托盘启动、三平台开机自启、睡眠唤醒与切网快速重连）与 RD1b（Windows 局域网仅查看：`crates/codaRemoteDesktop` DXGI/GDI + MF H.264 硬编 + `str0m` WebRTC 独立工作进程、系统钥匙串宿主机 DTLS 证书与双向指纹固定、14 条 `/api/remoteDesktop/*` 控制面路由与 20 s 心跳 NDJSON 事件流、查看器/统计浮层/宿主机确认窗/提示条/设备互联远控分区，且仅在桌面 `product-bot` 档链接、Android 与独立 App 档均零链接）已在 `plan/remoteDesktop` 完成实现、多轮只读代码审查与 Windows 临时副本实机验证（含硬件 H.264 探测、403 守卫、默认关闭、钥匙串证书、`pending` 秒回 + 20 s 心跳 + 单流替换、`str0m` Answer + `abs-capture-time` + 篡改指纹 403 拒连、worker 崩溃隔离与 30 天信任设备）；待维护者在自有局域网环境实测拍屏法 1080p60 P50 ≤ 80 ms、静止 0 fps 观感、已登录休眠唤醒 10 s 恢复及 Android 目标回归，其中 RD1b 合入 `dev` 排在 F1/G1 之后，RD1c 及之后未经维护者明确指示不开工。
> 权威边界：全仓通用红线与立项分支流程服从 [`AGENTS.md`](../AGENTS.md)，客户端单 Rust 宿主、凭据隔离与跨语言契约服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md)，原生内置工具与构建链服从 [`docs/nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md)，账号接力、内网直连与设备互联服从 [`docs/crossDeviceHandoff.md`](./crossDeviceHandoff.md)，前端视觉与交互服从 [`docs/designSystem.md`](./designSystem.md)。远程 VPS 终端与 TUI 归 [`docs/harnessRemoteDesign.md`](./harnessRemoteDesign.md)，与本立项互不重叠。

---

## 1. 立项定位

### 1.1 目标

把现有跨端接力从「打开宿主机上的项目继续操作」推进到**完整远程控制宿主机桌面**：在任意一台登录同账号的设备上，像坐在宿主机前一样查看并操作它的整个图形桌面，包括任意软件、系统弹窗、登录验证与复杂 GUI。

体验对标成熟远控软件的日常使用：低延迟、文字清晰、键鼠与快捷键顺手、剪贴板与文件互通。但完全基于本仓库自有代码与现有账号接力体系，不依赖、不捆绑任何第三方远控软件。

### 1.2 端与角色

| 角色 | 平台 | 说明 |
| --- | --- | --- |
| **被控端（宿主机）** | 桌面版 Coda Bot：Windows x64、macOS arm64 首发；Linux x64（先 X11 后 Wayland）后续 | 采集、编码、输入注入都在宿主机本机完成 |
| **查看端（控制端）** | 桌面版 Coda Bot（三平台）、Android App、iOS 轻客户端、线上 Web 浏览器接力 | 解码与渲染用各端 WebView / 浏览器内置的 WebRTC，不另写解码器 |

Android 与 iOS **只做查看端**：Android 宿主固定为 `Platform::Phone` + `chatOnly`，不执行工具；移动系统也不允许常规应用被全局远控（采集需 MediaProjection 逐次授权，注入需无障碍服务且受商店政策限制）。

### 1.3 与现有能力的关系

| 现有能力 | 本立项如何使用 |
| --- | --- |
| 账号接力 `apps/relay`（Cloudflare Worker，每账号一个 `RelayAccount` Durable Object；只有桌面持有 WebSocket，其余端是经转发的 HTTP 客户端） | 只承载**会话控制与 WebRTC 信令**：作为宿主机上的普通 `/api/remoteDesktop/*` 路由经现有请求转发。**不改中继协议，不承载视频流** |
| 内网直连（`transport: "lan"`，默认端口 `43124`，`lanTls` 证书固定） | 同一内网时信令走内网直连；媒体走 WebRTC 局域网候选 |
| 浏览器画面推流（`crates/codaRuntime/src/executors/browser/session.rs` 与 `/api/browser/stream`） | 借鉴其「按订阅启停、只保留最新帧、NDJSON 事件流」的模式，用于建连阶段的会话事件流；不用它的 JPEG 通道传主视频流 |
| 长请求保活（`crates/codaRuntime/src/routes/ai/mediaRoutes.rs` 同步媒体生成：`tokio::time::interval` 每 20 秒写一次保活字节，`MissedTickBehavior::Delay`） | 会话事件流照此每 20 秒写心跳帧，防止经中继的长流因无字节被边缘断开（§3.2） |
| `crates/codaCore/src/desktopAccount/relayAgent.rs`（2→15 s 退避、25 s ping / 65 s pong 超时、`loopWake`） | RD1a 补无窗常驻、开机自启，以及睡眠唤醒和网络变化时即刻重连（托盘已在 `apps/desktop/shell/src/window.rs` 提供） |
| 接力来源标识（`crates/codaRuntime/src/routes/mobileLink/runtime.rs` 的 `handleCloudRelayInbound` / `handleLanRelayInbound`，均以 `RequestSource::Relay("<tenant>:<userId>")` 分发） | 只能证明「同一账号」，**不能区分是哪台查看端**。中继只清除客户端传入的 `x-coda-user` 与 `x-coda-relay-device`，其余 `x-coda-*` 头（含 `x-coda-client-id`、`x-coda-client-name`）原样转发（`apps/relay/src/relayAccount.ts` 的 `forward`），属于可伪造的自报信息。查看端身份因此另行绑定到 DTLS 证书指纹（`RD-D15`、§7.1） |
| `crates/codaCore/src/credentials.rs`（系统钥匙串） | 保存自建服务器的 TURN 共享密钥、无人值守 PIN 的派生值与宿主机持久 DTLS 证书私钥，明文不出 Rust |
| `crates/codaRuntime/src/routes/guard.rs`（`relayLocalOnly` / `pairedLocalOnly`；`strictLocal`） | 登记远控路由的来源边界（§7.2） |
| `crates/codaRuntime/src/docExtract.rs` 隐藏参数工作进程 + `crates/codaCore/src/supervisor/processGroup.rs` | 媒体工作进程沿用同一套启动与回收方式 |
| Harness 人机同控（`crates/codaHarness/src/remote/terminal.rs` 的控制权持有者与租约） | RD5 做 Agent 桌面操控时照搬其控制权模式 |

### 1.4 成功判据与取舍

这是成熟远控软件量级的自研工程（两平台采集、编码、WebRTC、输入注入，之后还有 TURN、键位映射与文件传输），投入远超现有接力。因此按「先验证需求、再加投入」推进，每段都有止损点：

| 节点 | 成功判据 | 未达成时 |
| --- | --- | --- |
| RD1b（Windows 局域网仅查看） | 维护者在自有环境日常使用中确认：接力页面之外，确实需要「看到宿主机整个桌面」（长任务进度、系统与第三方软件弹窗、Agent 无法代看的界面）；达到 §5.1 的 RD1 门槛 | 停在仅查看，不进入 RD1c 及之后；仅查看本身也可作为 RD5 Agent 桌面工具的采集基础 |
| RD1c（键鼠控制） | 能在查看端完成 Agent 无法代劳、必须由人亲手完成的操作：登录验证、验证码、系统授权弹窗、复杂 GUI | 保留仅查看，键鼠控制不开放 |
| RD2 及之后 | 跨网可用，且维护者确认值得承担 TURN、映射、文件传输等周边工作量 | 只保留局域网能力 |

**为何不只做「仅查看 + Agent 操作」**：Agent 可以代做大量 GUI 操作（RD5 复用同一管线），但登录验证、验证码和系统授权这类操作按 `AGENTS.md`「权限审查」本就要求主人亲自确认，Agent 不能也不应代劳；仅查看看得到弹窗却处理不了。所以路线先做仅查看（RD1b）验证需求，确有必要才加键鼠控制（RD1c）。

**已拍板（维护者 2026-12-07，§11 A1）**：立项，严格按上表止损。RD1a（常驻、开机自启、唤醒重连）本身对接力有用，无条件推进；RD1b 跑通后按真实使用频次决定是否续投 RD1c 及之后，不因已投入而默认续做。

### 1.5 不做

- **自研内核或虚拟驱动**：键鼠驱动、虚拟显示器、虚拟声卡、隐私黑屏都需要驱动签名，还要与杀软对抗。
- **首版不穿透**：Windows UAC 安全桌面、锁屏与登录界面。这些需要 SYSTEM 服务，列入 RD5 的可选「服务模式」。
- **游戏串流级规格**：120/144 fps、HDR、手柄映射。
- **集成或唤起第三方远控软件**：原草案的 RustDesk / UU远程槽位降为 §11 B5 待确认，不进路线。
- **其他**：移动端作被控端；多人同时控制（首版只有一个控制者）。

---

## 2. 关键决策（已拍板，维护者 2026-12-07）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `RD-D1` | **许可与外部项目** | 本仓库 MIT。新增依赖只用 MIT / Apache-2.0 / BSD / ISC / Zlib，禁止引入或链接 GPL / AGPL 组件：x264、x265、GPL 构建的 FFmpeg、RustDesk、Sunshine 等。外部远控项目只参考公开协议与产品形态，不搬运代码。用户自建服务器上跑的 TURN 软件（如 coturn）属于用户自行部署的外部服务，不入库、不链接。 |
| `RD-D2` | **总体分层** | 分三层：<br>① **控制面** `codaRuntime::remoteDesktop`：会话、授权、信令、设置、审计；<br>② **媒体面**（独立工作进程）：采集、编码、WebRTC、输入注入、剪贴板、文件；<br>③ **查看端**：Vue 查看器 + 浏览器原生 WebRTC 解码。 |
| `RD-D3` | **传输协议** | 采用 WebRTC。查看端用 WebView / 浏览器内置实现，硬解、抖动缓冲、NAT 穿透、DTLS-SRTP 都是现成的。宿主机用 Rust sans-IO 实现 `str0m`（候选）。视频走 RTP，输入、光标、剪贴板与文件走 DataChannel。 |
| `RD-D4` | **两种服务器方案** | 视频流只走两条路：<br>① **方案 A 本地直连**：局域网 + 公网 STUN 打洞，不经任何中转；<br>② **方案 B 自建服务器中转**：用户 VPS 上的标准 TURN。<br>官方 Cloudflare 中继只做信令，不承载视频，见 §4。 |
| `RD-D5` | **信令** | 复用现有接力的请求转发，`apps/relay` 零改动。查看端 `POST /api/remoteDesktop/sessions` 提交 SDP offer 后宿主机**立即**返回会话 ID 与 `pending` 状态，不在宿主机确认期间挂起请求（中继对请求发完后 120 秒内没有响应头的请求返回 `504`）；确认结果、answer 与宿主机 ICE 候选经流式事件下发（同 `/api/browser/stream` 的 NDJSON 模式）；查看端 ICE 候选经 `POST /api/remoteDesktop/sessions/{id}/candidates` 单独提交。中继在响应头返回后即清除 120 秒计时、对响应体不再设时限，而边缘对长时间无字节的 HTTP 流会断开（Cloudflare 公开资料约 100 秒），长开的流也让 `RelayAccount` DO 无法休眠，因此：事件流每 20 秒写心跳帧；`control` 数据通道连通后查看端即关闭 HTTP 事件流，此后的宿主机通知全部改走已加密的数据通道，只有断线重连 / ICE restart 时才重开事件流。见 §3.2。 |
| `RD-D6` | **视频编码** | 优先硬件 H.264（全端可解）；查看端也支持时可协商 HEVC / AV1；没有可用硬编时用软件 VP9（libvpx 屏幕内容模式）兜底。统一采用低延迟参数，见 §5.4。 |
| `RD-D7` | **屏幕内容优化** | 变化驱动（静止 0 fps）、静止补清晰、光标分离本地绘制、按查看端视口编码与局部放大流、帧率随内容与带宽自适应，见 §5.5。 |
| `RD-D8` | **输入与快捷键** | 默认物理按键（扫描码）模式，可切文本模式（输入法上屏）。另有跨系统修饰键映射方案、桌面查看端系统组合键捕获、快捷键面板与自定义组合键/宏，以及移动端触控板模式与额外按键行，见 §6。 |
| `RD-D9` | **授权与安全** | 远控总开关默认关闭；只有同账号接力设备能发起，本地配对设备一律拒绝。账号令牌只证明「同一账号」，不证明「哪台查看端」，也不证明「哪台宿主机」，因此：<br>• 默认每次连接都要宿主机本机确认；<br>• 「信任此设备」绑定查看端的 DTLS 证书指纹（`RD-D15`），不绑定任何请求头；首次确认通过后查看端也记住宿主机的 DTLS 证书指纹（双向固定）；<br>• 「无人值守」= 已信任设备 + 第二因子（宿主机本机预设的 6–8 位 PIN），二者都须在宿主机本机开启；宿主机指纹与查看端记住的不符时直接拒绝，不发送任何 PIN 派生值。<br>宿主机常驻提示条，可一键断开。媒体用 DTLS-SRTP 端到端加密，中转服务器只见密文。见 §7。 |
| `RD-D10` | **进程隔离与资源** | 媒体面放在宿主可执行文件的隐藏参数工作进程里（沿用 `--coda-doc-extract-worker` 模式，由进程组 / Job 托管），无会话时不运行。显卡驱动或编码器崩溃只断开会话，不拖垮宿主。编码能力探测在短生命周期子进程里做，结果按「显卡 + 驱动版本」指纹缓存。 |
| `RD-D11` | **后台常驻** | 支持无窗（仅托盘）启动、三平台开机自启（macOS LaunchAgent、Windows 任务计划或 Run 键、Linux XDG autostart）。睡眠唤醒与网络变化时即刻触发 `RelayAgent` 重连。远控会话期间阻止宿主机休眠与息屏。常驻对接力本身也有价值，单独作为 RD1a。 |
| `RD-D12` | **平台优先级** | 被控端先 Windows（RD1b–RD1c），再 macOS（RD1d）；Linux 先 X11 后 Wayland（受 portal 授权弹窗与输入限制，见 §8）。 |
| `RD-D13` | **可观测** | 查看端提供统计浮层：路径、RTT、丢包、码率、帧率、编解码耗时，以及（栈支持时的）延迟估算；浮层数值只作参考，验收按 §5.1 的拍屏计时法。宿主机只记会话审计（账号、查看端证书指纹、自报设备名、时间、路径、时长、模式），不记录画面与键入内容。 |
| `RD-D14` | **Agent 复用（后期）** | RD5 让 Coda Bot `desktop` 内置工具复用同一采集与注入管线，约束如下：<br>• 工具声明 `requireConfirmation`，非主人与定时任务自动拒绝；<br>• 截图登记为回合污点源；<br>• 不进对外 `/mcp`；<br>• 人类物理输入即刻抢占（需系统级输入钩子）；<br>• 人类远控会话进行中时，Agent 桌面操作一律暂停。 |
| `RD-D15` | **设备身份（双向指纹固定）** | 每个查看端在本地持久保存一份 WebRTC 证书（`RTCPeerConnection.generateCertificate`，ECDSA P-256），每次建连复用；宿主机以「账号 `<tenant>:<userId>` + 查看端证书 SHA-256 指纹」作为信任键。宿主机同样持久化自己的 DTLS 证书（私钥存系统钥匙串，每次建连复用）；查看端在首次短码核对通过后，按「账号 + 宿主机设备」记住宿主机证书指纹。DTLS 握手证明双方各自持有证书私钥：宿主机在核对查看端指纹之前不采集、不推流、不接受输入；查看端在核对宿主机指纹之前不发送任何 PIN 派生值。宿主机证书丢失或重建时，所有查看端须重新经宿主机本机确认。`x-coda-client-id`、设备名等请求头只作展示，审计里标为「自报」。中继仍零改动。PAKE（如 SPAKE2）作为后续可选增强，不在首期范围。 |
| `RD-D16` | **构建档归属** | 首期只进 Coda Bot 构建档（`product-bot`）：控制面经 `coda-runtime` 新增 `remoteDesktop` feature 门控，媒体 crate `coda-remote-desktop` 作为 `coda-desktop` 的可选依赖，只由 `product-bot` 启用；独立 App（`product-work` / `product-harness` / `product-science`）不含远控，也不链接媒体 crate。`coda-desktop` 的 `default = ["product-bot"]` 且 Android 共用这个 crate，因此媒体 crate 只登记在 `target.'cfg(not(any(target_os = "android", target_os = "ios")))'.dependencies` 下，控制面模块同时加移动目标排除，Android / iOS 构建不引入远控代码。 |

---

## 3. 总体架构

### 3.1 组件与数据流

```mermaid
flowchart LR
  subgraph viewer["查看端：桌面 / Android / iOS / 浏览器"]
    V["远控查看器（Vue）<br/>RTCPeerConnection + video"]
  end
  subgraph cf["官方接力 apps/relay"]
    R["RelayAccount DO<br/>请求转发，协议不改"]
  end
  subgraph host["宿主机 Coda Bot"]
    C["codaRuntime::remoteDesktop<br/>会话 / 授权 / 信令 / 设置"]
    W["媒体工作进程<br/>采集 → 编码 → WebRTC<br/>输入注入 / 剪贴板 / 文件"]
    C <-->|"本机管道"| W
  end
  T[("方案 B：自建 TURN<br/>用户 VPS")]
  V -->|"信令：云端接力"| R
  R --> C
  V -->|"信令：内网直连"| C
  V <-.->|"方案 A：WebRTC 直连（局域网 / 打洞）"| W
  V <-.->|"方案 B：中转（只见密文）"| T
  T <-.-> W
```

### 3.2 会话建立流程

1. **查询状态**：查看端在设备列表（`relayDialog.vue` / 设置「设备互联」）里对在线宿主机点「远程控制」，先 `GET /api/remoteDesktop/status`。返回内容：宿主机开关状态、能力（编码器、显示器列表、平台限制）、选路策略，以及本次可用的 ICE 服务器（STUN 地址与自建 TURN 的会话级短期凭据）。
2. **提交 offer**：查看端用本端持久证书（`RD-D15`）创建 `RTCPeerConnection`，添加只收不发的视频 transceiver 与数据通道（§6.1），再 `POST /api/remoteDesktop/sessions`，提交 offer（其中含查看端 DTLS 指纹）、视口尺寸与 DPR、请求的模式（仅查看 / 控制）。宿主机按 §7 校验来源后**立即**返回会话 ID、`pending` 与宿主机证书指纹，不挂起这次请求。
3. **订阅事件**：查看端随即打开 `GET /api/remoteDesktop/sessions/{id}/events`（NDJSON 流，响应头立即返回，不受中继 120 秒响应头时限影响），建连阶段的确认结果、answer、宿主机 ICE 候选、选路结果与失败原因经这条流下发。中继在响应头返回后不再对响应体计时，而边缘会断开长时间无字节的流（Cloudflare 公开资料约 100 秒），因此宿主机每 20 秒写一行心跳帧（`{"type":"heartbeat"}`，写法同 `mediaRoutes.rs` 的 20 秒保活）；查看端超过 45 秒未收到任何字节即判定断流并重开。这条流只在建连与恢复期间存在，不长开（见第 6、7 步）。
4. **宿主机确认**：offer 中的指纹不在信任记录里时，宿主机在本机弹出确认（允许 / 拒绝 / 信任此设备），同时在两端显示由**两端** DTLS 证书指纹（查看端指纹取自 offer，宿主机指纹取自宿主机持久证书、随 `pending` 响应返回，之后 answer 与 DTLS 握手中的宿主机指纹都须与之一致）共同派生的短码供主人核对，任一端指纹被篡改都会使两端短码不一致；确认限时 60 秒，超时按拒绝。同一时刻只保留一个待确认请求，确认请求按账号限频，防止拿到账号令牌的一方刷弹窗。宿主机无窗常驻时由外壳在本机拉起确认窗口。结果经事件流下发 `confirmed` / `rejected`。
5. **应答与候选**：确认通过（或指纹已受信任）后，宿主机启动或复用媒体工作进程，由工作进程以宿主机持久证书生成 answer 经事件流下发，宿主机候选随后逐条下发；查看端自己的候选经 `POST /api/remoteDesktop/sessions/{id}/candidates`（可批量）提交。
6. **建立连接**：ICE 按「局域网 → STUN 直连 → 自建 TURN」的优先级连通。DTLS 握手完成后双向核对指纹：宿主机核对查看端证书指纹与 offer 及信任记录一致；查看端核对宿主机证书指纹与 answer 一致，已记住过该宿主机的还须与记住的指纹一致，首次核对短码通过的则在此时记住。无人值守会话还须在 `control` 数据通道上通过 PIN 校验（§7.1），查看端只在宿主机指纹核对通过后才计算并发送 PIN 证明。全部通过后才开始采集与推流。`control` 数据通道连通后查看端即关闭 HTTP 事件流，此后显示器变化、权限缺失、模式切换与断开原因等宿主机通知全部经已加密的 `control` 通道下发，中继上不再保留这次会话的长连接，`RelayAccount` DO 可照常休眠。
7. **断线恢复**：网络切换或连通失败时，由查看端在同一会话上发起 ICE restart：先 `POST /api/remoteDesktop/sessions/{id}/offer` 重新提交 offer（宿主机校验两端证书指纹不变后清空旧事件缓冲，不重复确认），再重开事件流接收新的 answer 与候选，`control` 通道恢复后再次关闭事件流；超时仍无法恢复就结束会话，并提示原因与排查建议。
8. **会话结束**：任一方断开（查看端经 `control` 通道通知，或 `DELETE /api/remoteDesktop/sessions/{id}`）、宿主机一键断开（数据通道可用时经 `control` 通道告知原因）、空闲超时或令牌失效，都会结束会话。工作进程先释放该会话按下的全部键与鼠标按钮，再停止采集；没有会话时工作进程退出。

### 3.3 目录与落点（规划）

| 层 | 位置 | 职责 |
| --- | --- | --- |
| 控制面 | `crates/codaRuntime/src/remoteDesktop/` + `crates/codaRuntime/src/routes/remoteDesktop.rs` | 会话管理、授权与确认、信令转交、设置、审计；`/api/remoteDesktop/*` 路由 |
| 媒体面 | 新 crate `crates/codaRemoteDesktop`（包名 `coda-remote-desktop`），由 `coda-desktop` 以隐藏参数 `--coda-remote-desktop-worker` 启动 | 重依赖（WebRTC、各平台采集与编码 API）只进这个 crate，不拖慢 `codaRuntime` 的编译；内部按平台 `cfg` 拆出 `capture/`、`encode/`、`input/`、`clipboard/` |
| 常驻 | `apps/desktop/shell/src/window.rs`（托盘、无窗启动、开机自启）、`relayAgent.rs`（唤醒与网络变化重连） | 宿主机随时在线 |
| 查看端 | `apps/desktop/web/src/components/remoteDesktop/`：查看器、工具栏、快捷键面板、统计浮层 | 桌面端以独立窗口打开，便于全屏与捕获系统键；Web 与移动端整页打开 |
| 设置 | 设置「设备互联」（`settings/panels/deviceLink.vue`）新增「远程控制」分区，内容多时拆成独立面板 | 总开关、确认策略、信任设备、选路策略、自建服务器、画质与键位方案、会话审计 |
| 中继 | `apps/relay` | 不改动 |
| 构建档 | `apps/desktop/shell/Cargo.toml` 的 `product-bot`；`crates/codaRuntime/Cargo.toml` 新增 `remoteDesktop` feature | 按 `RD-D16`：`coda-remote-desktop = { optional = true }` 只登记在 `[target.'cfg(not(any(target_os = "android", target_os = "ios")))'.dependencies]`，由 `product-bot` 以 `dep:coda-remote-desktop` 与 `coda-runtime/remoteDesktop` 启用；`crates/codaRuntime/src/lib.rs` 以 `#[cfg(all(feature = "remoteDesktop", not(any(target_os = "android", target_os = "ios"))))]` 声明控制面模块。Android 默认构建同样启用 `product-bot`，但不链接媒体 crate、不注册远控路由；独立 App 不含 |

---

## 4. 服务器方案：本地直连与自建服务器

### 4.1 方案 A：本地直连（默认，不经中转）

- **局域网**：宿主机公布真实局域网地址候选。查看端浏览器出于隐私，会把自己的本地地址混淆成 mDNS `.local` 候选，宿主机不必解析：查看端会主动探测宿主机候选，宿主机从入站的连通性检查里学到对端反射候选，就能连通。
- **跨网打洞**：双方经 STUN 取得公网映射地址后直接用 UDP 连通。STUN 只交换地址，不经手画面。STUN 服务器可以用自建服务器（方案 B 的 TURN 同时提供 STUN），也可以用公共 STUN。
- **公共 STUN 默认值（已拍板，§11 A4）**：默认内置一组可关闭的公共 STUN（如 `stun.cloudflare.com:3478`）。设置页写明「使用公共 STUN 会向该服务暴露本机公网 IP」，并提供一键关闭；关闭后只用局域网候选与自建服务器。
- **固定端口（可选）**：宿主机可以绑定固定 UDP 端口，方便用户在路由器上做端口映射，不用打洞就能直达；没配置时用随机端口。
- **适用范围**：同一内网、家宽之间、多数手机网络。对称 NAT、公司防火墙或封 UDP 的网络可能打不通，这时需要方案 B。

### 4.2 方案 B：自建服务器中转

- **形态**：用户在自己的 VPS 上运行标准 TURN 服务（RFC 8656；UDP 3478 为主，TCP / TLS 443 兜底穿透严格防火墙）。仓库在 RD2 提供部署说明与 Compose 模板，模板只引用上游镜像，不打包第三方二进制。只依赖标准协议，任何兼容实现都能用。
- **配置**：在宿主机「设置 → 设备互联 → 远程控制 → 自建服务器」填写 TURN 地址与共享密钥：
  - 共享密钥存系统钥匙串（`codaCore::credentials`），设置文件只存地址与不透明凭据句柄（公开配置结构的句柄字段在 RD2 定义，当前占位骨架只有地址列表）。
  - 这项设置只能在宿主机本机修改（§7.2 路由守卫）。
  - 提供「连通性测试」：实际分配一次中继地址，回报 RTT 与可用的传输方式（UDP / TCP / TLS）。
- **凭据**：宿主机按 TURN REST 约定（共享密钥 + HMAC，coturn 的 `use-auth-secret` 模式）为每个会话签发短期用户名和密码，随 ICE 服务器一起下发给查看端，过期即失效。共享密钥本身永远不离开宿主机。
- **隐私**：TURN 只转发 DTLS-SRTP 密文，看不到画面和键入内容。
- **流量与成本**：中转流量计入 VPS 流量。按常见屏幕编码码率估算（未实测，RD2 校准）：办公场景 1080p 大约 2–6 Mbps（静止时接近 0），视频或动画 8–15 Mbps，相当于每小时 1–7 GB。统计浮层与会话审计会显示本次中转流量。
- **适用范围**：方案 A 打不通的网络；或者用户希望隐藏双方公网 IP（「仅中转」策略）。

### 4.3 选路策略

| 策略 | 行为 |
| --- | --- |
| **自动**（默认） | 同时收集局域网、STUN、TURN 候选，ICE 按「局域网 > 直连 > 自建中转」的优先级选路；直连失败时自动落到中转 |
| **仅直连** | 不使用中转；没配置自建服务器时等同于此项 |
| **仅中转** | 只用自建 TURN，用于隐藏双方 IP 或穿透严格网络 |

- **网络切换**：会话中网络变化（Wi-Fi ↔ 蜂窝、换网）时由查看端发起 ICE restart，目标是 3 秒内恢复画面。统计浮层实时显示当前路径：局域网 / 直连 / 自建中转。
- **官方中继不承载视频**：Cloudflare Durable Object 是单账号单实例、按请求计费，而且不是端到端加密（DO 内存里能看到明文），不适合跑视频。两种方案都失败时，会话直接报错，并给出排查建议（配置自建服务器、检查 UDP 是否被封）。是否保留低帧率应急画面见 §11 B4。

---

## 5. 视频流与性能

### 5.1 目标与测量方法

以下数值均为设计目标，尚无实测数据，RD1b 实测后校准。

| 指标 | 局域网 | 跨网（直连或中转） | 验收阶段 |
| --- | --- | --- | --- |
| 端到端延迟（采集到显示，P50，拍屏计时法） | **RD1 门槛 ≤ 80 ms**（1080p60，Windows 桌面或 Chromium 系查看端）；RD3 目标 ≤ 40 ms | RD2 目标 ≤ RTT + 80 ms | RD1b / RD3 / RD2 |
| 静止桌面 | 0 fps，只有保活流量（数 kbps） | 同左 | RD1b |
| 文字清晰度 | 停止变化后 300 ms 内补到接近无损 | 停止变化后 500 ms 内补清晰 | RD3 |
| 宿主机开销（硬编 1080p60） | 工作进程 CPU ≤ 单核 15%，内存 ≤ 200 MB | 同左 | RD3 |
| 抗丢包 | — | 5% 随机丢包不花屏、不卡死 | RD2 |
| 网络切换恢复 | — | ≤ 3 s | RD2 |

- **拍屏计时法（延迟验收的唯一口径）**：宿主机全屏显示毫秒计时器，查看端画面与宿主机屏幕并排放进同一相机视野，用不低于 240 fps 的高速摄像拍摄，逐帧读两侧计时差；每档至少 30 个样本，报告 P50 与 P95，并记录两端显示器刷新率、网络、编码器与查看端类型。统计浮层的延迟估算只作参考，不作验收依据。
- **为何 RD1 放宽到 80 ms**：§5.2 各环节按上限累加约 47 ms，已超过 40 ms；浏览器 `<video>` 播放路径的抖动缓冲与合成节奏不受页面完全控制，难以稳定压到 40 ms；Safari / WKWebView 目前未提供 `jitterBufferTarget`（§5.7，以引入时的版本为准），只能按默认策略实测，不纳入 RD1 门槛。40 ms 留到 RD3 的零拷贝与抖动缓冲优化之后作为目标。

### 5.2 延迟预算（局域网 1080p60，估算）

各项为按平台 API 常见表现的估算，未实测。

| 环节 | 估算耗时 |
| --- | --- |
| 采集（GPU 纹理，无 CPU 回读） | ≤ 3 ms |
| 色彩转换 + 硬件编码 | ≤ 6 ms |
| 打包与节奏发送 | ≤ 1 ms |
| 网络 | 1–5 ms |
| 查看端抖动缓冲（压到最小） | ≤ 10 ms |
| 硬件解码 | ≤ 5 ms |
| 合成上屏 | ≤ 1 帧（16.7 ms） |

上屏的一帧是主要的不可压缩项。光标分离（§5.5）让鼠标手感不受它影响。

### 5.3 采集（按平台）

| 平台 | 全屏 | 单窗口 | 变化信息 | 光标 |
| --- | --- | --- | --- | --- |
| Windows | DXGI Desktop Duplication（输出 GPU 纹理，只在画面变化时出帧）；混合显卡笔记本上不可用时回退 Windows.Graphics.Capture | Windows.Graphics.Capture（Windows 11 可去掉黄色边框） | 脏矩形 + 移动矩形 | 形状与位置单独获取，不合成进画面 |
| macOS | ScreenCaptureKit `SCStream`（macOS 12.3+） | 同上，按窗口过滤 | 帧状态（idle / complete）+ 脏矩形 | 关闭画面内光标，形状获取方式待实测；不可行时回退为合成进画面 |
| Linux X11 | XShm + XDamage | XComposite | XDamage 区域 | XFixes |
| Linux Wayland | xdg-desktop-portal ScreenCast + PipeWire（DMA-BUF） | 在 portal 里选择窗口 | PipeWire damage | portal 光标元数据模式 |

### 5.4 编码

- **零拷贝优先**：GPU 纹理直接进硬件编码器，色彩转换（BGRA → NV12）在 GPU 上完成，任何环节不支持时回退 CPU 路径。
  - Windows：D3D11 视频处理器 + Media Foundation 硬件 H.264 编码器；NVENC / AMF / QSV 都经 MFT 统一接入，后续可按需直连厂商 SDK。
  - macOS：IOSurface → VideoToolbox，开启低延迟码控。
  - Linux：DMA-BUF → VA-API。
- **编码器协商**：建连时取宿主机编码能力（来自 `RD-D10` 的探测缓存）与查看端 `RTCRtpReceiver.getCapabilities()` 的交集，优先级如下：
  1. 硬件 H.264（默认）；
  2. HEVC / AV1（双方都有硬件支持时）；
  3. 软件 VP9（libvpx，屏幕内容模式、实时速度档）兜底。
- **低延迟参数**：
  - 无 B 帧、无前瞻；
  - 单帧 VBV，控制码率尖峰；
  - 关闭周期 IDR，改用帧内刷新（intra refresh）把关键帧开销分摊到多帧；
  - 查看端的关键帧请求（PLI）限流；
  - 编码器支持时启用长期参考帧：丢包后参考已确认的帧恢复，避免整帧关键帧造成的尖峰。

### 5.5 屏幕内容特化（核心优化）

1. **变化驱动**：采集层只在画面有变化时出帧，无变化就不编码、不发送，静止桌面的带宽接近 0。
2. **静止补清晰**：画面运动时允许较粗的量化以保住帧率；运动停止约 150–300 ms 后，补发一帧低量化的高质量刷新帧，让文字恢复锐利。这样滚动流畅和静止清晰可以兼得。
3. **光标分离**：光标形状（位图 + 热点，按哈希缓存，只传一次）与位置经数据通道发送，由查看端本地绘制。控制时查看端光标即时跟手，不受视频延迟影响，宿主机再回传实际位置做校正。
4. **按视口编码**：查看端上报窗口的实际像素尺寸与 DPR，宿主机在 GPU 上缩放后再编码，不会向手机推 4K。查看端窗口大小改变时平滑切换分辨率。
5. **局部放大流**：查看端（尤其是手机）捏合放大时上报可见区域，宿主机只裁切并编码这块区域。放大后仍是 1:1 原生清晰，而不是把整屏画面放大得模糊。
6. **帧率自适应**：按内容变化率与带宽在 5–60 fps 之间调节；滚动、拖动、播放视频时临时提帧，静止后回落。
7. **多显示器**：首版用单路视频流切换显示器，切换时立即发关键帧；之后再评估多路并行。

### 5.6 拥塞控制与抗丢包

- **带宽估计**：用传输层带宽估计（TWCC 反馈 + 延迟梯度）驱动编码器，按「码率 → 帧率 → 分辨率」的顺序降级，恢复时反向。
- **丢包恢复**：低 RTT 链路（局域网、近距离直连）以 NACK 重传为主；高丢包链路启用 FEC。关键帧请求限流，避免丢包时出现关键帧风暴。
- **发送节奏**：发送侧做包节奏控制（pacing），避免一帧的数据突发塞满 Wi-Fi 队列。

### 5.7 查看端播放

- **解码与缓冲**：用 `<video>` 播放 WebRTC 轨道，走硬件解码。Chromium 系（WebView2、Android WebView、Chrome / Edge）设置 `RTCRtpReceiver.jitterBufferTarget`，把抖动缓冲压到最小；Safari / WKWebView 目前没有该属性，按默认策略实测，延迟不纳入 RD1 门槛。
- **统计**：用 `requestVideoFrameCallback` 统计实际上屏帧率，交给统计浮层。端到端延迟估算依赖 RTP 头扩展 abs-capture-time；宿主机所选 WebRTC 栈（`str0m`）是否支持待 RD1b 核实，不支持时浮层只显示 RTT 与解码耗时，不给端到端估算。
- **窗口**：桌面查看端以独立窗口打开，支持全屏、窗口自适应与 1:1 原始像素模式。
- **Linux 查看端（已拍板，§11 A6）**：Tauri 在 Linux 上用 WebKitGTK，各发行版构建的 WebRTC 支持不一，不再实测内嵌方案；Linux 桌面查看端直接「在系统浏览器中打开」，走现有的浏览器接力入口。

### 5.8 音频（RD4，默认关闭）

- **采集**：Windows WASAPI loopback、macOS ScreenCaptureKit 音频（macOS 13+）、Linux PipeWire monitor。
- **编码**：Opus（libopus，10 ms 帧）。
- **同步**：音视频不强制同步，视频以低延迟优先。

### 5.9 资源与韧性

- **按需运行**：没有会话时工作进程不运行；会话结束立即释放 GPU 编码器与采集句柄。
- **崩溃隔离**：工作进程崩溃时会话报错，宿主机与接力不受影响，查看端可一键重连。同一编码器连续失败时，自动降到下一档编码器，并记入能力缓存。
- **防休眠**：会话期间阻止宿主机休眠与息屏（Windows `SetThreadExecutionState`、macOS IOPMAssertion、Linux systemd-inhibit）。

---

## 6. 输入、快捷键映射与周边功能

### 6.1 数据通道

| 通道 | 可靠性 | 内容 |
| --- | --- | --- |
| `input` | 可靠、有序 | 按键、鼠标按键、滚轮、文本 |
| `pointer` | 不可靠、不重传，只取最新 | 鼠标移动 |
| `cursor` | 可靠、有序 | 光标形状与位置 |
| `control` | 可靠、有序 | 视口、显示器切换、画质、关键帧请求、统计；PIN 挑战与证明；连通后承接全部宿主机通知（显示器变化、权限缺失、模式切换、断开原因），HTTP 事件流随之关闭（§3.2） |
| `clipboard` | 可靠、有序 | 剪贴板内容 |
| `file` | 可靠、有序，带背压 | 文件分块传输 |

### 6.2 键盘

- **物理按键模式（默认）**：传 `KeyboardEvent.code`（对应 USB HID 用法码），宿主机转换成平台扫描码注入（`SendInput` 扫描码、`CGEvent` 虚拟键码、X11 keycode 或 portal）。这种方式与两端键盘布局无关，游戏和快捷键都可靠。
- **文本模式**：传输入法上屏后的文字，宿主机按 Unicode 注入。手机软键盘默认用文本模式，桌面可一键切换。适用于两端布局不同，或想在宿主机输入中文而不切换宿主机输入法的场景。
- **长按与防卡键**：注入的按下事件不会自动重复，长按重复由查看端按本机节奏补发。查看端失焦、断开或切换会话时，宿主机释放该会话按下的全部键与鼠标按钮。

### 6.3 修饰键与跨系统映射

- **内置方案**：「原样」「Mac 控 Windows」（⌘ → Ctrl，⌥ → Alt）「Windows 控 Mac」（Ctrl → ⌘，Alt → ⌥）。建连时按两端系统自动推荐，可按目标设备保存。
- **自定义映射表**：任意键可映射为另一个键或组合键，例如把查看端的 CapsLock 映射为 Ctrl。

### 6.4 系统组合键捕获

| 查看端 | 捕获方式 | 可捕获 | 无法捕获 |
| --- | --- | --- | --- |
| Windows 桌面 | 远控窗口聚焦且开启「捕获系统快捷键」时，用低级键盘钩子 | Win、Alt+Tab、Alt+Esc、Ctrl+Esc 等 | Ctrl+Alt+Del、Win+L（系统保留） |
| macOS 桌面 | CGEventTap（需在查看端本机授予辅助功能权限） | ⌘Tab、⌘Space、⌃ + 方向键等 | 系统保留的安全组合键 |
| Linux 桌面 | X11 键盘抓取；Wayland 依赖桌面环境的快捷键抑制协议 | 视桌面环境而定 | — |
| 浏览器 | Keyboard Lock API（Chromium 系，全屏时） | Esc 以外的多数组合键 | Safari / Firefox 不支持 |
| 移动端 | 不涉及，改用 §6.5 快捷键面板 | — | — |

无法捕获的组合键由快捷键面板上的按钮代发。

### 6.5 快捷键面板与宏

- **工具栏**：常驻、可收起。内置按钮：
  - Ctrl+Alt+Del 的替代：首版映射为任务管理器（Ctrl+Shift+Esc），真正的安全注意序列（SAS）需要 RD5 服务模式；
  - Win / ⌘、Alt+Tab、显示桌面、截图、锁定宿主机；
  - 切换显示器、切换仅查看 / 控制、调整画质、断开。
- **自定义按钮**：组合键，或带延时的按键序列（宏），按目标设备保存，可以绑定一个查看端本地快捷键来触发。
- **本地保留快捷键**：呼出工具栏、退出全屏这些快捷键留在查看端，不会发往宿主机，可自定义。

### 6.6 鼠标与触控

- **绝对坐标**：按显示器归一化到 0–65535，宿主机再按各显示器的 DPI 与排列方式映射，兼容多屏和不同缩放比例。
- **相对模式**（Pointer Lock）：用于 3D 软件、游戏，或需要无限拖动的软件。
- **高精度滚轮**：传像素级增量，宿主机按平台换算（Windows 按 `WHEEL_DELTA` 的分数步进，macOS 连续滚动）。
- **移动端两种模式**：
  - 触控板模式（默认）：手指移动光标，适合精确点选；
  - 直接点按模式：点哪按哪。
- **移动端手势**：单指点按 = 左键，双指点按 = 右键，长按 = 拖拽，双指滑动 = 滚动，捏合 = 局部放大（§5.5），三指 = 呼出工具栏。
- **移动端额外按键行**：Esc、Tab、Ctrl、Alt、⌘ / Win、Shift、方向键、F1–F12，修饰键可锁定。

### 6.7 剪贴板

- **同步范围**：文本、富文本与图片双向同步。默认开启，可按设备关闭，或改为「仅手动同步」。
- **限制**：单次大小上限可配置；复制的文件走文件传输。
- **执行位置**：宿主机侧的剪贴板读写在媒体工作进程里完成。

### 6.8 文件传输

- **上传**：在桌面查看端把文件拖进远控窗口，就上传到宿主机，默认放在宿主机的「下载」目录，可以改。
- **下载**：在文件面板里浏览宿主机目录，下载到查看端。
- **通道**：走 `file` 数据通道，与画面同路径，直连时满速，支持断点续传。传输期间画面优先，靠背压避免挤占画面带宽。

### 6.9 会话控制与宿主机侧体验

- **模式**：仅查看 / 控制，可随时切换；宿主机主人可以临时阻止远程输入。
- **提示与断开**：宿主机常驻「正在被远程控制（设备名 · 路径）」提示条，托盘图标随之变化，可一键断开，也可设置全局断开快捷键。
- **断开后锁定**：可选「断开后自动锁定宿主机」。
- **空闲超时**：无操作时自动断开，默认 30 分钟，可配置。
- **单会话**：首版只允许一个会话。另一台设备请求连接时，由主人确认是否接管，交互与现有「单端占用」一致。

### 6.10 画质预设与统计

- **预设**：清晰优先（文字 / 办公）、均衡、流畅优先（视频 / 动画）。
- **自定义**：分辨率、帧率上限、码率上限、编码器，按目标设备保存。
- **统计浮层**：可一键开关。

---

## 7. 授权、安全与隐私

### 7.1 来源、确认与设备信任

| 项 | 规则 |
| --- | --- |
| **谁能连** | 只有同账号接力设备（经云端中继或内网直连，宿主机看到的来源为 `RequestSource::Relay("<tenant>:<userId>")`，已核验 SSO 身份）。本地配对设备（`RequestSource::Paired`）没有核验账号，一律拒绝 |
| **身份的边界** | 账号令牌只证明「同一账号」：接力来源里没有查看端设备 ID；中继只清除客户端传入的 `x-coda-user` 与 `x-coda-relay-device`，其余 `x-coda-*` 头原样转发；浏览器接力也没有设备标识。因此任何请求头（`x-coda-client-id`、设备名、平台）都不能作为免确认或审计归属的依据 |
| **总开关** | 宿主机「远程控制」默认关闭，只能在宿主机本机开启 |
| **连接确认** | 默认每次连接都在宿主机本机弹窗确认，两端同时显示由两端 DTLS 证书指纹共同派生的短码供主人核对。确认限时 60 秒、同一时刻只有一个待确认请求、确认请求按账号限频 |
| **信任此设备** | 绑定「账号 + 查看端证书 SHA-256 指纹」（`RD-D15`）。只能在宿主机本机的确认弹窗或设置里勾选，默认有效期 30 天（可改），随时可撤销。查看端证书丢失（清除站点数据、隐私窗口、证书到期、换 WebView）即视为新设备，须重新确认。各端 WebView / 浏览器能否长期持久保存 `RTCCertificate`、证书有效期上限是多少，需在 RD1b 逐端实测（Safari / WKWebView 尤其） |
| **宿主机身份（双向固定）** | 账号令牌泄露时，攻击者可以注册假宿主机或篡改宿主机 SDP，诱使查看端交出 PIN 派生值后离线穷举。因此宿主机也用持久 DTLS 证书（私钥存系统钥匙串），查看端在首次短码核对通过后按「账号 + 宿主机设备」记住宿主机证书指纹。之后每次连接，DTLS 握手得到的宿主机指纹与记住的不符时，查看端直接断开、提示「宿主机身份已变化」，不发送任何 PIN 派生值，须回到宿主机本机重新确认（不能走无人值守）。宿主机证书丢失或重建同样按此处理 |
| **无人值守** | = 已信任设备（双向指纹均已固定）+ 第二因子。PIN 6–8 位，只能在宿主机本机设置；宿主机只把其慢哈希派生值（带随机盐）存入系统钥匙串。查看端只在宿主机指纹核对通过后，经 `control` 数据通道应答宿主机的一次性挑战：以 PIN 与盐派生密钥，对挑战与本次两端 DTLS 指纹计算证明。PIN 不经过中继、不出现在任何 HTTP 请求里。失败策略：连续输错 5 次锁定 15 分钟；自上次成功起累计输错 10 次即停用无人值守，须在宿主机本机解锁；每次失败与锁定都在宿主机提示并记入审计。未通过前不采集、不推流。PAKE（如 SPAKE2）列为后续可选增强 |
| **媒体加密** | DTLS-SRTP 端到端加密，自建 TURN 与官方中继都只见密文。信令经中继转发，攻击者即使拿到账号令牌、篡改了 SDP，也伪造不出任何一端已固定的证书指纹；首次信任时靠两端指纹派生的短码人工核对防止信令被篡改 |
| **凭据** | TURN 共享密钥、PIN 派生值与宿主机 DTLS 证书私钥只存在系统钥匙串；查看端只拿到会话级短期 TURN 凭据；设置文件与中继里不落任何密钥 |
| **审计** | 宿主机记录每次会话的账号、查看端证书指纹、自报设备名（标为「自报」）、时间、路径、时长与模式，可在设置里查看与清除；不记录画面与键入内容 |

### 7.2 路由守卫

- **会话路由**：`GET /api/remoteDesktop/status`、`POST /api/remoteDesktop/sessions`、`GET …/sessions/{id}/events`、`POST …/sessions/{id}/candidates`、`POST …/sessions/{id}/offer`、`DELETE …/sessions/{id}` 允许同账号接力访问。`…/events` 每 20 秒写心跳帧，只在建连与 ICE restart 期间打开，`control` 通道连通后由查看端关闭；宿主机对同一会话同时只保留一条事件流，新流打开时关闭旧流。
- **设置路由**：`/api/remoteDesktop/settings*`（含总开关、确认策略、信任设备、无人值守 PIN、自建服务器）登记 `relayLocalOnly`，路由内另按 `guard::strictLocal` 的条件只放行本机桌面客户端页面里的本机主人（`strictLocal` 当前受 `harness` feature 门控，实施时移出门控或在本模块按同一条件实现）。
- **配对设备**：整个 `/api/remoteDesktop` 登记 `pairedLocalOnly`。
- **前缀写法**：守卫按小写归一化后的路径前缀匹配，清单里写 `/api/remotedesktop` 与 `/api/remotedesktop/settings`；不能用 `/api/desktop` 前缀，它已整体登记为 `relayLocalOnly`。

### 7.3 系统权限与平台风险

- **macOS 授权与签名**：首次启用时引导授予「屏幕录制」与「辅助功能」权限，并检测授权状态。这两项授权绑定代码签名身份：
  - 正式发布（`macCodesign=1`）用 Developer ID 签名并公证，升级后授权保持；
  - 本机构建（`apps/desktop/shell/scripts/packageTauri.ts`）在钥匙串里有 Developer ID 或 Apple Development 证书时自动用它固定签名，否则（以及显式 `macCodesign=0`、`APPLE_SIGNING_IDENTITY=-` 或 CI）为 ad-hoc 签名；
  - ad-hoc 构建与开发构建（`bun run dev` 从源码 `cargo run`）每次重新编译都会使这两项授权失效，须重新授予，开发与验收时需预留这一步；
  - 据公开资料，macOS 15 起系统会周期性要求复核屏幕录制授权，复核弹窗出现时无人值守会话会中断，须主人在宿主机本机确认。具体周期与对 ScreenCaptureKit 的影响需在 RD1d 实测。
- **Windows UIPI**：以普通权限运行的被控端不能向以管理员身份运行的窗口注入输入（仍能看到画面）。绕过 UIPI 的 `uiAccess` 要求程序签名且安装在受保护目录（如 `Program Files`），而 Coda 的 Windows 安装目录需可写（数据目录 `data/` 与 `app/` 同级），拿不到 `uiAccess`；RD5 可选服务模式之前此限制无解，界面上须提示。

### 7.4 工具化与 Agent

- **人类远控不适用「工具化与 MCP」**：人类远控是主人亲自操作的设备互联功能，不是供模型调用的能力，不在 `AGENTS.md`「工具化与 MCP」（新增能力须可在 Coda 对话中调用并经对外 MCP 暴露）的适用范围内；远控路由也不进对外 `/mcp`。
- **`AGENTS.md` 条文（已拍板，§11 A7）**：本设计合入 `dev` 时，若 `dev` 的 `AGENTS.md`「工具化与 MCP」一节尚无下列条文，则随该设计提交一并补入（三个立项共用同一条，先合入者负责添加，后合入者只核对）：

  > 例外两类：① Harness 远程 VPS 工具组 `harnessRemote`（保持现有文字）；② **会话内控制与编排原语**：由宿主注入、离开当前对话回合即无语义的工具（如 `todoPlan`、`subAgent` / `report`、`updateGoal`）只在 Coda 对话与内置 Agent 回合内开放，不经对外 MCP 暴露，但仍须在 `reviewToolCall()` 登记风险类别。纯人机或系统设施（远程桌面、设备接力、账号与设置管理等）不是模型工具，不适用本节；若后续把这类设施做成 Agent 可调用工具（如远程桌面 RD5），须像 `harnessRemote` 一样在本节单独登记例外。

- **RD5 Agent 桌面工具**：`desktop` 内置工具属于工具化范围，按 `RD-D14` 另行处理，开工前须按上述条文在 `AGENTS.md`「工具化与 MCP」单独登记不经对外 MCP 暴露的例外（同 `harnessRemote` 的写法）。

---

## 8. 平台支持矩阵

**被控端**（单元格为计划落地阶段）：

| 能力 | Windows | macOS | Linux X11 | Linux Wayland |
| --- | --- | --- | --- | --- |
| 全屏采集 | RD1b（DXGI） | RD1d（ScreenCaptureKit） | RD5（XShm） | RD5（portal，首次弹窗授权，可保存授权令牌免复弹） |
| 单窗口采集 | RD3（WGC） | RD3 | RD5 | RD5 |
| 硬件编码 | RD1b（Media Foundation） | RD1d（VideoToolbox） | RD5（VA-API） | RD5（VA-API） |
| 键鼠注入 | RD1c（`SendInput`） | RD1d（`CGEvent`，需辅助功能授权） | RD5（XTest） | RD5（portal / libei） |
| 管理员窗口输入（UIPI） | 不支持：拿不到 `uiAccess`（§7.3），RD5 服务模式再议 | 不涉及 | 不涉及 | 不涉及 |
| UAC / 锁屏 / 登录界面 | RD5 可选服务模式 | 不做 | 不做 | 不做 |

**被控端风险**：

- **macOS 授权失效**：ad-hoc 与开发构建每次重编都会使屏幕录制与辅助功能授权失效；macOS 15 起屏幕录制授权周期复核会打断无人值守（§7.3）。
- **Windows 提升窗口**：普通权限下无法控制以管理员身份运行的窗口（§7.3）。

**查看端**（「可用」指平台提供 WebRTC 接口，尚未在本项目实测）：

| 查看端 | WebRTC | 备注 |
| --- | --- | --- |
| Windows 桌面（WebView2） | 可用 | 支持压低抖动缓冲与键盘捕获；RD1 延迟门槛的首选验收端 |
| macOS 桌面（WKWebView） | 可用 | 无 `jitterBufferTarget`，抖动缓冲行为需实测 |
| Linux 桌面（WebKitGTK） | 不内嵌 | 直接回退系统浏览器（§5.7，§11 A6 已拍板） |
| Android（WebView） | 可用 | 触控板模式与额外按键行 |
| iOS 轻客户端（WKWebView） | 可用 | 同 Android；证书持久化需实测 |
| 浏览器接力 | Chrome / Edge / Safari / Firefox | 键盘锁定仅限 Chromium 系 |

---

## 9. 依赖与许可（候选）

引入前须逐项核验许可证与三平台可安装性（`AGENTS.md`「依赖跨平台」）；C 库还需在 Windows MSVC 上验证构建。

| 用途 | 候选 | 许可 |
| --- | --- | --- |
| WebRTC（宿主机） | `str0m` | MIT / Apache-2.0 |
| Windows 采集、编码、注入 | `windows`（DXGI、Windows.Graphics.Capture、Media Foundation、`SendInput`） | MIT / Apache-2.0 |
| macOS 采集、编码、注入 | `objc2` 系列绑定（ScreenCaptureKit、VideoToolbox）、`core-graphics` | 引入时核验 |
| Linux 采集与注入 | `x11rb`、`ashpd`、`pipewire` | 引入时核验 |
| 软件编码兜底 | libvpx（VP9） | BSD-3-Clause |
| 音频 | libopus | BSD-3-Clause |
| 剪贴板 | `arboard` | MIT / Apache-2.0 |
| 自建服务器 | 标准 TURN（如 coturn），由用户自行部署 | 不入库、不链接 |
| **禁止** | x264、x265、GPL 构建的 FFmpeg、RustDesk / Sunshine 源码 | GPL / AGPL |

---

## 10. 分期路线

每个阶段单独合入 `dev`，未完成验收的入口藏在本机预览开关后（`AGENTS.md`「立项分支」）。每段都有止损点（§1.4）。

**跨立项落地顺序**（与同期立项协调，避免热文件冲突）：

- 第一批（互不冲突）：`memorySidecarExtractor` 的 M4a 与本立项的 **RD1a**；
- 第二批：`subagentFork` F1 → `sessionGoal` G1（共用 `TurnApproval` 初始污点入口，须与 `plan/codabotAndCliHardening` 改 `approval/mod.rs` 的 PR 串行），本立项不参与；
- 第三批：`memorySidecarExtractor` 的 M4b 与本立项的 **RD1b**；RD1b 验收后按 §1.4 决定是否续投 RD1c 及之后。

| 阶段 | 范围 | 关键验收 |
| --- | --- | --- |
| **RD1a：常驻** | • 无窗（仅托盘）启动、三平台开机自启；<br>• 睡眠唤醒与网络变化时即刻触发 `RelayAgent` 重连。<br>不含任何远控代码，对现有接力本身有价值，可独立合入（跨立项第一批） | • 宿主机休眠唤醒后 10 s 内恢复接力在线；<br>• 无窗启动后接力照常可用 |
| **RD1b：Windows 局域网仅查看** | • 控制面：`/api/remoteDesktop/*` 会话、`pending` 确认与事件流（20 秒心跳，`control` 通道连通后关闭）、查看端候选提交、守卫登记、宿主机本机确认与提示条、双向指纹固定（`RD-D15`：查看端证书指纹信任 + 宿主机持久证书与查看端记住宿主机指纹）、两端指纹派生短码与审计；<br>• 构建：`coda-runtime` 的 `remoteDesktop` feature 与 `lib.rs` 门控、`coda-remote-desktop` 登记为非移动目标的可选依赖（`RD-D16`、§12）；<br>• 媒体面：工作进程；DXGI 全屏采集 + 硬件 H.264 + WebRTC 局域网直连（光标合成进画面）；宿主机通知经 `control` 通道下发；<br>• 查看端：Windows 桌面与浏览器，统计浮层；<br>• 实测：各端证书持久化、`str0m` 注入持久证书与读取远端指纹、abs-capture-time 支持 | • 局域网 1080p60 端到端 P50 ≤ 80 ms（拍屏计时法，§5.1）；<br>• 静止 0 fps；<br>• 工作进程崩溃不影响宿主；<br>• 配对设备访问 `/api/remoteDesktop/*` 返回 `403`；<br>• 未确认或任一端指纹不符时不推流；<br>• 经云端中继确认等待超过 120 s 不出现 `504`，事件流不断开；<br>• `control` 通道连通后中继上不残留该会话的 HTTP 流；<br>• Android 目标不引入媒体 crate（`cargo tree -p coda-desktop --target aarch64-linux-android -i coda-remote-desktop` 无匹配，`cargo check -p coda-desktop --target aarch64-linux-android` 通过）；独立 App 构建档同样不含 |
| **RD1c：Windows 键鼠控制** | • 物理按键与鼠标注入、仅查看 / 控制切换；<br>• 光标分离；<br>• 防卡键（断开时释放全部按键）；<br>• 无人值守（双向固定的信任设备 + 6–8 位 PIN，挑战应答、5 次锁 15 分钟、累计 10 次须本机解锁、信任默认 30 天） | • 能在查看端完成登录验证、系统弹窗等操作；<br>• 断开后宿主机无残留按下的键；<br>• PIN 不出现在任何经中继的请求里；<br>• 伪造宿主机指纹（模拟假宿主机 / 篡改 SDP）时查看端拒绝且不发送任何 PIN 派生值；<br>• 锁定与本机解锁按参数生效并记入审计 |
| **RD1d：macOS 被控端** | • ScreenCaptureKit + VideoToolbox + `CGEvent`；<br>• 屏幕录制与辅助功能授权引导与状态检测 | • 达到 RD1b、RD1c 同等验收；<br>• 正式签名版升级后授权保持；<br>• 记录 macOS 15 授权复核的实测周期 |
| **RD2：跨网与两种服务器方案** | • 方案 A：STUN 打洞直连（默认内置可关闭的公共 STUN，设置页写明暴露公网 IP 并可一键关闭）；<br>• 方案 B：自建 TURN 设置、钥匙串、凭据句柄、会话级短期凭据、连通性测试、部署模板；<br>• 选路策略与 ICE restart；<br>• 带宽估计与抗丢包；<br>• Android / iOS 查看端 | • 家宽 ↔ 4G 经直连或自建中转可用；<br>• Wi-Fi ↔ 蜂窝切换 ≤ 3 s 恢复；<br>• 5% 丢包不花屏；<br>• 中继与设置文件里没有任何密钥 |
| **RD3：视频流深度优化** | • GPU 零拷贝管线；<br>• 静止补清晰；<br>• 按视口编码与局部放大流；<br>• 帧率自适应；<br>• 帧内刷新与长期参考帧；<br>• 编码能力探测与缓存；<br>• HEVC / AV1 协商、软件 VP9 兜底；<br>• 单窗口采集 | • 局域网端到端 P50 ≤ 40 ms（拍屏计时法）；<br>• 办公文字在停止变化后 300 ms 内清晰；<br>• 手机放大后仍 1:1 清晰；<br>• 无硬编的机器也能用；<br>• 硬编 1080p60 时宿主 CPU ≤ 单核 15% |
| **RD4：快捷键与周边功能** | • 键盘：修饰键映射方案与自定义映射；系统组合键捕获；快捷键面板与宏；文本模式；<br>• 移动端：触控板模式、手势与额外按键行；<br>• 周边：剪贴板、文件传输、多显示器切换、音频、画质预设 | • 跨系统常用快捷键（复制粘贴、切换窗口、截图）一致可用；<br>• 手机可完成精确点选与文字输入；<br>• 文件传输不明显拖慢画面 |
| **RD5：平台扩展与 Agent** | • Linux X11 / Wayland 被控端；<br>• Windows 可选服务模式（UAC、锁屏、登录界面、UIPI）；<br>• Coda Bot `desktop` 内置工具（`RD-D14`） | 开工前另行评审 |

---

## 11. 拍板记录与待定事项

A 组已由维护者于 2026-12-07 拍板；B 组在对应阶段开工前确定。

**A. 已拍板（维护者 2026-12-07）**

1. **是否立项**：立项。严格按 §1.4 止损：RD1a（常驻、自启、唤醒重连）本身对接力有用；RD1b 跑通后看真实使用频次，再决定是否续投 RD1c 及之后。
2. **身份绑定**：采用 `RD-D15` 的持久化 DTLS 证书指纹，并补成**双向固定**（查看端首次短码核对通过后记住宿主机指纹，无人值守时宿主机指纹不符直接拒绝、不发送任何 PIN 派生值）；不采用「本机配对登记设备公钥」。第二因子为宿主机本机预设 PIN：6–8 位，连续输错 5 次锁定 15 分钟，自上次成功起累计 10 次须在宿主机本机解锁；设备信任默认 30 天，可改、可撤销。PAKE（如 SPAKE2）列为后续可选增强。落点：`RD-D9`、`RD-D15`、§3.2、§7.1、§10。
3. **RD1 拆分与验收**：全部同意：RD1a–RD1d 拆分、Windows 首发、RD1 门槛 ≤ 80 ms（拍屏计时法）、RD3 目标 ≤ 40 ms。
4. **公共 STUN 默认值**：默认内置一组可关闭的公共 STUN（如 `stun.cloudflare.com:3478`），设置页写明会向 STUN 暴露公网 IP，并可一键关闭（§4.1）。
5. **构建档**：首期只进 `product-bot`，独立 App 不含远控；Android 共用 `coda-desktop` crate 且默认启用 `product-bot`，媒体 crate 只登记为非移动目标依赖（`RD-D16`、§3.3、§12）。
6. **Linux 查看端**：直接回退系统浏览器，不再实测 WebKitGTK 内嵌方案（§5.7、§8）。
7. **工具化说明**：按三个立项共用的统一 `AGENTS.md`「工具化与 MCP」条文处理，由先合入 `dev` 者补入，后合入者只核对；RD5 开工前在该节单独登记例外（§7.4）。

**B. 对应阶段开工前确定**

1. **自建服务器形态**（RD2）：只支持标准 TURN（倾向；不用自研服务端），还是另做 Coda 自有的轻量中转。后者能统一部署与鉴权，但须按 `AGENTS.md` 的服务端技术栈实现，并自行承担中转性能。
2. **完全脱离 Cloudflare 的自建信令**（RD2 之后）：自建服务器是否同时承担信令，使账号接力不可用时也能远控。这会牵涉鉴权体系，影响面较大。
3. **文字无损层**（RD3 之后）：4:2:0 色度采样下彩色文字边缘会发虚，是否引入 4:4:4 编码或无损文字图块。
4. **应急画面**：两种方案都失败时，是否经官方中继提供低帧率 JPEG 应急画面（复用 `/api/browser/stream` 模式）。画面会以明文经过 Cloudflare，若做需默认关闭并醒目提示。倾向不做。
5. **外部远控**：是否保留原草案的 RustDesk 唤起入口作为兜底（进程外、只唤起，不链接 AGPL 代码）。倾向不做。
6. **Windows 服务模式**（RD5）：SYSTEM 服务的安装、卸载、更新与签名流程，以及如何与安装器、自动更新衔接。
7. **远程唤醒**：是否支持经同一内网里另一台在线设备发送 Wake-on-LAN。
8. **macOS 光标形状**（RD1d）：ScreenCaptureKit 下单独获取光标形状的可行方式；不可行时光标只能合成进画面，会失去本地光标的跟手感。

---

## 12. 本立项分支的占位范围

按 `AGENTS.md`「立项分支」：本设计（本文件及 `docs/docMap.md`、`docs/readme.md` 条目）已经维护者确认（§11 A 组），可先合入 `dev`；占位骨架只留在立项分支，不先于实现进入 `dev`。

| 位置 | 占位内容 |
| --- | --- |
| `crates/codaRuntime/src/remoteDesktop/`（`mod.rs`、`readme.md`） | 控制面纯数据契约：选路策略、媒体路径、会话模式、视频编码、宿主机能力、自建服务器公开配置。无运行时副作用，不注册路由 |
| `apps/desktop/web/src/components/remoteDesktop/readme.md` | 查看器目录说明，不写占位组件 |
| `apps/relay/readme.md` | 说明远控不改中继协议 |

骨架与本设计有两处差异，明确留到对应阶段实现时一并修改（骨架由占位作者维护，设计修订不改动）：

- `SelfHostedServer` 只有 `urls`，没有 §4.2 所说的凭据句柄字段：**RD2** 实现自建服务器设置时补上；
- `crates/codaRuntime/src/lib.rs` 原占位无条件声明 `pub mod remoteDesktop;`，已在 **RD1b** 落地 `#[cfg(all(feature = "remoteDesktop", not(any(target_os = "android", target_os = "ios"))))]` 门控，同时在 `apps/desktop/shell/Cargo.toml` 把 `coda-remote-desktop` 登记到 `[target.'cfg(not(any(target_os = "android", target_os = "ios")))'.dependencies]`（`optional = true`），仅由 `product-bot` 以 `dep:coda-remote-desktop` 与 `coda-runtime/remoteDesktop` 启用。`coda-desktop` 的 `default = ["product-bot"]` 且 Android 共用此 crate，按此登记保证 Android 与独立 App 档（`product-work`/`product-harness`/`product-science`）均不引入该 crate（已通过 `cargo tree` 验证，§10）。

---

## 13. 评审意见处理记录

### 13.1 第一轮评审（独立只读评审，2026-12-07）

2026-12-07 独立只读评审（对照 dev `69df553b`）结论为**需较大修改**：方向与边界意识成立（中继只走信令不承载视频、依赖许可红线、守卫前缀避开 `/api/desktop`），但与 Bot 主线关系较弱、设备信任模型有源码层面的缺口、RD1 范围过大。本次修订对照立项分支 `3102bb3d`（已同步 dev）源码复核后逐条处理如下：

| 级别 | 评审意见 | 处理 | 落点 |
| --- | --- | --- | --- |
| P0 | 查看端没有可核验的设备身份，「信任此设备 / 无人值守」与审计只能靠可伪造的请求头 | **采纳**。复核属实：`crates/codaRuntime/src/routes/mobileLink/runtime.rs` 的 `handleCloudRelayInbound` 与 `handleLanRelayInbound` 都只以 `RequestSource::Relay("<tenant>:<userId>")` 分发（评审所引路径漏了 `routes/`）；`apps/relay/src/relayAccount.ts` 的 `forward` 只清除 `x-coda-user` 与 `x-coda-relay-device`，`x-coda-client-id` 等自报头原样转发。新增 `RD-D15`：信任绑定查看端持久化 DTLS 证书指纹，握手后核对，未通过前不推流；无人值守 = 信任设备 + 宿主机本机预设 PIN，PIN 经 DTLS 后的数据通道提交、不经中继；请求头只作展示，审计标「自报」。中继保持零改动。备选「本机配对登记设备公钥」与 PIN 细节列入待确认 | `RD-D9`、`RD-D15`、§3.2、§7.1；§11 A2 |
| P1 | 定位与投入不相称，需写成功判据并说明为何不选「仅查看 + Agent 操作」，RD1 先只做仅查看 | **采纳**。新增 §1.4 成功判据与止损点，写明 Agent 不能代劳登录验证与系统授权等需主人亲自完成的操作；RD1b 只做仅查看，键鼠控制后移到 RD1c。是否属于主线交维护者拍板 | §1.4、§10；§11 A1 |
| P1 | RD1 过大，应拆为常驻 → 单平台局域网仅查看 → 键鼠控制 → macOS | **采纳**。拆为 RD1a 常驻（不含远控代码，可独立合入；已核实托盘已在 `apps/desktop/shell/src/window.rs`，开机自启尚无实现）→ RD1b Windows 局域网仅查看 → RD1c Windows 键鼠控制 → RD1d macOS。评审所写「常驻 / RD1a / RD1b / RD1c」依次对应本文 RD1a / RD1b / RD1c / RD1d | `RD-D11`、`RD-D12`、§8、§10；§11 A3 |
| P1 | 延迟验收不可度量且偏激进；Safari 无 `jitterBufferTarget`；abs-capture-time 支持待核实 | **采纳**。RD1 门槛改为 P50 ≤ 80 ms，写明拍屏计时法为唯一验收口径；40 ms 移到 RD3；补充说明 §5.2 预算按上限累加约 47 ms 本已超过 40 ms，并把预算与中转码率标为估算；Safari / WKWebView 不纳入 RD1 门槛；abs-capture-time 列为 RD1b 实测项，不支持时浮层不给端到端估算 | §5.1、§5.2、§5.7、§10；§11 A3 |
| P1 | macOS「打包已用固定证书签名」前提不成立 | **采纳**。复核 `apps/desktop/shell/scripts/packageTauri.ts` 属实：只有 `macCodesign=1` 走正式签名与公证，本机构建自动挑选钥匙串里已有的证书，否则为 ad-hoc。已改写授权说明，并把 ad-hoc / 开发构建重编失效与 macOS 15 授权复核打断无人值守写进风险 | §7.3、§8 |
| P2 | 信令只写了宿主机候选；确认期间挂起 POST 会被中继 120 s 响应头时限 `504` | **采纳**。复核中继 `headMs = 120_000` 属实。改为 POST 立即返回 `pending`，确认结果与 answer 经事件流下发；查看端候选经 `POST …/candidates` 提交（选 trickle，不改非 trickle）；补 ICE restart 与结束会话的路由 | `RD-D5`、§3.2、§7.2 |
| P2 | 未说明媒体 crate 是否进入独立 App 构建档 | **采纳**。新增 `RD-D16`：首期只随 `product-bot` 启用，独立 App 不含；最终由维护者确认 | `RD-D16`、§3.3；§11 A5 |
| P2 | 骨架 `SelfHostedServer` 缺凭据句柄字段 | **采纳「RD2 再定义」**。本次只改文档，不改骨架；§4.2 与 §12 写明差异 | §4.2、§12 |
| P2 | Windows 自定义目录安装拿不到 uiAccess，UIPI 在 RD5 前无解 | **采纳**。写进 §7.3 与平台矩阵 | §7.3、§8 |
| P2 | 人类远控不属于工具，需写明不适用「工具化与 MCP」的说明 | **采纳**。新增 §7.4 不适用说明；是否同时写进 `AGENTS.md` 交维护者确认 | §7.4；§11 A7 |

评审「开工前必须拍板」的 6 项已并入 §11 A 组（另增 A7）；原 §11 待决事项并入 B 组，不再单列。

引用复核：中继流式响应 256 KiB 分块与 4 MiB 未确认窗口、120 秒响应头时限、`relayLocalOnly` / `pairedLocalOnly` 已含 `/api/desktop`（守卫按小写归一化路径前缀匹配）、`strictLocal` 受 `harness` feature 门控、局域网端口 `43124`、`RelayAgent` 2→15 s 退避与 25 s ping / 65 s pong、`--coda-doc-extract-worker`、`/api/browser/stream`、托盘已存在，均与源码一致。

### 13.2 第二轮评审（源码复核，2026-12-07）处理记录

对照 `origin/dev` `d95ac40f` 复核后逐条处理：

| 评审结论 | 核实 | 处理 | 落点 |
| --- | --- | --- | --- |
| 事件流经中继会因长时间无字节被断开，长开的流也让 DO 无法休眠 | **属实**。`apps/relay/src/relayAccount.ts` 只在 `waitHead` 设 `headMs = 120_000` 计时，响应头返回（及 `finish`）时 `clearTimeout`，对响应体不再计时；中继以可休眠 WebSocket（`acceptWebSocket`）运行，未结束的 HTTP 响应流会让 DO 保持活动。边缘约 100 秒空闲断流取自 Cloudflare 公开资料，以实测为准。`crates/codaRuntime/src/routes/ai/mediaRoutes.rs` 的保活机制为 `tokio::time::interval(20 s)` + `MissedTickBehavior::Delay`，每次写一个 `\n` 以保持 JSON 契约 | **采纳**。事件流每 20 秒写 `{"type":"heartbeat"}` 心跳行，查看端 45 秒无字节即重开；`control` 通道连通后关闭 HTTP 事件流，宿主机通知全部改走数据通道，只在断线重连 / ICE restart 时重开 | §1.3、`RD-D5`、§3.2、§6.1、§7.2、§10 RD1b |
| 无人值守只校验查看端指纹，假宿主机或篡改 SDP 可套取 PIN 派生值离线穷举 | **属实**。原 §7.1 只写宿主机核对查看端指纹，查看端对宿主机身份无固定 | **采纳**。改为双向指纹固定：宿主机持久化 DTLS 证书（私钥入钥匙串），查看端首次短码核对后记住宿主机指纹，不符直接拒绝且不发送任何 PIN 派生值；短码改由两端指纹共同派生；PIN 证明改为挑战应答。PIN 6–8 位，连续 5 次锁 15 分钟，累计 10 次须本机解锁，信任默认 30 天。PAKE（SPAKE2）列为后续可选增强 | `RD-D9`、`RD-D15`、§3.2、§7.1、§10 RD1c |
| feature 门控别拖挂 Android | **属实**。`apps/desktop/shell/Cargo.toml` 为 `default = ["product-bot"]`，Android 依赖块与桌面同在此 crate，`dev.ts` / `packageTauri.ts` 只对非 bot 构建档传 `--no-default-features`；若把媒体 crate 放在通用依赖或只靠 feature 控制，Android 默认构建会一并链接 | **采纳**。媒体 crate 只登记在非移动目标依赖块并由 `product-bot` 以 `dep:` 启用；控制面模块另加移动目标排除；RD1b 验收增加 Android 目标 `cargo tree` / `cargo check` 不引入该 crate | `RD-D16`、§3.3、§10 RD1b、§12 |
| A 组拍板 | — | A1–A7 全部写入；原「待维护者确认」改为拍板记录 | §1.4、§2、§4.1、§5.7、§7.4、§8、§11 |
| 两处骨架差异留到实现阶段 | **属实**。立项分支 `SelfHostedServer` 只有 `urls`；`lib.rs` 无条件 `pub mod remoteDesktop;` | **采纳**。明确 RD2 补凭据句柄、RD1b 补门控（含移动目标排除与依赖登记写法） | §12 |
| §10 写明跨立项落地顺序 | — | **采纳**。RD1a 在第一批，RD1b 在第三批 | §10 |

---

## 附：相对 RD0 草案的主要调整

- **主轴**：从「Agent 桌面操控 + 外部远控槽位 + 轻预览」改为「自研宿主机桌面远控」，Agent 桌面工具后移到 RD5。
- **视频流路径**：明确为「本地直连 / 自建服务器」两种方案，官方中继只做信令。
- **删除「L3 帧流」**：`crossDeviceHandoff.md` 里没有这个概念。
- **删除「扩展 DO 信令帧」**：现有中继只有桌面持有 WebSocket，其余端都是 HTTP 转发，信令作为宿主机上的普通路由即可，中继零改动。
- **删除「`DeviceRecord` 同步远控元数据」**：`DeviceRecord` 是固定结构；远控状态改由查看端经转发直接向宿主机查询。
- **端与暴露范围**：Android 只作查看端；远控能力不经对外 `/mcp` 暴露。
- **外部远控**：RustDesk / UU远程槽位降为 §11 B5 待定，不进路线。
