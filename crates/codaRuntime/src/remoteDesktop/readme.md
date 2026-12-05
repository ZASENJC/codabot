# `codaRuntime::remoteDesktop`（RD0 计划占位）

本目录为 **Coda Bot 图形桌面远程适配与原生桌面操控** 预留的原生 Rust 模块空位，唯一立项与分期规划见 [`docs/remoteDesktopDesign.md`](../../../../docs/remoteDesktopDesign.md)。

## 当前状态

- **仅含契约骨架**：`mod.rs` 仅定义 `RemoteDesktopProviderKind`、`DesktopControlOwner`、`RemoteDesktopFeatureFlags` 与 `RemoteDesktopMetadata` 等无副作用类型。
- **零运行时侵入**：尚未接入 `ToolCatalog`、`routes/mod.rs`、`reviewToolCall()` 或后台调度器，不影响现行桌面与移动端构建及运行行为。

## 后续阶段边界

- **RD1**：新增进程外外部远控桥接（RustDesk 探测与 ID 读取、UU远程等合规快捷唤起）与非敏感元数据同步；任何自建服务器 Key 或凭据一律走 `codaCore` 系统钥匙串，明文不出 Rust。
- **RD2**：配合 `executors/desktop/` 与 `builtinTools/desktop.rs` 落地原生 MIT 桌面抓屏（全屏/单窗口）、用户态键鼠注入、Human-First 人机仲裁、L3 低帧率预览流与 `reviewToolCall()` 审查登记。
- **RD3**：接入复用 `apps/relay` 信令的 WebRTC 轻流媒体传输、独立能力探测子进程与自动降级至 RD2 L3 帧流。
