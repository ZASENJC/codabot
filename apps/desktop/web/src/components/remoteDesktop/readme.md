# `components/remoteDesktop` 远程桌面前端模块

本目录承载宿主机桌面远程控制的**查看端查看器**与**宿主机本机确认/状态提示界面**（当前阶段为 RD1b 仅查看闭环；RD1c-1 查看端虚拟指针叠层已合入 `dev` 并通过 Windows DXGI 单屏实机联调验收，高 DPI/多屏/GDI/跨版本待补验），设计规范与后续分期见 [`docs/remoteDesktopDesign.md`](../../../../../../docs/remoteDesktopDesign.md)，视觉原语与语义 token 遵循 [`docs/designSystem.md`](../../../../../../docs/designSystem.md)。

## 文件清单与职责

- [`remoteDesktopViewer.vue`](remoteDesktopViewer.vue)：远程桌面查看器全屏覆盖层（按需异步懒加载）。负责拉取宿主机状态、建立 `RTCPeerConnection` + `<video>` + `control` / `cursor` DataChannel、执行双向 DTLS 指纹与 6 位短码 fail-closed 核验、订阅 NDJSON 信令事件流（控制通道连通后立即关闭 HTTP 事件流）、在网络波动时执行 ICE restart 或控制通道关闭后的干净重建、挂载虚拟指针叠层，以及适应窗口 / 1:1 原始像素、全屏与关键帧刷新。
- [`remoteCursor.ts`](remoteCursor.ts)：查看端虚拟指针叠层管理器（RD1c-1）。负责 `cursor` 通道 `shape` / `state` 入站校验、PNG Blob 与 Object URL 缓存（上限 64 个并按插入顺序淘汰释放；容量与宿主机 `viewerShapeCacheCapacity` 一致，宿主机据此镜像并重发被淘汰的形状），以及通过 `requestAnimationFrame` 合帧计算 `<video>` 内容区裁切与热点对齐绘制。
- [`remoteDesktopStats.vue`](remoteDesktopStats.vue)：连接统计浮层，展示媒体路径（局域网 / 直连 / 自建中转）、编码器与硬/软编状态、采集后端、画面分辨率、上屏帧率、宿主机编码帧率、RTT、丢包率、实时码率、编解码耗时与 `abs-capture-time` 参考延迟估算。
- [`hostConfirmModal.vue`](hostConfirmModal.vue)：宿主机本机桌面专用的远程查看确认弹窗。订阅宿主机管理事件流，展示 6 位核对短码、明确标注「自报」的查看端名称、查看端 DTLS 指纹、60 秒超时倒计时，以及「拒绝 / 仅本次允许 / 允许并信任此设备」决策。
- [`hostActiveBanner.vue`](hostActiveBanner.vue)：宿主机本机桌面顶部的活跃远程查看提示条，显示查看端名称、模式与媒体路径，并提供一键断开按钮。
- [`viewerIdentity.ts`](viewerIdentity.ts)：查看端身份与指纹固定工具。在 `IndexedDB` 持久化 ECDSA P-256 `RTCCertificate`，在 `localStorage` 持久化已固定的宿主机指纹映射，并提供与宿主机 Rust 侧字节级一致的 SHA-256 指纹规范化、SDP 指纹提取与 6 位短码派生（`deriveShortCode`）。
- [`remoteDesktopApi.ts`](remoteDesktopApi.ts)：查看端与宿主机管理端 HTTP / NDJSON 接口封装。区分永久错误（如 `400/401/403/404/410` 或连续重试超限）与可恢复瞬时网络波动，支持 45 秒无字节自动重开与指数退避重连，以及媒体路径、选路策略与指纹短格式展示函数。
- [`remoteDesktopState.ts`](remoteDesktopState.ts)：模块级响应式状态与单流协调器。管理查看器开关与目标信息（`openRemoteDesktopViewer`、`closeRemoteDesktopViewer`、`resolveAuthoritativeHostKey`、`updateRemoteDesktopViewerHostKey`），并为 `hostConfirmModal.vue`、`hostActiveBanner.vue` 与设置页共享宿主机管理状态（首次以 `GET /api/remoteDesktop/settings` 拉取快照，仅在启用远程控制或存在待确认/活跃会话时按需开启 `/api/remoteDesktop/settings/events` NDJSON 事件流，按引用计数启停）。

## 运行边界与安全机制

- **产品归属**：仅在 Coda Bot 桌面、Android、浏览器接力等非独立 App 形态挂载；独立桌面 App（`isStandaloneApp`）与本地配对连接不开放远程桌面。
- **双向指纹固定与权威宿主机键**：查看端在 `GET /api/remoteDesktop/status` 返回非空 `hostDeviceId` 时，将本次会话的权威固定键锁定为 `host:<hostDeviceId>`（避免浏览器接力同源下多台宿主机互相覆盖），并在 `POST /api/remoteDesktop/sessions` 返回后核对 `hostDeviceId`、回显的查看端指纹、6 位短码及 `answer` / `ready` 阶段宿主机指纹，任一缺失或不一致均 fail-closed 中止并 `DELETE` 断开会话。
- **Linux Tauri WebView 回退**：通过 `isLinuxDesktop`（仅匹配 Linux Tauri WebKitGTK 内置 WebView，不误判系统浏览器）拦截 WebKitGTK 内建 `RTCPeerConnection`，引导在系统浏览器中打开带有 `#/remoteDesktop` 的目标地址直接进入查看器。
- **关联入口**：接力设备列表入口位于 [`../relayDialog.vue`](../relayDialog.vue)，宿主机本机管理分区（「启用远程控制」、公共 STUN、选路策略、信任有效期、重置宿主机证书、已信任设备与会话审计记录）位于 [`../settings/panels/deviceLink.vue`](../settings/panels/deviceLink.vue)。

## 后续分期

- **RD1c**：仅查看 / 控制模式切换、键鼠输入回传与无人值守 PIN（RD1c-1 光标分离与虚拟指针叠层已合入 `dev` 并通过 Windows DXGI 单屏实机联调验收，高 DPI/多屏/GDI/跨版本待补验）。
- **RD4**：快捷键面板与宏、修饰键映射、移动端触控板与额外按键行、剪贴板与文件传输面板。
