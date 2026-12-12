# `components/remoteDesktop` 远程桌面前端模块

本目录承载宿主机桌面远程控制的**查看端查看器**与**宿主机本机确认/控制/状态提示界面**（当前已在 `dev` 分支合入 RD1b、RD1c-1 虚拟指针、RD1c 键鼠控制与无人值守 PIN、RD2a 自建 TURN 中转前端代码实现及审查修复；虚拟指针已通过 Windows DXGI 单屏实机联调，RD1c 与 RD2a 及高 DPI/多屏/GDI 回退/新旧版本互通待 Windows 实机与跨网验收），设计规范、阶段状态与后续分期见 [`docs/remoteDesktopDesign.md`](../../../../../../docs/remoteDesktopDesign.md)，视觉原语与语义 token 遵循 [`docs/designSystem.md`](../../../../../../docs/designSystem.md)。

## 文件清单与职责

- [`remoteDesktopViewer.vue`](remoteDesktopViewer.vue)：远程桌面查看器全屏覆盖层（按需异步懒加载）。负责拉取宿主机状态（确认前零 TURN 凭据）、建立 `RTCPeerConnection` + `<video>` + `control` / `cursor` / `input` / `pointer` DataChannel、执行双向 DTLS 指纹与 6 位短码 fail-closed 核验、`awaitingPin` 挑战应答（强制门控在会话起点已双向固定宿主机指纹之后）、订阅 NDJSON 信令事件流（控制通道连通后立即关闭 HTTP 事件流）、5 秒直连超时按需申请自建 TURN 回退、在网络波动时执行 ICE restart 或控制通道关闭后的干净重建、挂载虚拟指针与键鼠输入控制器，以及仅查看/控制切换、常用快捷键、IME 文本发送、适应窗口 / 1:1 原始像素、全屏与关键帧刷新。
- [`remoteCursor.ts`](remoteCursor.ts)：查看端虚拟指针叠层管理器（RD1c-1 + RD1c 跟手校准）。负责 `cursor` 通道 `shape` / `state` 入站校验、PNG Blob 与 Object URL 缓存（上限 64 个并按插入顺序淘汰释放；容量与宿主机 `viewerShapeCacheCapacity` 一致）、`control` 模式下本地指针零延迟跟手偏移，以及通知外部仅在有效远程光标已绘制时隐藏浏览器原生指针。
- [`remoteInput.ts`](remoteInput.ts)：查看端键鼠输入捕捉与归一化控制器（RD1c）。计算 `<video>` 内容区域映射并将鼠标点击、移动、滚轮归一化至 `[0, 1]` 绝对坐标（移动经 `requestAnimationFrame` 合帧走 `pointer` 通道，点击/滚轮/物理扫描码键走有序 `input` 通道）、分片发送 Unicode 文本与常用组合键，并在失焦、隐藏页签、切回仅查看或卸载时自动补发 `releaseAll` 防卡键。
- [`pinCrypto.ts`](pinCrypto.ts)：无人值守 PIN 客户端密码学证明计算（RD1c）。基于 WebCrypto PBKDF2-SHA-256 + HMAC-SHA-256 计算绑定「随机挑战 + 查看端指纹 + 宿主机指纹」的 hex 证明并在 `finally` 中清零临时字节缓冲。
- [`turnConnectivityTest.ts`](turnConnectivityTest.ts)：本机自建 TURN 三传输协议（UDP / TCP / TLS）5 分钟临时凭据连通性探测工具（RD2a），基于本机短暂 `RTCPeerConnection` 与 `relay` 策略区分「可用 / 密钥不对 / 缺公网映射 / 连不上」。
- [`videoFeedback.ts`](videoFeedback.ts)：计算单个视频流的采样增量、解码耗时和卡顿信号。查看器在确认宿主机支持后上报，见[设计 §5.6](../../../../../../docs/remoteDesktopDesign.md)。
- [`remoteDesktopStats.vue`](remoteDesktopStats.vue)：连接统计浮层，展示媒体路径（局域网 / 直连 / 自建中转 / 官方中转）、中转流量、编码器与硬/软编状态、采集后端、画面分辨率、上屏帧率、宿主机编码帧率、RTT、丢包率、实时码率、编解码耗时与 `abs-capture-time` 参考延迟估算。
- [`hostConfirmModal.vue`](hostConfirmModal.vue)：宿主机本机桌面专用的远程连接确认弹窗。订阅宿主机管理事件流，展示 6 位核对短码、明确标注「自报」的查看端名称、查看端 DTLS 指纹、请求模式与「仅允许查看（不授予键鼠控制）」降级开关、60 秒超时倒计时，以及「拒绝 / 仅本次允许 / 允许并信任此设备」决策。
- [`hostActiveBanner.vue`](hostActiveBanner.vue)：宿主机本机桌面顶部的活跃远程会话提示条，区分显示「正在被远程查看 / 正在被远程控制」、查看端名称与媒体路径，并在允许控制时提供一键「暂停控制 / 恢复控制」接管与一键断开按钮。
- [`viewerIdentity.ts`](viewerIdentity.ts)：查看端身份与指纹固定工具。在 `IndexedDB` 持久化 ECDSA P-256 `RTCCertificate`，在 `localStorage` 持久化已固定的宿主机指纹映射，并提供与宿主机 Rust 侧字节级一致的 SHA-256 指纹规范化、SDP 指纹提取与 6 位短码派生（`deriveShortCode`）。
- [`remoteDesktopApi.ts`](remoteDesktopApi.ts)：查看端与宿主机管理端 HTTP / NDJSON 接口封装（含按需中转凭据、自建 TURN 配置测试、无人值守 PIN 设置及宿主机暂停/恢复控制模式接口）。区分永久错误与可恢复瞬时网络波动，支持 45 秒无字节自动重开与指数退避重连，以及媒体路径、选路策略与指纹短格式展示函数。
- [`remoteDesktopState.ts`](remoteDesktopState.ts)：模块级响应式状态与单流协调器。管理查看器开关与目标信息（`openRemoteDesktopViewer`、`closeRemoteDesktopViewer`、`resolveAuthoritativeHostKey`、`updateRemoteDesktopViewerHostKey`），并为 `hostConfirmModal.vue`、`hostActiveBanner.vue` 与设置页共享宿主机管理状态。

## 多屏与编码

查看器根据宿主机能力与本次 Offer 选择可选视频格式，在「显示器」中切屏或切回 H.264。统计面板展示实际编码、帧传递路径与输出尺寸。Wayland 需在宿主机授权，Mac 虚拟屏需先由本机主人启用。见[媒体升级设计](../../../../../../docs/remoteDesktopMediaDesign.md)。

## 运行边界与安全机制

- **产品归属**：仅在 Coda Bot 桌面、Android、浏览器接力等非独立 App 形态挂载；独立桌面 App（`isStandaloneApp`）与本地配对连接不开放远程桌面。
- **双向指纹固定与 PIN 门禁**：查看端在 `GET /api/remoteDesktop/status` 返回非空 `hostDeviceId` 时，将权威固定键锁定为 `host:<hostDeviceId>`；收到 `pinChallenge` 时强校验本会话起点已在本地固定宿主机指纹且一致，未固定或指纹不一致时立即硬阻断并不弹窗、不计算或发送任何 PIN 证明。
- **Linux Tauri WebView 回退**：通过 `isLinuxDesktop`（仅匹配 Linux Tauri WebKitGTK 内置 WebView，不误判系统浏览器）拦截 WebKitGTK 内建 `RTCPeerConnection`，通过 `openBrowserRelay()` 在系统浏览器打开线上 Web 首页，浏览器单独登录并选择接力设备。
- **macOS 本机授权**：设备互联面板经 `openRemoteDesktopPrivacy()` 打开对应系统设置，回到应用时仅刷新权限相关字段。
- **跨平台查看**：按宿主机的 `capabilities.platform` 显示快捷键。缺少输入权限时仅申请查看，旧版 Windows 宿主机继续使用原流程。详见[设计 §8](../../../../../../docs/remoteDesktopDesign.md)。
- **关联入口**：接力设备列表入口位于 [`../relayDialog.vue`](../relayDialog.vue)，宿主机本机管理分区（三层设置：基础「启用远程控制 / 无人值守访问密码 / 已信任设备」、自建服务器连接串与连通性测试、高级「公共 STUN / 选路策略 / 固定 UDP 端口 / 手动 TURN / 证书指纹 / 审计记录」）位于 [`../settings/panels/deviceLink.vue`](../settings/panels/deviceLink.vue)。

## 后续分期

- **RD2c**：官方有限中转节点（`apps/relay` `POST /__relay/turn`），待设计 §11 B10 额度拍板后推进。
- **RD4**：快捷键面板与宏、修饰键映射、移动端触控板与额外按键行、剪贴板与文件传输面板。
