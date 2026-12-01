# coda-mobile

Tauri 2 行動端共用 Rust 介面、Android 插件橋接與 iOS 雲端接力回環轉接層。

## 模組

- `protocol`（全平台編譯）：行動端插件與殼層共用的型別、本機回環位址驗證、能力預檢 URL 派生與匯出參數校驗。
- `android`（僅 `cfg(target_os = "android")`）：註冊並封裝 `apps/desktop/mobile/tauriPlugin` 的 Kotlin 插件 `com.coda.mobile.tauri.mobilePlugin`，管理 `MobileHandle<R>` 與宿主狀態事件（`hostState`）；不對 WebView 暴露通用 Rust invoke 指令。
- `androidVault`（僅 `cfg(target_os = "android")`）：透過 `mobileVault.kt` 初始化 `rustls-platform-verifier`（`init_with_env`）與預取全域類引用，並以 Android Keystore AES-256-GCM 實作 `keyring_core::api::{CredentialStoreApi, CredentialApi}`；JNI／Keystore 異常一律映射為 `NoStorageAccess`（HTTP 503），絕不降級為明文檔。
- `androidService`（僅 `cfg(target_os = "android")`）：`mobileService.kt` 與殼層 `AndroidHostHandler` 的雙向 JNI 生命週期橋接，負責啟停本機宿主、同步生命週期修訂號及確認前台服務。
- `relay`（可選 `relay` feature，全平台／iOS 可編譯）：iOS 瘦客戶端本機回環轉接層（`127.0.0.1:0`、一次性啟動憑證換 `HttpOnly; SameSite=Strict` Cookie、僅提供 App 內建靜態頁並阻斷遠端 HTML／JS／插件進入 WKWebView、Coda 資料通道白名單、SSE／附件逐 chunk 串流與斷連取消、帳號切換／登出世代撤銷，以及對接 `coda-core` `WorkbenchTarget` 的抽象傳輸 trait `RelayTransport` 與 `RelayAuthHandler`，不落明文憑證檔）。
- `iosRelay`（隨 `relay` feature 啟用，全平台／iOS 可編譯）：基於 `coda-core` `oidc`（iOS Data Protection Keychain `WhenUnlockedThisDeviceOnly` + `WorkbenchTarget`）實作 `OidcRelayTransport`，提供 `AuthRequest::workbench` 登入／輪詢／取消／登出、Keychain 持久化與還原、SSO `/api/sso/account/relay` `workerOrigin` 解析、單次串行刷新與 `resetSession` 世代撤銷；僅於可選元資料檔保存非敏感 `(issuer, tenant, subject)` 指標，絕不落地任何憑證。

## 驗證命令

```bash
CARGO_BUILD_JOBS=4 cargo check --locked -p coda-mobile --all-features
CARGO_BUILD_JOBS=4 cargo clippy --locked -p coda-mobile --all-features --all-targets -- -D warnings
CARGO_BUILD_JOBS=4 cargo check --locked -p coda-mobile --target aarch64-linux-android
CARGO_BUILD_JOBS=4 cargo check --locked -p coda-mobile --features relay --target aarch64-apple-ios
CARGO_BUILD_JOBS=4 cargo check --locked -p coda-mobile --features relay --target aarch64-apple-ios-sim
```
