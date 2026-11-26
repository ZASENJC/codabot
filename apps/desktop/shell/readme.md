# Coda Bot Desktop Shell (`@coda/desktop`)

`@coda/desktop` 是 Coda Bot 的 Tauri 2 桌面外壳。Rust 管理窗口、网关、业务 sidecar 的生命周期与更新交接。

## 目录结构

### Rust 宿主

`coda-desktop` crate 拆為共用程式庫（`coda_desktop_lib`，`crate-type = ["staticlib", "cdylib", "rlib"]`）與薄桌面執行檔：

- `src/lib.rs` 公開全平台共用導航政策與頁面世代接口 `navigation`（`src/navigation.rs`：`NavigationPolicy`、`PagePhase`、`loopback_url`），透過 `#[cfg(desktop)]`／`#[cfg(mobile)]` 隔離桌面與行動端模組，並以 `#[cfg_attr(mobile, tauri::mobile_entry_point)] pub fn run()` 分派啟動入口；`Cargo.toml` 按目標拆分依賴，行動端不連結 `coda-core`、`coda-host`、`single-instance`、`deep-link`、`dialog`、`tray-icon`、Windows／Unix 桌面原生依賴。
- `src/main.rs` 僅保留 Windows 子系統屬性並呼叫 `coda_desktop_lib::run()`；`src/desktop.rs` 承接桌面 Tauri 2 宿主啟動、`CODA_UPDATE_TRANSACTION` 早期移除與退出守衛；`src/mobile.rs` 為行動端最小啟動骨架（供 H 在行動工作流掛接 Android 前台服務插件與 iOS 瘦客戶端）。
- `src/layout.rs` 從執行檔推算資源與安裝根，並統一透過 `coda_core::storage::DataRoots::resolve` 解析資料目錄與 Bot 工作區（覆寫環境變數若為相對路徑先依當前目錄轉絕對）；安裝版由 `src/child.rs` 啟動包內的 Bun（不找 PATH）並注入解析後的目錄，同時透過父子私有控制通道以 `coda_core::lease::Leases` 擔任工作區占用單一權威（`type:"workspaceLease"`，重啟 sidecar 後父進程內租約狀態維持一致，通道故障直接報錯且不靜默降級），並以同一通道的 `type:"clipboard"` 幀由 `src/clipboard.rs`（arboard）代 Bun 讀寫系統剪貼簿文字（`src/clipboard.ts` 對接 `DesktopRuntime`，逾時或失敗回 503；圖片剪貼簿尚未接入），並啟動僅綁 `127.0.0.1:0` 的本機受信代理（以每代隨機 256-bit `providerProxyToken` 經 `boot` 幀連同 `accountVault`、`relayAgent` 交付，不進環境變數與日誌），統一掛載 `coda_core::offlineProviders::OfflineProviderProxy`（離線自訂供應商 API Key 遷入 OS 鑰匙串與出站代發）、`coda_core::desktopAccount`（`/_control/account/*` 與 `/a/{gateway,workbench,relay-cloud,relay-lan}`，桌面 SSO 憑證遷入 OS 鑰匙串並由 Rust 代發帶憑證請求、不提供 `getToken`）及 `coda_core::desktopAccount::RelayAgent`（`/_control/relay/*`，接管出站 `/__relay/agent` WebSocket 並以 loopback 回呼交由 Bun 轉發），通道／代理／鑰匙串故障一律直接報錯且絕不靜默降級回舊加密檔；`src/sidecar.ts` 透過 `@coda/server/desktopAccountVault` 掛接該權威並使用同一個 `@coda/server/app` 和 `connection.ts`（目前僅完成靜態編譯與型別檢查，OS 鑰匙串／真實 SSO／接力端到端實測尚待執行）。頁面只連動態 loopback 業務端口，父子透過繼承的管道交接導航、ready、協議與控制幀；不向本機網路開設額外指令介面。`src/window.rs` 負責主視窗、托盤、關窗隱藏及深鏈轉送，導航與外部連結核對委派至 `NavigationPolicy`。

每個受管 Bun 有獨立的 `coda_host::control::Supervisor`（以 `Supervisor::withBridges()` 掛載雙向 `pluginService`/`pluginBrowser` 橋接）。父端以每代獨立有界 stdin writer 執行緒輸出幀，stdout 單行讀取上限對齊 `controlChannelMaxLineBytes`（超長行靜默丟棄、大載荷處理後縮回緩衝）；驗證該代私有前綴才處理 `type:"pluginHost"` 與橋接回覆，回覆只走原代 stdin，世代結束即先關本代 writer 再釋放 `Supervisor`。Bun 僅在 boot 帶 `pluginHost:1` 時接上 `@coda/host/control` 與 `@coda/server/pluginHostBridges`，不經頁面、HTTP 或更新助手。這是插件宿主的連線，不代表 webFetch、Coda 及 MCP 已完成產品驗收。

Windows 的 Tauri 主窗不顯示系統標題列。頁內按鈕可最小化、最大化／還原及關窗隱藏；只允許當前 loopback 主頁操作自己的視窗，不開通用 invoke。拖帶交給 WebView2 的 `app-region`，邊緣縮放交給 Tauri，未提供滑過最大化鈕的 Win11 貼齊選單。沿用原頁面不透明的 Coda 背景及 36px 高拖帶、46px 寬按鈕，深／淺主題不依賴 Mica；保留藍色系統外框及陰影，不指定強調色。使用者在 Windows 测试机 的 Win11 互動桌面開啟 `wTheme572361fa`，口頭確認「頂欄已經正常了」，無截圖存檔；DWM 回報 `HRESULT=0`、`DWMWA_SYSTEMBACKDROP_TYPE=0`（AUTO），Mica 未確認。此批未逐項驗收所有視窗操作。macOS 的 Tauri 主窗維持 `TitleBarStyle::Overlay` 與 40px 拖帶，背景啟用 `Effect::LiquidGlassRegular`（macOS 26+ 原生液態玻璃）並自動回退至 `Effect::UnderWindowBackground`（macOS 13–15 原生毛玻璃）；透過 `macChrome.js` + `macChrome.rs`（僅限當前 loopback 主頁頂層 frame 的 `WKScriptMessageHandler` `codaWindow`，不開通用 invoke）承接 `.electrobun-webkit-app-region-drag` 原生視窗拖動（`performWindowDragWithEvent:`）、依系統偏好 `AppleActionOnDoubleClick` 執行的雙擊縮放／最小化、即時 `NSWindow`／`NSApp` 深淺色與跟隨系統外觀同步（`appearance:light|dark|system`，並透過 `NSDistributedNotificationCenter` 的 `AppleInterfaceThemeChangedNotification` + `NSUserDefaults["AppleInterfaceStyle"]` 向前端回報真實系統深淺狀態，避免 `NSWindow.appearance` 污染 `prefers-color-scheme`）、原生全螢幕／平鋪視窗行為（`FullScreenPrimary | Managed | FullScreenAllowsTiling`）與重載後可恢復的全螢幕頂欄邊距連動（`sync`），並向前端標記 `html.macGlass` 啟用通透底層樣式（遵循 `prefers-reduced-transparency` 回退）；原生選單列由 `macMenu.rs` 提供（`⌘,`、`⌘N`、`⌘R`、`⌘Q` 及系統編輯／視窗角色，字標停留與非主頁狀態下不搶先顯窗或誤派發）；啟動階段另由 `macSplash.rs` 顯示螢幕正中四周漸隱的原生毛玻璃「Coda.」啟動字標（`NSVisualEffectView` + 內切橢圓餘弦遮罩 + 三團漂移光暈，跟隨 `settings.json` 的 `ui.theme`），期間主視窗隱藏建立，頁面經 `Ready` 回報就緒並滿足最短 0.5 秒停留（最長 20 秒兜底）後淡出字標（`0.28s`）並於 `90ms` 時停用系統預設開窗縮放、原地交叉淡入主視窗（`0.16s`），同時派發 `coda:window-reveal` 由前端銜接快速馬賽克模糊漸清晰揭幕。隔離驗證先在新資料目錄的 `settings.json` 寫 `{"settings":{"setupGuideDone":true}}`，不改使用者設定。

- 开发数据默认保存在当前工作树的 `.tauriDev/`，可用 `CODA_DEV_ROOT` 整体切换。插件产物取自 `build/{tools,nodes,ext,agents,modules}/`，MCP 与技能从源码加载。
- 發布樹介面：`bun run --cwd apps/desktop/shell package:tauri`。版本由共用配置解析；未指定建置 hash 時自動產生，未提供 `CODA_DESKTOP_UPDATE_HELPER` 時由 Cargo 建置。助手隨包置於 `Resources/app/`，與 Bun 一起在封包前簽名。macOS 本機建置（未設 `macCodesign=1`/`0` 且非 CI）會自動選用本機既有簽名證書（`Developer ID Application` 優先，其次 `Apple Development`，不觸發公證）以固定簽名識別、避免每次重裝變更 ad-hoc CDHash 觸發 macOS 登入鑰匙串重複授權，必要時可傳 `macCodesign=0` 或 `APPLE_SIGNING_IDENTITY=-` 顯式退回 ad-hoc。工作台固定使用已安裝的簽名包。產物在 `build/desktop/tauri/<macArm64|windowsX64|linuxX64>/`，Mac 為 `Coda Bot.app` 與 `macos-arm64-CodaBot.dmg`，其他平台是 `CodaBot/`。版本檔在 bundle 的 `Resources/version.json`。
- 內測直接安裝 Tauri，不從 Electrobun 跨引擎換裝。已安裝 Tauri 的自身更新仍使用原有信任公鑰與獨立 `tauri-update` 清單。`src/{update,handoff,page}.rs` 只以當次可信主文件確認就緒及保存批准；原 apply 回應 flush、舊服務退出後才可提交。已有批准在同一頁再進入 Work 或開啟背景工作區也會失效。遠端離線錯誤頁不代表本地啟動失敗。
- 每代 Bun 使用 Windows Job 或 Unix 私有程序群；只有 Tauri 在 Unix 讓受管 Chrome 留在同群。宿主執行的每條 Bash 命令都有獨立程序群，支援取消與逾時。執行命令前，隨包 `shellJob` 在該代私有目錄登記；宿主封存目錄阻止新命令，只探測登記的群，不依檔內 PID 殺程序。背景後代未退出即取消交接，原 Bun 尚在則恢復接單；新版回滾必須等候，不能同時啟動舊版。所有可攔截退出也在 `ExitRequested` 等 Bun 與後代停妥才放行，失敗保留原代且可再試，`Exit` 只記錄未停妥狀態。舊 PGID 若由無關程序群重用，可能保守誤擋交接，不會據記錄終止該群。
- macOS Tauri→Tauri 實機換裝未驗證（檢查到 v0.0.2-dev.18，未下載／套用）。原生對話框、剪貼簿、浮窗、音訊、平台視覺及既有資料仍須分別驗收。

## 开发、构建与更新

`bun run dev`、`bun run dev:server` 和 `bun run dev:desktop` 共用 `apps/desktop/shell/scripts/dev.ts`。Rust 宿主监管从源码运行的 Bun sidecar，Vite 提供前端热更新。`bun run build` 与 `bun run build:desktop` 组装当前平台的 Tauri 应用（macOS 同时生成 DMG）。`bun run package` 与 `bun run package:desktop` 经桌面包的 `scripts/release.ts --packageOnly` 生成本机安装包。

根 `appVersion.ts` 解析版本（`appVersion` 环境变量优先，默认取根 `package.json` 的 `version`）；`apps/desktop/shell/tauri.conf.json` 定义应用名与 bundle ID，`apps/desktop/shell/scripts/desktopConfig.ts` 汇总桌面构建配置。

沿用既有 Tauri 的 bundle ID `local.coda.desktop`、签名与安装位置。桌面更新只读写 `stable-<平台>-<架构>-tauri-*`；Electrobun 用户需手动安装 Tauri 版。应用数据、账号凭据与工作台签名包继续按原 Tauri 规则管理。

## 安装约定

- **独立数据目录**：生产环境数据目录固定位于安装目录的 `data/`（Windows 与 `app/` 同级，macOS 位于 `.app` 所在目录，Linux 系统级只读安装回退到 `<XDG_DATA_HOME 或 ~/.local/share>/coda-bot/data`），更新安装或 `.deb` 覆盖安装均不覆盖用户数据（见 [AGENTS.md §Server（`apps/desktop/server`）](../../../AGENTS.md)）。
- **构建 Origin 配置**：构建桌面应用时须显式设置 `CODA_DESKTOP_ACCOUNT_ORIGIN`（以及网关与工作台 Origin），不得把 `/sso/` 页面路径当作 Origin 或回退到旧域名（见 [AGENTS.md §本地测试与桌面落地](../../../AGENTS.md)）。
- **本地清理与安装边界**：本地重装与构建清理只限本项目桌面 APP 与构建产物，必须保留数据库、工程、素材、凭据与配置（见 [AGENTS.md §本地测试与桌面落地](../../../AGENTS.md)）。
- **文件操作规范**：自有脚本与运行时代码统一使用 `@coda/file`（及 `@coda/file/bun`）读写磁盘（见 [AGENTS.md §模块边界](../../../AGENTS.md)）。

## 相关文档

- [开发与构建指南](../../../docs/development.md)
- [模块边界说明](../../../docs/moduleBoundaries.md)
- [三租户身份与 Cloud SSO](../../../docs/cloudSso.md)
- [跨端接力与工程清单](../../../docs/crossDeviceHandoff.md)
