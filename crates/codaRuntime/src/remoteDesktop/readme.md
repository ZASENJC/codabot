# `codaRuntime::remoteDesktop`（RD0.1 规划中，立项分支占位）

宿主机桌面远程控制的**控制面**模块空位，唯一立项与分期规划见 [`docs/remoteDesktopDesign.md`](../../../../docs/remoteDesktopDesign.md)。

## 当前状态

- **仅含契约骨架**：`mod.rs` 只定义 `RoutePolicy`、`MediaPath`、`SessionMode`、`VideoCodec`、`DisplayInfo`、`HostCapabilities` 与 `SelfHostedServer` 等无副作用类型。
- **零运行时侵入**：未注册路由、工具或后台任务；按 `AGENTS.md`「立项分支」只留在立项分支，不先于实现进入 `dev`。

## 后续落点

- **本模块（控制面）**：会话管理、授权与宿主机确认、信令转交、设置与会话审计；路由放在 `routes/remoteDesktop.rs`（`/api/remoteDesktop/*`，守卫登记见设计文档 §7）。
- **媒体面不放这里**：采集、编码、WebRTC、输入注入、剪贴板与文件，计划放在独立 crate `crates/codaRemoteDesktop`，由 `coda-desktop` 以隐藏参数工作进程启动，重依赖不进 `codaRuntime`。
