# coda-mobile

这里的 iOS 登录与接力仅供旧 Tauri 外壳兼容。新的 [apps/ios](../../apps/ios/readme.md) 直接使用 [codaRuntime 的手机宿主](../codaRuntime/readme.md)。

Tauri 2 移动端共用 Rust 接口、Android 插件桥接、iOS 登录插件桥接与 iOS 云端接力回环转接层。Android 宿主与打包见 [`apps/desktop/mobile/readme.md`](../../apps/desktop/mobile/readme.md)。

## 模块

- `protocol`（全平台编译）：移动端插件与外壳共用的类型、本机回环地址校验、能力预检 URL 派生与导出参数校验。
- `android`（仅 `cfg(target_os = "android")`）：注册并封装 `apps/desktop/mobile/tauriPlugin` 的 Kotlin 插件 `com.coda.mobile.tauri.mobilePlugin`，管理 `MobileHandle<R>`（同步与供 Android UI 主线程回调投递的 `*Async` 接口）与宿主状态事件（`hostState`）；不对 WebView 暴露通用 Rust invoke 命令。
- `androidVault`（仅 `cfg(target_os = "android")`）：经 `mobileVault.kt` 初始化 `rustls-platform-verifier`（`init_with_env`）并预取全局类引用，以 Android Keystore AES-256-GCM 实现 `keyring_core::api::{CredentialStoreApi, CredentialApi}`；JNI / Keystore 异常一律映射为 `NoStorageAccess`（HTTP 503），绝不降级为明文文件。
- `androidService`（仅 `cfg(target_os = "android")`）：`mobileService.kt` 与外壳 `AndroidHostHandler` 的双向 JNI 生命周期桥接（`extern "system"` 入口包裹 `catch_unwind` 防止跨 FFI 展开中止进程），负责启停本机宿主、同步生命周期修订号与 Activity/WebView 重建状态并确认前台服务。
- `ios`（仅 `cfg(target_os = "ios")`）：Swift 插件 `codaIosAuth`（`apps/desktop/shell/gen/apple/Sources/codaMobile/iosAuthPlugin.swift`）的桥接，回环 OIDC 登录时弹出 `SFSafariViewController`；只给受信任的外壳 Rust 代码用 `IosHandle`，不对 WebView 暴露通用 invoke 命令。
- `relay`（可选 `relay` feature，全平台 / iOS 可编译）：iOS 瘦客户端本机回环转接层（`127.0.0.1:0`、一次性启动凭据换 `HttpOnly; SameSite=Strict` Cookie、只提供 App 内置静态页并阻断远端 HTML / JS / 插件进入 WKWebView、Coda 数据通道白名单、SSE / 附件逐块流式转发与断连取消、账号切换 / 退出的代次撤销），以及对接 `coda-core` `WorkbenchTarget` 的抽象传输 trait `RelayTransport` 与 `RelayAuthHandler`，不落明文凭据文件。
- `iosRelay`（随 `relay` feature 启用，全平台 / iOS 可编译）：基于 `coda-core` `oidc`（iOS Data Protection Keychain `WhenUnlockedThisDeviceOnly` + `WorkbenchTarget`）实现 `OidcRelayTransport`，提供 `AuthRequest::workbench` 登录 / 轮询 / 取消 / 退出、Keychain 持久化与恢复、经 `WorkbenchTarget::getPublicBytes` 读取 SSO 公开 `GET /api/meta` 的可用登录站点（`sites`，缓存 5 分钟，未开放的合作站点拒绝登录）与接力地址（`relay.mode = worker` 取 `workerOrigin`，`server` 取 `relay.origin`，缺省为 SSO 同源）、单次串行刷新（遇 `400 invalid_target` 清会话转重登）与 `resetSession` 代次撤销；只在可选元数据文件保存非敏感的 `(issuer, tenant, subject)` 指针，绝不落地任何凭据。

## 验证命令

```bash
CARGO_BUILD_JOBS=4 cargo check --locked -p coda-mobile --all-features
CARGO_BUILD_JOBS=4 cargo clippy --locked -p coda-mobile --all-features --all-targets -- -D warnings
CARGO_BUILD_JOBS=4 cargo check --locked -p coda-mobile --target aarch64-linux-android
CARGO_BUILD_JOBS=4 cargo check --locked -p coda-mobile --features relay --target aarch64-apple-ios
CARGO_BUILD_JOBS=4 cargo check --locked -p coda-mobile --features relay --target aarch64-apple-ios-sim
```
