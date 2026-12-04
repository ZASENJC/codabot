# Coda Bot Desktop Shell (`@coda/desktop`)

`@coda/desktop` 是 Coda Bot 的 Tauri 2 桌面外壳。自 N5-B（`checkpoint/20261201/singleRustHost/01`）起桌面只运行一个 Rust 宿主，安装包不含 Bun：外壳管理窗口、本机回环网关、全部原生业务资源（`crates/codaRuntime`）的生命周期与更新交接。

## 目录结构

### Rust 宿主

`coda-desktop` crate 拆為共用程式庫（`coda_desktop_lib`，`crate-type = ["staticlib", "cdylib", "rlib"]`）與薄桌面執行檔：

- `src/lib.rs` 公開全平台共用導航政策與頁面世代接口 `navigation`（`src/navigation.rs`：`NavigationPolicy`、`PagePhase`、`loopback_url`），透過 `#[cfg(desktop)]`／`#[cfg(mobile)]` 隔離桌面與行動端模組，並以 `#[cfg_attr(mobile, tauri::mobile_entry_point)] pub fn run()` 分派啟動入口；`Cargo.toml` 按目標拆分依賴，桌面直接依賴 `coda-core`、`coda-runtime`、`coda-contracts`，行動端改連 `coda-mobile` 且不連結桌面原生依賴。
- `src/main.rs` 保留 Windows 子系統屬性，先依序處理三種隱藏工作模式（`coda_runtime::plugins::tryRunCompilerWorker` 插件編譯、`docExtract::tryRunDocExtractWorker` 文件抽取、`mcpServer::tryRunStdioWorker` 對外 MCP stdio），否則呼叫 `coda_desktop_lib::run()`；`src/desktop.rs` 承接桌面 Tauri 2 宿主啟動、`CODA_UPDATE_TRANSACTION` 與 `CODA_SMOKE_ISOLATED` 早期移除及退出守衛（僅當同時設定 `CODA_SMOKE_ISOLATED=1` 且 `CODA_DATA_DIR` 非空時進入啟動檢查隔離模式：將應用識別碼派生為 `.smoke.<hash>`、跳過單實例鎖插件與啟動期 `staged` 自動換裝，並於 `window.rs` 啟用無痕與隔離的 Windows `WebView2` 資料目錄，避免阻斷本機已開啟的日常實例）；`src/mobile.rs` 是 Android 行程內單 Rust 宿主組裝（`coda_runtime::mobile::MobileHost` + `coda_mobile::androidService` JNI 生命週期橋）。
- `src/layout.rs` 從執行檔推算資源與安裝根（安裝版資源在 macOS `Resources/app`、其他平台 `app/`），並統一透過 `coda_core::storage::DataRoots::resolve` 解析資料目錄與 Bot 工作區（覆寫環境變數若為相對路徑先依當前目錄轉絕對）。
- `src/child.rs` 的 `Backend` 持有 `coda_core::supervisor::runtime::GatewayHost` 與組合根 `Native`：啟動時建立 `Native` 與穩定回環網關，通知主視窗打開公開回環位址；退出與更新交接時按依賴順序冪等釋放網關、排程器、A2A 任務、活躍回合、外部 MCP、瀏覽器、背景插件、QuickJS 插件池、LAN TLS／雲端接力、對外 MCP 監聽，最後 `Leases::releaseAll()`。N5-B 已移除 Bun sidecar 的啟動、控制通道、心跳與重啟。
- `src/native.rs` 是組合根：建立 `DesktopAccountAuthority`（桌面 SSO 憑證存 OS 鑰匙串、由 Rust 代發帶憑證請求、不提供 `getToken`）、`OfflineProviderStore`、模型授權、`SettingsStore`、記憶、外部 MCP（`McpClients`）、瀏覽器／ffmpeg／ASR 原生執行器、`PluginRuntime`（v2 插件在 `crates/codaPluginHost` 的 QuickJS 中執行）、`NativeLink`（LAN TLS 與 `RelayAgent` 接力）、`RemoteClient`（連接另一台電腦）與 `McpHost`，以 `coda_runtime::desktop::routesWithRegistry` 與 `ControlRoutes` 組成全部業務路由，再經 `GatewayHost::ensureStartedWith(.. withNativeRoutes(..).withStaticPage(assets/web))` 啟動網關，最後啟動 `BackgroundPlugins` 與 `BotScheduler`。工作區占用由行程內 `coda_core::lease::Leases` 單一持有；剪貼簿文字經 `Shell` trait 在 blocking worker 呼叫 `src/clipboard.rs`（arboard，圖片剪貼簿尚未接入）。鑰匙串故障一律直接報錯，不靜默降級回舊加密檔。
- 頁面只連公開回環入口；不向本機網路開設額外指令介面。`src/window.rs` 負責主視窗、托盤、關窗隱藏及深鏈轉送，導航與外部連結核對委派至 `NavigationPolicy`。
- `src/` 僅保留 Rust 宿主與視窗腳本（`macChrome.js`、`winChrome.js`）；sidecar 時期的 `src/{clipboard,protocol,saveFile,updater}.ts`、`src/update/linuxInstaller.ts`，以及 `package.json` 的 `@coda/server`/`express` 等依賴與 `desktopConfig.ts` 的 Bun 建置段均已移除。

Windows 的 Tauri 主窗不顯示系統標題列。頁內按鈕可最小化、最大化／還原及關窗隱藏；只允許當前 loopback 主頁操作自己的視窗，不開通用 invoke。`winChrome.js` 經 `chrome.webview.postMessage` 只能發 JSON 字串（`["codaWindow",動作]` 先 `JSON.stringify`），`winChrome.rs` 以 `TryGetWebMessageAsString` 讀取：wry 的 IPC 處理器先於 `codaWindow` 註冊，讀到陣列等非字串消息會回錯誤，WebView2 隨即不再呼叫後註冊的處理器（v0.1.0 三鈕全部無效即因此）。這串字也會被 wry 轉交 Tauri IPC，解析失敗只在頁面 console 留一條錯誤。拖帶交給 WebView2 的 `app-region`，邊緣縮放交給 Tauri，未提供滑過最大化鈕的 Win11 貼齊選單。沿用原頁面不透明的 Coda 背景及 36px 高拖帶、46px 寬按鈕，深／淺主題不依賴 Mica；保留藍色系統外框及陰影，不指定強調色。三鈕（最小化、最大化／向下還原、關窗隱藏且行程保留）已以真實滑鼠點擊驗收；Mica 背景未確認。macOS 的 Tauri 主窗維持 `TitleBarStyle::Overlay` 與 40px 拖帶，背景啟用 `Effect::LiquidGlassRegular`（macOS 26+ 原生液態玻璃）並自動回退至 `Effect::UnderWindowBackground`（macOS 13–15 原生毛玻璃）；透過 `macChrome.js` + `macChrome.rs`（僅限當前 loopback 主頁頂層 frame 的 `WKScriptMessageHandler` `codaWindow`，不開通用 invoke）承接 `.electrobun-webkit-app-region-drag` 原生視窗拖動（`performWindowDragWithEvent:`）、依系統偏好 `AppleActionOnDoubleClick` 執行的雙擊縮放／最小化、即時 `NSWindow`／`NSApp` 深淺色與跟隨系統外觀同步（`appearance:light|dark|system`，並透過 `NSDistributedNotificationCenter` 的 `AppleInterfaceThemeChangedNotification` + `NSUserDefaults["AppleInterfaceStyle"]` 向前端回報真實系統深淺狀態，避免 `NSWindow.appearance` 污染 `prefers-color-scheme`）、原生全螢幕／平鋪視窗行為（`FullScreenPrimary | Managed | FullScreenAllowsTiling`）與重載後可恢復的全螢幕頂欄邊距連動（`sync`），並向前端標記 `html.macGlass` 啟用通透底層樣式（遵循 `prefers-reduced-transparency` 回退）；原生層同時在玻璃視圖與 `WKWebView` 之間掛載隨視窗同步縮放的半透明底層色膜（跟隨主題與「降低透明度」設定，頁面僅在主題模糊漸顯切換期間短暫承接實色底板（Coda 與模組頁面的圓形遮罩切換直接透出原生玻璃）），並改以原生 `NSWindow` 全螢幕與實時縮放通知（`NSWindowWillStartLiveResizeNotification`／`NSWindowDidEndLiveResizeNotification` → `html.macLiveResizing`）取代 `WindowEvent::Resized` 輪詢，於拖拽視窗邊緣期間暫停浮層 `backdrop-filter` 離屏模糊以保持跟手；原生選單列由 `macMenu.rs` 提供（`⌘,`、`⌘N`、`⌘R`、`⌘Q` 及系統編輯／視窗角色，字標停留與非主頁狀態下不搶先顯窗或誤派發）；啟動階段另由 `macSplash.rs` 顯示螢幕正中四周漸隱的原生毛玻璃「Coda.」啟動字標（`NSVisualEffectView` + 內切橢圓餘弦遮罩 + 三團漂移光暈，跟隨 `settings.json` 的 `ui.theme`），期間主視窗隱藏建立，頁面經 `Ready` 回報就緒並滿足最短 0.5 秒停留（最長 20 秒兜底）後淡出字標（`0.28s`）並於 `90ms` 時停用系統預設開窗縮放、原地交叉淡入主視窗（`0.16s`），同時派發 `coda:window-reveal` 由前端銜接快速馬賽克模糊漸清晰揭幕。隔離驗證先在新資料目錄的 `settings.json` 寫 `{"settings":{"setupGuideDone":true}}`，不改使用者設定。

- 开发数据默认保存在当前工作树的 `.tauriDev/`，可用 `CODA_DEV_ROOT` 整体切换。开发构建的资源根是仓库 `build/`（节点与扩展取自 `build/{nodes,ext}/`，15 个内置工具已原生编译进 `codaRuntime::builtinTools`），安装版取自包内资源目录；页面由 Vite 提供，网关把原生路由以外的请求转给 `CODA_DEV_VITE_PORT`。
- 發布樹介面：`bun run --cwd apps/desktop/shell package:tauri`（依環境變數 `CODA_APP_PRODUCT`：`bot` | `work` | `harness` | `science`，缺省 `bot` 組裝對應 Cargo feature `product-<product>`、應用名、bundle ID 與前端）。版本由共用配置解析；未指定建置 hash 時自動產生，未提供 `CODA_DESKTOP_UPDATE_HELPER` 時由 Cargo 建置。助手隨包置於 `Resources/app/`，在封包前簽名。macOS 本機建置（未設 `macCodesign=1`/`0` 且非 CI）會自動選用本機既有簽名證書（`Developer ID Application` 優先，其次 `Apple Development`，不觸發公證）以固定簽名識別、避免每次重裝變更 ad-hoc CDHash 觸發 macOS 登入鑰匙串重複授權，必要時可傳 `macCodesign=0` 或 `APPLE_SIGNING_IDENTITY=-` 顯式退回 ad-hoc。`bot` 檔工作台、Harness 與 Science 模組包均固定使用已安裝的簽名包（`CODA_WEB_WORKBENCH=installed`、`CODA_WEB_HARNESS=installed`、`CODA_WEB_SCIENCE=installed`）；獨立 `work`、`harness` 與 `science` App 內嵌對應前端並停用其他模組。產物在 `build/desktop/tauri/<macArm64|windowsX64|linuxX64>/`（Mac 為 `Coda Bot.app` / `Coda for Work.app` / `Coda Harness.app` / `Coda for Science.app` 與對應 `.dmg`）。版本檔在 bundle 的 `Resources/version.json`。
- `native.rs` 啟動時透過 `coda_core::lease::setAppName` 寫入當前產品名稱，確保同機多個 App 共用開啟同一 `.coda.json` 工程時 `.coda/lease.json` 衝突提示準確顯示占用 App，並注入 macOS 原生 `systemOcr` 輔助程式路徑（`apps/desktop/shell/native/systemOcr.swift`，經 Vision 實況文本 + PDFKit 離線識別，隨 `audioTranscriber`/`systemAudioTap` 同步編譯簽名打入 `Resources/app/`）以及按產品檔略過無關內建外掛目錄同步（如 `harness` 與 `science` 獨立 App 不同步 `nodes`/`ext`/`agents`）。
- 內測直接安裝 Tauri，不從 Electrobun 跨引擎換裝。已安裝 Tauri 的自身更新仍使用原有信任公鑰與獨立 `tauri-update` 清單。`src/{update,handoff,page}.rs` 只以當次可信主文件確認就緒及保存批准；原 apply 回應 flush、舊服務退出後才可提交。已有批准在同一頁再進入 Work 或開啟背景工作區也會失效。遠端離線錯誤頁不代表本地啟動失敗。
- 宿主執行的每條 Bash 命令都有獨立程序群（Unix）或 Job（Windows），支援取消與逾時（`crates/codaRuntime/src/shell/`，程序群原語在 `coda_core::supervisor::processGroup`）。命令先在私有目錄登記；宿主封存目錄阻止新命令，只探測登記的群，不依檔內 PID 殺程序。背景後代未退出即取消更新交接；新版回滾必須等候，不能同時啟動舊版。可攔截的退出在 `ExitRequested` 等原生資源與後代停妥才放行，失敗保留原狀態且可再試。舊 PGID 若由無關程序群重用，可能保守誤擋交接，不會據記錄終止該群。
- macOS Tauri→Tauri 實機換裝未驗證。原生對話框、剪貼簿、浮窗、音訊、平台視覺及既有資料仍須分別驗收。

## 开发、构建与更新

`bun run dev`、`bun run dev:server` 和 `bun run dev:desktop` 共用 `apps/desktop/shell/scripts/dev.ts`：Rust 宿主以 `cargo run --locked -p coda-desktop` 从源码启动（单 Rust 宿主，不起 Bun），Vite 提供前端热更新。`bun run build` 与 `bun run build:desktop` 组装当前平台的 Tauri 应用（macOS 同时生成 DMG）。`bun run package` 与 `bun run package:desktop` 经桌面包的 `scripts/release.ts --packageOnly` 生成本机安装包。

根 `appVersion.ts` 解析版本（`appVersion` 环境变量优先，默认取根 `package.json` 的 `version`）；`apps/desktop/shell/tauri.conf.json` 定义应用名与 bundle ID，`apps/desktop/shell/scripts/desktopConfig.ts` 汇总桌面构建配置。

沿用既有 Tauri 的 bundle ID：Coda Bot 維持 `local.coda.desktop` 与 `stable-<平台>-<架构>-tauri-*`；独立 App 使用 `local.coda.<product>`（`local.coda.work`、`local.coda.harness`、`local.coda.science`）与 `stable-<product>-<平台>-<架构>-tauri-*`。全部桌面 App 统一沿用 SSO 公开原生客户端 `codaDesktop`（`http://127.0.0.1:{port}/oidc/callback`），本机凭据按各自安装目录与 bundle ID 隔离存储。应用数据、账号凭据与工作台/Harness 签名包继续按原 Tauri 规则管理。

`scripts/packModule.ts`、`scripts/packWorkbench.ts`、`scripts/packHarness.ts` 与 `scripts/packScience.ts` 负责生成并签名平台无关的前端模块包（`workbench-<版本>.*`、`harness-<版本>.*` 与 `science-<版本>.*`）；`scripts/cliRelease.ts` 与 `scripts/packCli.ts` 负责 Coda Harness CLI 形态（锁定的 `codacli` 终端程序 `coda`）的本机构建、`kind: "cli"` 更新密钥签名（`cli-<CLI版本>.sig.json`）及 npm 包目录组装（`@codabot/cli` 及平台可选依赖子包），并已接入 `selfBuild.ts`、`linuxRelease.sh`、`publishRelease.ts` 与 CI 发布链路（详见 [`docs/development.md`](../../../docs/development.md)）。

## 安装约定

- **独立数据目录**：生产环境数据目录固定位于安装目录的 `data/`（Windows 与 `app/` 同级；macOS 位于 `.app` 所在目录，Coda Bot 用 `data/`、独立 App 按产品用 `data-work` / `data-harness` / `data-science` 以免同目录共存冲突，只读目录回退 `~/Library/Application Support/coda-<product>/data`；Linux 系统级只读安装回退到 `<XDG_DATA_HOME 或 ~/.local/share>/coda-<product>/data`），由 `coda_core::storage::DataRoots::resolve` 统一解析，更新安装或 `.deb` 覆盖安装均不覆盖用户数据（见 [AGENTS.md §模块边界](../../../AGENTS.md)）。
- **构建 Origin 配置**：构建桌面应用时须显式设置 `CODA_DESKTOP_ACCOUNT_ORIGIN`（以及网关与工作台 Origin），不得把 `/sso/` 页面路径当作 Origin 或回退到旧域名（见 [AGENTS.md §本地测试与桌面落地](../../../AGENTS.md)）。
- **本地清理与安装边界**：本地重装与构建清理只限本项目桌面 APP 与构建产物，必须保留数据库、工程、素材、凭据与配置（见 [AGENTS.md §本地测试与桌面落地](../../../AGENTS.md)）。
- **文件操作规范**：自有脚本与运行时代码统一使用 `@coda/file` 读写磁盘；客户端脚本不得新增 `@coda/file/bun`（见 [AGENTS.md §模块边界](../../../AGENTS.md)「Rust 优先」）。

## 相关文档

- [开发与构建指南](../../../docs/development.md)
- [模块边界说明](../../../docs/moduleBoundaries.md)
- [跨端接力与工程清单](../../../docs/crossDeviceHandoff.md)
