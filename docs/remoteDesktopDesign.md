# Coda Bot 图形桌面远程适配与原生桌面操控立项规划（占位）

> 状态：**RD0 计划占位（Plan Draft）**，尚未进入运行时源码实施；本分支仅保留架构设计、模块开发空位与契约骨架，不改变任何现行运行行为。
> 权威边界：全仓通用红线服从 [`AGENTS.md`](../AGENTS.md)，客户端单 Rust 宿主、凭据隔离与内置工具规范服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 与 [`docs/nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md)，跨端接力与设备互联边界服从 [`docs/crossDeviceHandoff.md`](./crossDeviceHandoff.md)，远程 VPS 终端与 TUI 操控边界服从 [`docs/harnessRemoteDesign.md`](./harnessRemoteDesign.md)，前端视觉服从 [`docs/designSystem.md`](./designSystem.md)。

---

## 1. 立项定位与既有能力分工

### 1.1 补齐 Personal Agent 的图形桌面一环

Coda 生态已在 API、文件、对话、工作台、受控浏览器（`builtinTools::browser`）、跨端接力（`apps/relay` + `lanTls`）以及 Harness 远程 VPS 终端/TUI（`docs/harnessRemoteDesign.md`）层面形成闭环。面向个人常驻 Agent（**Coda Bot**）的跨端协同，仍缺少**个人电脑图形桌面层**的最后闭环：

1. **人类跨端桌面接管**：人在异地通过手机、另一台电脑或线上 Web 使用接力时，需要能够查看并接管宿主机桌面上的任意图形软件、系统弹窗、登录验证或复杂 GUI 界面。
2. **Agent 原生桌面操控（Computer Use）**：与 `browser` 同构，让 Coda Bot 在宿主机本机受控地查看屏幕/单窗口并执行用户态键鼠与快捷键操作，同时向远端对话卡片推送实时预览画面、允许主人随时抢占接管。
3. **无窗后台常驻自愈**：补强桌面端脱离主窗口的后台守护与系统休眠唤醒后的 `RelayAgent` 快速自愈重连，保证个人电脑作为个人 Agent 宿主随时在线。

### 1.2 与 `harnessRemoteDesign.md` 的明确边界

| 维度 | `docs/harnessRemoteDesign.md`（已推进至 H1b / H2a） | 本规划 `docs/remoteDesktopDesign.md`（RD0 占位） |
| --- | --- | --- |
| **目标对象** | 远程 Linux VPS 的 SSH 终端、原生 CLI/TUI、远端文件栏与本地工作树镜像 | 用户个人电脑（Windows / macOS / Linux）的图形桌面、原生桌面应用与跨端桌面接管 |
| **承载形态** | 仅桌面端（Coda Harness 模块与独立 App），不进 Web 与移动端 | Coda Bot 核心远程适配，覆盖桌面、Android 与线上 Web 接力入口 |
| **复用关系** | 已建立单条多路复用事件流、人机同控（借用/接管/收回）、回合污点护栏（`approval/guard.rs`）与本机端口转发 | **不重复造终端与端口转发**；图形桌面操控直接复用同一套人机控制权模型与回合安全护栏范式 |

---

## 2. 关键架构决策（RD0 草案）

| 编号 | 议题 | 规划方向 |
| --- | --- | --- |
| `RD-D1` | **许可与外部项目红线** | 严守本仓库 **MIT** 许可与 `AGENTS.md`「外部项目只作参考」：绝不引入或静态/动态链接 AGPL-3.0（如 RustDesk 客户端/服务端）或 GPLv3（如 Sunshine）源码；不逆向、不二次分发闭源商业远控软件（如 UU远程）。客户端新增依赖严格限定 MIT / Apache-2.0 / BSD。 |
| `RD-D2` | **分层融合总体架构** | 采用「**原生 MIT Rust 桌面操控 + 复用 `apps/relay` 信令的 WebRTC 轻流媒体（失败自动降级 L3 HTTP 帧流）+ 可插拔外部远控槽位**」的分层路线，兼顾全端（含线上 Web）内嵌体验、Agent 操控精度与重度远控兜底。 |
| `RD-D3` | **Agent 执行位置优先本机** | 跨端接力下 Agent 与工具均在宿主机本机 `codaRuntime` 内执行。喂给多模态模型的桌面视觉输入直接取自宿主机本地无损/高质量抓帧与精确逻辑坐标，不绕道外部远控视频编码流。 |
| `RD-D4` | **画质策略（面向 Agent 与办公）** | 不同于游戏串流的 144fps 帧率优先策略：桌面轻预览流默认**静止 0fps 零带宽（变化驱动）+ 文字锐度优先**，并按当前链路（`lan` 内网直连 vs `relay` 云端中继）自动分级降码率；无订阅者时停止推流（沿用 `executors/browser/session.rs` 模型）。 |
| `RD-D5` | **捕获粒度与防御探测** | 捕获源拆分为全屏与**单窗口捕获**（优先保护主机隐私）；抓屏与硬件编解码能力探测放入独立短生命周期子进程并按硬件指纹缓存，避免显卡驱动异常拖垮主宿主。 |
| `RD-D6` | **输入注入与 Human-First 仲裁** | 仅采用用户态跨平台标准输入 API（Windows `SendInput`、macOS `CGEvent`、Linux X11 / Wayland Portal），**不自研内核键鼠/声卡/手柄/虚拟显示器驱动**（规避 EV/WHQL 签名与杀软对抗）。建立 Human-First 控制权仲裁：主人在本机或远端动鼠标/按键即刻抢占暂停 Agent 桌面执行。 |
| `RD-D7` | **可插拔外部远控槽位** | 遇到 Windows UAC/锁屏穿透或 60fps 重度图形交互时，经进程外桥接一键切换专业外部远控：<br>① **RustDesk（深度适配）**：进程外探测安装与服务、`--get-id` 读取本机 ID、随 `apps/relay` 同步非敏感元数据（ID 与自建中继地址，严禁传密码）、桌面 `rustdesk://`/`--connect` 与 Android Intent 一键直连；<br>② **UU远程等商业客户端（快捷兼容）**：仅做合规的本机/移动端安装探测与一键唤起主界面，不触碰私有协议。 |
| `RD-D8` | **信令复用与能力协商** | WebRTC 信令复用于现有 `apps/relay` 的 `RelayAccount` Durable Object（扩展可选信令帧）与动态 ICE 服务器下发（零硬编码）；建连前支持轻量 UDP 预审与 `FeatureFlag` 版本能力交集协商，WebRTC 建连失败自动回退现有 `apps/relay` L3 帧流通道。 |
| `RD-D9` | **凭据与权限审查** | 一切自建中继 Key、TURN 凭证与可选外部远控凭据一律由 `codaCore` 系统钥匙串 / Android Keystore 保管，**凭据不出 Rust**，中继与设置快照绝不落明文密码。新增原生工具统一走 `packages/bot` `reviewToolCall()` 分级审查（桌面键鼠归高风险，非主人与无人值守定时任务默认拒绝）、`TurnApproval` 授权卡与 `ToolCatalog` / MCP 统一注册。 |
| `RD-D10` | **后台常驻韧性** | 强化 `codaCore::supervisor` 与 `desktopAccount::RelayAgent` 的托盘无窗常驻、系统登录自启（LaunchAgent / 任务计划 / systemd user）及休眠唤醒快速重连心跳。 |

---

## 3. 预留开发空位清单（本次占位范围）

为便于后续按阶段增量落地且保持主干编译零负担，本占位分支预留以下模块与文档空位（**不向 `ToolCatalog` 注册未实现工具、不新增前端假界面或占位文案、不修改现有路由与中继转发行为**）：

| 层级 | 预留位置 | 当前内容（占位期） | 后续阶段落点 |
| --- | --- | --- | --- |
| **立项文档与索引** | `docs/remoteDesktopDesign.md`、`docs/docMap.md`、`docs/readme.md` | 架构规划、决策草案与导航登记 | 随 RD1–RD3 实施同步更新为现行规范 |
| **Rust 后端契约与模块空位** | `crates/codaRuntime/src/remoteDesktop/{mod.rs,readme.md}`、`crates/codaRuntime/src/lib.rs` | `RemoteDesktopProviderKind`、`RemoteDesktopFeatureFlags`、`RemoteDesktopMetadata`、`ControlOwner` 等纯数据契约与边界说明 | RD1 接入外部远控桥接探测与状态；RD2 接入 `executors/desktop/` 与 `builtinTools/desktop.rs`；RD3 接入 WebRTC 轻流媒体 |
| **中继扩展位说明** | `apps/relay/readme.md`、`apps/relay/src/relayAccount.ts` | 在 `DeviceRecord` 与文档中标注可选非敏感 `remoteDesktop` 元数据及 WebRTC 信令帧预留槽位（零运行逻辑改动） | RD1 开放 `remoteDesktop` 非敏感元数据校验；RD3 开放 `rtcOffer`/`rtcAnswer`/`rtcIce` 信令帧 |
| **前端内置工具卡片空位** | `apps/desktop/web/src/components/builtinTools/remoteDesktop/readme.md` | 标注懒加载对话卡片与配置面板目录归属（遵守 `AGENTS.md` 不写占位 UI） | RD1 落地「请求远程接管」卡片与 `deviceLink.vue` 外部远控槽位；RD2/RD3 落地实时画面预览与接管交互 |

---

## 4. 分期实施路线（待后续评审启动）

| 阶段 | 目标范围 | 关键验收边界 |
| --- | --- | --- |
| **RD1：常驻守护 + 外部远控桥接** | 补强 `RelayAgent` 关窗常驻与唤醒自愈；实现 RustDesk 进程外探测/ID 同步/桌面与 Android 一键直连 + UU远程快捷唤起；落地对话内「请求远程接管」工具与授权卡片 | 休眠唤醒后自动恢复接力在线；跨端点击卡片一键拉起外部远控；零 AGPL 代码入库、中继零密码明文 |
| **RD2：原生桌面操控 + L3 轻预览** | 实现 `codaRuntime` 原生 `desktop` 内置工具（全屏/单窗口捕获 + 用户态键鼠注入 + Human-First 仲裁 + `reviewToolCall()` + MCP）；复用 `apps/relay` 推送变化驱动低帧率预览流到桌面/Android/Web 对话卡片 | Agent 完成受控桌面任务；人类动鼠标/按键即刻抢占暂停 Agent；全端卡片可预览并轻点接管 |
| **RD3：WebRTC 轻流媒体升级** | 复用 `apps/relay` DO 承载 WebRTC 信令与动态 STUN/TURN 下发；接入独立探测子进程与 UDP 预审；WebRTC 失败自动降级 RD2 L3 帧流 | 局域网与中继场景交互低延迟流畅；静止 0fps；封 UDP 环境下自动回退不白屏 |

---

## 5. 待决事项与验证边界

1. **基础设施选型待定**：RD3 阶段 WebRTC TURN 中继采用自建 `coturn`、托管 TURN 服务，还是默认仅允许用户自配地址，待 RD3 开工前拍板。
2. **跨平台权限实测待补**：macOS「屏幕录制 + 辅助功能」授权引导、Linux Wayland Portal 输入/捕获适配，以及 Android 端唤起 RustDesk / UU远程的 Intent 参数需在对应阶段真机核验。
3. **本占位分支验证范围**：仅验证文档链接、Rust 编译（`cargo check` / `cargo clippy`）与 `apps/relay` TypeScript 类型检查，不声称已验证任何远控运行时功能。
