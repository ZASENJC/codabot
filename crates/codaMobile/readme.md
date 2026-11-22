# coda-mobile

Tauri 2 行動端共用 Rust 介面與插件橋接。

## 模組

- `protocol`（全平台編譯）：行動端插件與殼層共用的型別、本機回環位址驗證、能力預檢 URL 派生與匯出參數校驗。
- `android`（僅 `cfg(target_os = "android")`）：註冊並封裝 `apps/desktop/mobile/tauriPlugin` 的 Kotlin 插件 `com.coda.mobile.tauri.mobilePlugin`，管理 `MobileHandle<R>`；不對 WebView 暴露通用 Rust invoke 指令。

## 驗證命令

```bash
CARGO_BUILD_JOBS=4 cargo check --locked -p coda-mobile
CARGO_BUILD_JOBS=4 cargo clippy --locked -p coda-mobile --all-targets -- -D warnings
CARGO_BUILD_JOBS=4 cargo check --locked -p coda-mobile --target aarch64-linux-android
```
