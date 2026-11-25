# Coda Bot Desktop Shell (`@coda/desktop`)

`@coda/desktop` 是基于 Electrobun 的桌面端原生外壳，负责在单进程内装配并启动 `@coda/server`、管理主窗口 WebView、处理 `coda://` 自定义协议、提供剪贴板与原生另存为对话框，以及执行 macOS / Windows / Linux 桌面打包与更新。

## 目录结构

### P1 Tauri 入口

`coda-desktop` crate 拆為共用程式庫（`coda_desktop_lib`，`crate-type = ["staticlib", "cdylib", "rlib"]`）與薄桌面執行檔：

- `src/lib.rs` 公開全平台共用導航政策與頁面世代接口 `navigation`（`src/navigation.rs`：`NavigationPolicy`、`PagePhase`、`loopback_url`），透過 `#[cfg(desktop)]`／`#[cfg(mobile)]` 隔離桌面與行動端模組，並以 `#[cfg_attr(mobile, tauri::mobile_entry_point)] pub fn run()` 分派啟動入口；`Cargo.toml` 按目標拆分依賴，行動端不連結 `coda-core`、`coda-host`、`single-instance`、`deep-link`、`dialog`、`tray-icon`、Windows／Unix 桌面原生依賴。
- `src/main.rs` 僅保留 Windows 子系統屬性並呼叫 `coda_desktop_lib::run()`；`src/desktop.rs` 承接桌面 Tauri 2 宿主啟動、`CODA_UPDATE_TRANSACTION` 早期移除與退出守衛；`src/mobile.rs` 為行動端最小啟動骨架（供 H 在行動工作流掛接 Android 前台服務插件與 iOS 瘦客戶端）。
- `src/layout.rs` 從執行檔推算資源與安裝根，並統一透過 `coda_core::storage::DataRoots::resolve` 解析資料目錄與 Bot 工作區（覆寫環境變數若為相對路徑先依當前目錄轉絕對）；`src/child.rs` 啟動包內的 Bun（不找 PATH）並注入解析後的目錄，同時透過父子私有控制通道以 `coda_core::lease::Leases` 擔任工作區占用單一權威（`type:"workspaceLease"`，重啟 sidecar 後父進程內租約狀態維持一致，通道故障直接報錯且不靜默降級），並以同一通道的 `type:"clipboard"` 幀由 `src/clipboard.rs`（arboard）代 Bun 讀寫系統剪貼簿文字（`src/clipboard.ts` 對接 `DesktopRuntime`，逾時或失敗回 503；圖片剪貼簿尚未接入），並啟動僅綁 `127.0.0.1:0` 的本機受信代理（以每代隨機 256-bit `providerProxyToken` 經 `boot` 幀連同 `accountVault`、`relayAgent` 交付，不進環境變數與日誌），統一掛載 `coda_core::offlineProviders::OfflineProviderProxy`（離線自訂供應商 API Key 遷入 OS 鑰匙串與出站代發）、`coda_core::desktopAccount`（`/_control/account/*` 與 `/a/{gateway,workbench,relay-cloud,relay-lan}`，桌面 SSO 憑證遷入 OS 鑰匙串並由 Rust 代發帶憑證請求、不提供 `getToken`）及 `coda_core::desktopAccount::RelayAgent`（`/_control/relay/*`，接管出站 `/__relay/agent` WebSocket 並以 loopback 回呼交由 Bun 轉發），通道／代理／鑰匙串故障一律直接報錯且絕不靜默降級回舊加密檔；`src/sidecar.ts` 透過 `@coda/server/desktopAccountVault` 掛接該權威並使用同一個 `@coda/server/app` 和 `connection.ts`（目前僅完成靜態編譯與型別檢查，OS 鑰匙串／真實 SSO／接力端到端實測尚待執行）。頁面只連動態 loopback 業務端口，父子透過繼承的管道交接導航、ready、協議與控制幀；不向本機網路開設額外指令介面。`src/window.rs` 負責主視窗、托盤、關窗隱藏及深鏈轉送，導航與外部連結核對委派至 `NavigationPolicy`。

每個受管 Bun 有獨立的 `coda_host::control::Supervisor`（以 `Supervisor::withBridges()` 掛載雙向 `pluginService`/`pluginBrowser` 橋接）。父端以每代獨立有界 stdin writer 執行緒輸出幀，stdout 單行讀取上限對齊 `controlChannelMaxLineBytes`（超長行靜默丟棄、大載荷處理後縮回緩衝）；驗證該代私有前綴才處理 `type:"pluginHost"` 與橋接回覆，回覆只走原代 stdin，世代結束即先關本代 writer 再釋放 `Supervisor`。Bun 僅在 boot 帶 `pluginHost:1` 時接上 `@coda/host/control` 與 `@coda/server/pluginHostBridges`，不經頁面、HTTP 或更新助手。這是插件宿主的連線，不代表 webFetch、Coda 及 MCP 已完成產品驗收。

Windows 的 Tauri 主窗不顯示系統標題列。頁內按鈕可最小化、最大化／還原及關窗隱藏；只允許當前 loopback 主頁操作自己的視窗，不開通用 invoke。拖帶交給 WebView2 的 `app-region`，邊緣縮放交給 Tauri，未提供滑過最大化鈕的 Win11 貼齊選單。沿用原頁面不透明的 Coda 背景及 36px 高拖帶、46px 寬按鈕，深／淺主題不依賴 Mica；保留藍色系統外框及陰影，不指定強調色。使用者在 Windows 测试机 的 Win11 互動桌面開啟 `wTheme572361fa`，口頭確認「頂欄已經正常了」，無截圖存檔；DWM 回報 `HRESULT=0`、`DWMWA_SYSTEMBACKDROP_TYPE=0`（AUTO），Mica 未確認。此批未逐項驗收所有視窗操作。macOS 的 Tauri 主窗維持 `TitleBarStyle::Overlay` 與 40px 拖帶，背景啟用 `Effect::LiquidGlassRegular`（macOS 26+ 原生液態玻璃）並自動回退至 `Effect::UnderWindowBackground`（macOS 13–15 原生毛玻璃）；透過 `macChrome.js` + `macChrome.rs`（僅限當前 loopback 主頁頂層 frame 的 `WKScriptMessageHandler` `codaWindow`，不開通用 invoke）承接 `.electrobun-webkit-app-region-drag` 原生視窗拖動（`performWindowDragWithEvent:`）、依系統偏好 `AppleActionOnDoubleClick` 執行的雙擊縮放／最小化、即時 `NSWindow`／`NSApp` 深淺色與跟隨系統外觀同步（`appearance:light|dark|system`，並透過 `NSDistributedNotificationCenter` 的 `AppleInterfaceThemeChangedNotification` + `NSUserDefaults["AppleInterfaceStyle"]` 向前端回報真實系統深淺狀態，避免 `NSWindow.appearance` 污染 `prefers-color-scheme`）、原生全螢幕／平鋪視窗行為（`FullScreenPrimary | Managed | FullScreenAllowsTiling`）與重載後可恢復的全螢幕頂欄邊距連動（`sync`），並向前端標記 `html.macGlass` 啟用通透底層樣式（遵循 `prefers-reduced-transparency` 回退）；原生選單列由 `macMenu.rs` 提供（`⌘,`、`⌘N`、`⌘R`、`⌘Q` 及系統編輯／視窗角色，字標停留與非主頁狀態下不搶先顯窗或誤派發）；啟動階段另由 `macSplash.rs` 顯示螢幕正中四周漸隱的原生毛玻璃「Coda.」啟動字標（`NSVisualEffectView` + 內切橢圓餘弦遮罩 + 三團漂移光暈，跟隨 `settings.json` 的 `ui.theme`），期間主視窗隱藏建立，頁面經 `Ready` 回報就緒並滿足最短 0.5 秒停留（最長 20 秒兜底）後淡出字標（`0.28s`）並於 `90ms` 時停用系統預設開窗縮放、原地交叉淡入主視窗（`0.16s`），同時派發 `coda:window-reveal` 由前端銜接快速馬賽克模糊漸清晰揭幕。隔離驗證先在新資料目錄的 `settings.json` 寫 `{"settings":{"setupGuideDone":true}}`，不改使用者設定。

- 開發：按下方設定 Origin，`bun run --cwd apps/desktop/shell stage:tauri`，再從倉庫根執行 `cargo run --locked -p coda-desktop`。要測未發布的工作台版本，可在 stage 時傳 `CODA_WEB_WORKBENCH=bundled`。debug 預設將資料與 Coda 工作區分開放在此工作樹的 `.tauriDev/{data,bots}`，不與已安裝的程式共寫，`cargo clean` 或重新打包也不會清除。可用絕對路徑 `CODA_DATA_DIR` 和 `CODA_BOT_HOME` 分別覆寫。
- 發布樹介面：`bun run --cwd apps/desktop/shell package:tauri`。呼叫方提供 `appVersion`、每次唯一的英數 `CODA_DESKTOP_BUILD_HASH`（最長 64 字元），以及 `CODA_DESKTOP_UPDATE_HELPER`（stage 以外、同平台的 `codaUpdate[.exe]` 絕對路徑）。助手隨包置於 `Resources/app/`，與 Bun 一起在封包前簽名；開發用 `stage:tauri` 可不帶助手。macOS 本機建置（未設 `macCodesign=1`/`0` 且非 CI）會自動選用本機既有簽名證書（`Developer ID Application` 優先，其次 `Apple Development`，不觸發公證）以固定簽名識別、避免每次重裝變更 ad-hoc CDHash 觸發 macOS 登入鑰匙串重複授權，必要時可傳 `macCodesign=0` 或 `APPLE_SIGNING_IDENTITY=-` 顯式退回 ad-hoc。工作台固定使用已安裝的簽名包。產物在 `build/desktop/tauri/<macArm64|windowsX64|linuxX64>/`，Mac 為 `Coda Bot.app` 與 `macos-arm64-CodaBot.dmg`，其他平台是 `CodaBot/`。版本檔在 bundle 的 `Resources/version.json`。
- 內測直接安裝 Tauri，不從 Electrobun 跨引擎換裝。已安裝 Tauri 的自身更新仍使用原有信任公鑰與獨立 `tauri-update` 清單。`src/{update,handoff,page}.rs` 只以當次可信主文件確認就緒及保存批准；原 apply 回應 flush、舊服務退出後才可提交。已有批准在同一頁再進入 Work 或開啟背景工作區也會失效。遠端離線錯誤頁不代表本地啟動失敗。
- 每代 Bun 使用 Windows Job 或 Unix 私有程序群；只有 Tauri 在 Unix 讓受管 Chrome 留在同群。pi 的每次 Bash 仍有獨立程序群及現有取消／逾時。執行命令前，隨包 `shellJob` 在該代私有目錄登記；宿主封存目錄阻止新命令，只探測登記的群，不依檔內 PID 殺程序。背景後代未退出即取消交接，原 Bun 尚在則恢復接單；新版回滾必須等候，不能同時啟動舊版。所有可攔截退出也在 `ExitRequested` 等 Bun 與後代停妥才放行，失敗保留原代且可再試，`Exit` 只記錄未停妥狀態。舊 PGID 若由無關程序群重用，可能保守誤擋交接，不會據記錄終止該群。
- macOS Tauri→Tauri 實機換裝未驗證（檢查到 v0.0.2-dev.18，未下載／套用）。原生對話框、剪貼簿、浮窗、音訊、平台視覺及既有資料仍須分別驗收，不切換預設發行。

`src/` 下的一级目录与文件：

| 路径 | 职责 |
| --- | --- |
| `src/platform/` | 桌面平台适配层（`darwin.ts`、`win32.ts`、`linux.ts`）：负责窗口最小尺寸钳制、融合无标题栏样式与安装注册修复；macOS 与 Windows 使用 `hiddenInset` 隐藏原生标题栏（Windows 补齐窗口控制样式位、按 DPI 加载 `app.ico` 图标并由宿主消息联动前端右上角窗口控制按钮）；`linux.ts` 判断是否位于 SDK 受管更新目录，DEB/RPM/Flatpak 安装使用手动更新，按启动器记录的格式提供官网安装包下载地址；Linux 桌面协议注册也在此收口，Flatpak 使用安装器导出的入口；每次启动的屏幕级启动字标经 `showLaunchSplash` 收口，macOS 由 `native/macWindow.m` 的原生窗口实现（屏幕正中一块四周渐隐的毛玻璃，不铺满整屏），字标期间主窗口隐藏着创建，淡完后经 `revealMainWindow` 淡入上浮亮出；Windows 与 Linux 暂不显示 |
| `src/update/` | 桌面自动更新实现：`macArchive.ts` 负责 macOS 与受管 Linux 更新归档校验，`windowsUpdater.ts` 负责 Windows 两阶段更新与启动确认 |
| `src/index.ts` | Electrobun 主进程入口，初始化数据目录、macOS 应用菜单、内嵌后端服务、主窗口 `BrowserWindow` 并挂载 `app.locals.desktop` |
| `src/appMenu.ts` | macOS 原生菜单与快捷键：应用、文件、编辑、显示、窗口；编辑和窗口类用系统角色，设置（⌘,）、新建 Coda（⌘N）、重新载入（⌘R）由宿主转给页面（`coda:menu-command`） |
| `src/appTray.ts` | 状态栏图标与菜单（打开、退出），图标是透明底 LOGO，由 `brand/logo/source/buildLogos.py` 生成 |
| `src/connection.ts` | 本地桌面网关与远程设备互联模式切换（`createDesktopConnection`） |
| `src/protocol.ts` | 解析并校验 `coda://login`（账号登录回调）与 `coda://install`（插件安装）协议链接 |
| `src/saveFile.ts` | 调用 macOS `osascript` 或 Windows `saveFileDialog.exe` 弹出系统另存为窗口，并以一次性令牌中转写入 |
| `src/webviewRuntime.ts` | Windows 下通过 FFI 调用 `ElectrobunCore.dll` 绑定 WebView 运行时本地通信端口 |

其他一级目录：

- `scripts/`：桌面构建与发布脚本（`build.ts`、`prepareMacExtractor.ts`、`macDmg.ts`、`localizeMac.ts`、`macXcrun.ts`、`packageWindows.ts`、`packageLinux.ts`、`release.ts`、`signUpdate.ts`、`version.ts`）；Linux 同时生成 DEB、RPM、Flatpak，发布脚本逐个核对并将三种格式加入 Release、R2 与 `SHA256SUMS`
- `native/`：Windows 原生启动、协议、文件保存及更新辅助程序；`shellJob.cs` 将一次 Agent 终端调用的 Git Bash 及后代进程放入同一个 Windows Job，以便超时或取消时统一终止。
- `installer/`：Windows NSIS 安装器脚本与启动/WebView2 检查（`installer.nsi`、`webview2.nsh`、`initializeInstall.ts`、`checkRunning.cs`、`checkWebView2.cs`）
- `assets/`：桌面应用图标资源

## 模块边界

- **调用关系**：作为桌面客户端宿主运行，进程内调用 [apps/desktop/server](../server/readme.md) 的 `@coda/server/app` 创建应用，静态托管 [apps/desktop/web](../web/readme.md) 构建产物，并通过 `app.locals.desktop` 向 `/api/desktop/*` 路由提供窗口激活、协议分发、剪贴板、目录选择、文件另存为与更新器能力。
- **依赖的内部包**：`@coda/contracts`、`@coda/file`、`@coda/i18n`、`@coda/server`、`@coda/server-kit`。
- **明确不做**：不单独实现业务 API 或 Agent 运行时；不把系统另存为对话框选出的绝对路径回传给前端页面（仅返回一次性 token）；不将用户配置与工作区数据保存在随应用更新被替换的目录中。

## 开发与构建命令

在 `apps/desktop/shell` 下执行（或使用 `bun run --cwd apps/desktop/shell <script>`）：

- `bun run dev`：运行 `scripts/build.ts dev`，构建开发插件、前端与 MCP 并启动 Electrobun 开发窗口
- `bun run build`：运行 `scripts/build.ts build`，构建生产插件、前端、MCP 与桌面客户端包
- `bun run package`：运行 `scripts/build.ts package`，构建桌面客户端并生成安装包（Windows 下额外执行 `scripts/packageWindows.ts`）
- `bun run typecheck`：运行 `scripts/build.ts typecheck` 执行 TypeScript 类型检查

仓库根目录对应脚本：`bun run dev:desktop`、`bun run build:desktop`、`bun run package:desktop`、`bun run release:desktop`、`bun run sign:update`、`bun run version`、`bun run typecheck`。Apple Silicon macOS 首次执行生产构建前需显式运行 `bun apps/desktop/shell/scripts/prepareMacExtractor.ts`。

## 关键约定

- **单进程复用后端**：桌面端通过 `@coda/server/app` 在同一进程内复用后端服务，不额外启动 cluster（见 [AGENTS.md §Server（`apps/desktop/server`）](../../../AGENTS.md)）。
- **Windows 桌宠隔离**：`src/overlayHost.ts` 通过异步标准输入/输出管道管理 `native/overlayHost.cs`，独立 STA 进程使用 System.Drawing 与 UpdateLayeredWindow 绘制透明角色，不使用 WebView2，也不在主进程创建第二个 Electrobun 窗口。桌宠置顶、无边框，按角色像素命中，实体可拖动，透明区域放行；默认只显示角色，交互出现六秒短气泡，右键提供少量操作。精灵和业务状态经 fishPet 的本地 HTTP/SSE 加载，第一次绘制成功才确认打开；请求与退出均异步且有超时。父进程退出或管道断开时宿主退出；主窗口隐藏到后台不关闭桌宠。缓存位图与 GDI 对象在关闭时释放，不写入新的 WebView profile，已有 `data/overlayWebview` 保留。`scripts/webviewSdk.ts` 继续为安装器准备微软启动检测组件；`overlay/` 宿主随应用和更新归档打包。macOS 仍使用原有窗口路径展示角色页面，未在 Windows 验证中覆盖。
- **关窗后台运行**：关闭窗口只隐藏（否决 `will-close`），页面、进行中的回复、例行任务和接力都继续；状态栏菜单、Dock 与 Windows 再次启动都回到窗口。退出走状态栏菜单、⌘Q 或系统关机，`before-quit` 后不再否决关窗。Windows 启动器发现已有实例时调用 `POST /api/desktop/activate` 显示窗口，更新事务除外。
- **独立数据目录**：生产环境数据目录固定位于安装目录的 `data/`（Windows 与 `app/` 同级，macOS 位于 `.app` 所在目录，Linux 系统级只读安装回退到 `<XDG_DATA_HOME 或 ~/.local/share>/coda-bot/data`），更新安装或 `.deb` 覆盖安装均不覆盖用户数据（见 [AGENTS.md §Server（`apps/desktop/server`）](../../../AGENTS.md)）。
- **构建 Origin 配置**：构建桌面应用时须显式设置 `CODA_DESKTOP_ACCOUNT_ORIGIN`（以及网关与工作台 Origin），不得把 `/sso/` 页面路径当作 Origin 或回退到旧域名（见 [AGENTS.md §本地测试与桌面落地](../../../AGENTS.md)）。
- **本地清理与安装边界**：本地重装与构建清理只限本项目桌面 APP 与构建产物，必须保留数据库、工程、素材、凭据与配置（见 [AGENTS.md §本地测试与桌面落地](../../../AGENTS.md)）。
- **Linux 容器重装**：`scripts/installLinux.sh` 把 `CODA_BIND_ADDRESS=localhost` 规范化为 `127.0.0.1`，IPv6 发布地址带方括号。先用 `docker create` 校验端口、地址和挂载并创建尚未启动的替代容器，成功后才移除旧容器、命名并启动新容器；参数被拒时旧服务保留。端口实际占用或启动失败仍由 Docker 报错，本流程不是无停机替换。
- **文件操作规范**：自有脚本与运行时代码统一使用 `@coda/file`（及 `@coda/file/bun`）读写磁盘（见 [AGENTS.md §模块边界](../../../AGENTS.md)）。

## 相关文档

- [开发与构建指南](../../../docs/development.md)
- [模块边界说明](../../../docs/moduleBoundaries.md)
- [三租户身份与 Cloud SSO](../../../docs/cloudSso.md)
- [跨端接力与工程清单](../../../docs/crossDeviceHandoff.md)
