# coda-mobile

Android 的 Tauri 2 外壳专用。原生 iOS 见 [apps/ios](../../apps/ios/readme.md)，直接使用 [codaRuntime 的手机宿主](../codaRuntime/readme.md)，不依赖本 crate。

移动端共用协议类型与 Android 插件桥接。Android 宿主与打包见 [`apps/desktop/mobile/readme.md`](../../apps/desktop/mobile/readme.md)。

## 模块

- `protocol`（全平台编译）：移动端插件与外壳共用的类型、本机回环地址校验、能力预检 URL 派生与导出参数校验。
- `android`（仅 `cfg(target_os = "android")`）：注册并封装 `apps/desktop/mobile/tauriPlugin` 的 Kotlin 插件 `com.coda.mobile.tauri.mobilePlugin`，管理 `MobileHandle<R>`（同步与供 Android UI 主线程回调投递的 `*Async` 接口）与宿主状态事件（`hostState`）；不对 WebView 暴露通用 Rust invoke 命令。
- `androidVault`（仅 `cfg(target_os = "android")`）：经 `mobileVault.kt` 初始化 `rustls-platform-verifier`（`init_with_env`）并预取全局类引用，以 Android Keystore AES-256-GCM 实现 `keyring_core::api::{CredentialStoreApi, CredentialApi}`；JNI / Keystore 异常一律映射为 `NoStorageAccess`（HTTP 503），绝不降级为明文文件。
- `androidService`（仅 `cfg(target_os = "android")`）：`mobileService.kt` 与外壳 `AndroidHostHandler` 的双向 JNI 生命周期桥接（`extern "system"` 入口包裹 `catch_unwind` 防止跨 FFI 展开中止进程），负责启停本机宿主、同步生命周期修订号与 Activity/WebView 重建状态并确认前台服务。

## 验证命令

```bash
CARGO_BUILD_JOBS=4 cargo check --locked -p coda-mobile
CARGO_BUILD_JOBS=4 cargo clippy --locked -p coda-mobile --all-targets -- -D warnings
CARGO_BUILD_JOBS=4 cargo check --locked -p coda-mobile --target aarch64-linux-android
```
