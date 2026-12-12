# `codaRuntime::remoteDesktop`

宿主机桌面远程控制的**控制面**模块（仅在 `feature = "remoteDesktop"` 且非移动目标 `not(any(target_os = "android", target_os = "ios"))` 编译），唯一立项与分期规划见 [`docs/remoteDesktopDesign.md`](../../../../docs/remoteDesktopDesign.md)。

## 模块划分

| 文件 | 职责与公开入口 |
| --- | --- |
| `mod.rs` | 共享契约类型（`RoutePolicy`、`MediaPath`、`SessionMode`、`VideoCodec`、`DisplayInfo`、`HostCapabilities`、`SelfHostedServer`、`IceServerConfig`、`IceCandidateWire`、`ViewportSpec`）及 `RemoteDesktopManager` 重导出 |
| `manager.rs` | `RemoteDesktopManager` 控制面状态机与生命周期监管：权威 `hostDeviceId`（复用 `routes::mobileLink::identity::getUniqueDeviceId` 并懒缓存）、账号限频、单待确认窗口（60 秒超时 + `ApprovingGuard` RAII 守卫防确认槽死锁）、单活跃会话与旧会话替换、先原子提交批准再落盘信任设备、确认后按需签发自建 TURN 短期凭据与定时刷新（确认前响应只下发 STUN）、无人值守 PIN 门禁挑战应答、仅查看 / 控制模式切换与宿主机立即暂停/恢复接管、关闭总开关无条件断开会话、查看端与宿主机两条 20 秒心跳 NDJSON 事件流、媒体工作进程异步监管与优雅停服 |
| `security.rs` | `SecurityStore` 安全存储与双向指纹固定：宿主机持久 ECDSA P-256 DTLS 证书（私钥仅存系统钥匙串 `coda_core::credentials::Vault::remoteDesktopDtls`，`<dataDir>/remoteDesktop/hostIdentity.json` 只留证书 DER、指纹、句柄、创建时间与 `notAfterMs`，超过 365 天有效期显式报错而不静默轮换）、自建 TURN 共享密钥钥匙串托管（`Vault::remoteDesktopTurn`）、无人值守 6–8 位 PIN（`ring::pbkdf2` 210,000 次迭代派生校验器存入 `Vault::remoteDesktopPin`，`ring::hmac` + `subtle` 恒定时间挑战应答，5 次连错锁 15 分钟 / 累计 10 次硬锁须本机解锁）、SDP 指纹单值 `sha-256` 严格校验、6 位核对短码、设备信任表及审计日志 |
| `settings.rs` | `SettingsHandle` 持久化宿主机非机密设置（`<dataDir>/remoteDesktop/settings.json`：默认关闭的总开关、公共 STUN 开关、选路策略、信任天数、固定 UDP 端口、`selfHostedServer` 连接串地址端口元数据）；`coda-turn://` 连接串解析与 HMAC-SHA1 TURN REST 短期凭据签发（确认前只构建 STUN，确认后按需签发 TURN） |
| `workerClient.rs` | 媒体面工作进程监管客户端（`WorkerSession`、`runProbe`、`HostToWorker`、`WorkerToHost`）：经 `current_exe()` + `env_clear()` + 匿名管道 + `coda_core::supervisor::processGroup` 隔离拉起 `--coda-remote-desktop-worker` 与 `--coda-remote-desktop-probe`；宿主机 DTLS 私钥仅随 stdin `Init` 帧一次性传入并立即清零 |

## 路由与安全边界（`src/routes/remoteDesktop.rs`）

共注册 19 条 `/api/remoteDesktop/*` 原生路由，绝不进入对外 `/mcp`：

- **会话路由（7 条）**：`GET /status`、`POST /sessions`、`GET /sessions/:id/events`、`POST /sessions/:id/candidates`、`POST /sessions/:id/offer`、`POST /sessions/:id/relay`、`DELETE /sessions/:id`。只允许同账号接力（`RequestSource::Relay`）或本机桌面主人页面（`RequestSource::Local` 且 `appPage && desktop && localClient && localOwner`），显式拒绝本地配对设备（`pairedLocalOnly` 登记 `/api/remotedesktop`）。
- **本机管理路由（12 条）**：`GET` / `POST /settings`、`GET /settings/events`、`POST /settings/confirm`、`POST /settings/disconnect`、`POST /settings/trusted/revoke`、`POST /settings/audit/clear`、`POST /settings/identity/rotate`、`POST /settings/turn`、`POST /settings/turn/test`、`POST /settings/pin`、`POST /settings/mode`。全部登记于 `routes/guard.rs` 的 `relayLocalOnly` 与 `pairedLocalOnly`，并一律再过 `guard::strictLocalWith` 严格本机守卫。
- **两条 NDJSON 事件流**：`GET /sessions/:id/events`（单会话单流，新订阅立即替换旧流）与 `GET /settings/events`（宿主机多订阅广播，初始推送全量快照）均携带 `Cache-Control: no-store, no-transform` 与 `X-Accel-Buffering: no`，空闲每 20 秒输出 `{"type":"heartbeat"}\n` 心跳帧。

## 显示与视频能力

新会话按查看端 `videoCodecs` 与宿主探测结果的交集初始化，保留 H.264 兼容路径。本机设置支持 macOS 虚拟屏权限，撤销时断开会话。Wayland 工作进程额外继承会话总线地址，实际授权仍由 Portal 确认。详见[媒体升级设计](../../../../docs/remoteDesktopMediaDesign.md)。

## 平台探测

状态与本机设置共用 `getProbe()`。本机管理视图的 `missingPermission` 标明下一项待授予的权限。本机设置 POST 的 `openPrivacy` 分支仅在 macOS 上打开固定的屏幕录制或辅助功能设置页，不修改远控配置。查看器读取 `capabilities.platform` 和 `controlSupported`。工作进程沿用环境变量白名单，Unix 额外保留 `XAUTHORITY`、`XDG_SESSION_TYPE` 用于连接 X11 和识别 Wayland。接口语义和权限见[设计 §8](../../../../docs/remoteDesktopDesign.md)。

## 与媒体面的边界

采集、视频编码、WebRTC 与输入等媒体面能力位于独立 crate `crates/codaRemoteDesktop`，由桌面外壳 `coda-desktop` 仅在非移动目标 `product-bot` 下链接并以隐藏参数工作进程运行，重依赖不进入 `coda-runtime`。
