# coda-mobile

Tauri 2 行動端共用 Rust 介面、Android 插件橋接與 iOS 雲端接力回環轉接層。

## 模組

- `protocol`（全平台編譯）：行動端插件與殼層共用的型別、本機回環位址驗證、能力預檢 URL 派生與匯出參數校驗。
- `android`（僅 `cfg(target_os = "android")`）：註冊並封裝 `apps/desktop/mobile/tauriPlugin` 的 Kotlin 插件 `com.coda.mobile.tauri.mobilePlugin`，管理 `MobileHandle<R>`；不對 WebView 暴露通用 Rust invoke 指令。
- `relay`（可選 `relay` feature，全平台／iOS 可編譯）：iOS 瘦客戶端本機回環轉接層（`127.0.0.1:0`、一次性啟動憑證換 `HttpOnly; SameSite=Strict` Cookie、僅提供 App 內建靜態頁並阻斷遠端 HTML／JS／插件進入 WKWebView、Coda 資料通道白名單、SSE／附件逐 chunk 串流與斷連取消、帳號切換／登出世代撤銷，以及對接 `coda-core` `WorkbenchTarget` 的抽象傳輸 trait `RelayTransport`，不落明文憑證檔）。

## 驗證命令

```bash
CARGO_BUILD_JOBS=4 cargo check --locked -p coda-mobile --all-features
CARGO_BUILD_JOBS=4 cargo clippy --locked -p coda-mobile --all-features --all-targets -- -D warnings
CARGO_BUILD_JOBS=4 cargo check --locked -p coda-mobile --target aarch64-linux-android
CARGO_BUILD_JOBS=4 cargo check --locked -p coda-mobile --features relay --target aarch64-apple-ios
CARGO_BUILD_JOBS=4 cargo check --locked -p coda-mobile --features relay --target aarch64-apple-ios-sim
```
