# Coda Bot Desktop Shell (`@coda/desktop`)

`@coda/desktop` 是 Coda Bot 的 Tauri 2 桌面外壳。桌面只运行一个 Rust 宿主，安装包不含 Bun：外壳管理窗口、本机回环网关、全部原生业务资源（`crates/codaRuntime`）的生命周期与更新交接。

## 目录结构

### Rust 宿主

`coda-desktop` crate 拆为共用程序库（`coda_desktop_lib`，`crate-type = ["staticlib", "cdylib", "rlib"]`）与薄桌面可执行文件：

- `src/lib.rs` 公开全平台共用导航策略与页面世代接口 `navigation`（`src/navigation.rs`：`NavigationPolicy`、`PagePhase`、`loopback_url`），通过 `#[cfg(desktop)]`／`#[cfg(mobile)]` 隔离桌面与移动端模块，并以 `#[cfg_attr(mobile, tauri::mobile_entry_point)] pub fn run()` 分派启动入口；`Cargo.toml` 按目标拆分依赖，桌面直接依赖 `coda-core`、`coda-runtime`、`coda-contracts`，移动端改连 `coda-mobile` 且不链接桌面原生依赖。
- `src/main.rs` 保留 Windows 子系统属性，先依次处理三种隐藏工作模式（`coda_runtime::plugins::tryRunCompilerWorker` 插件编译、`docExtract::tryRunDocExtractWorker` 文件抽取、`mcpServer::tryRunStdioWorker` 对外 MCP stdio），否则调用 `coda_desktop_lib::run()`；`src/desktop.rs` 承接桌面 Tauri 2 宿主启动、`CODA_UPDATE_TRANSACTION` 与 `CODA_SMOKE_ISOLATED` 早期移除及退出守卫（仅当同时设置 `CODA_SMOKE_ISOLATED=1` 且 `CODA_DATA_DIR` 非空时进入启动检查隔离模式：将应用标识符派生为 `.smoke.<hash>`、跳过单实例锁插件与启动期 `staged` 自动换装，并于 `window.rs` 启用无痕与隔离的 Windows `WebView2` 数据目录，避免阻断本机已打开的日常实例）；`src/mobile.rs` 是 Android 进程内单 Rust 宿主组装（`coda_runtime::mobile::MobileHost` + `coda_mobile::androidService` JNI 生命周期桥）。
- `src/fileDrag.rs`：Harness 远端文件栏「拖出到系统」的原生文件拖拽（`Shell::startFileDrag` 的桌面实现）。仅 macOS 与 Windows 经 `drag` crate（`Cargo.toml` 的 `cfg(any(target_os = "macos", windows))` 目标依赖）在主线程发起，带内嵌小预览图（`assets/dragIcon.png`）与 300 秒安全超时，拖拽会话结束（放下或取消）才返回；macOS 先确认左键仍按着；Linux 沿用 `Shell` 默认的「当前平台不支持」。页面是外部 URL、没有 Tauri JS API，所以由本地运行时路由 `POST /api/harness/remote/stages/drag` 调到这里；该文件在 Linux 开发机上无法编译，macOS 与 Windows 需实机验收。
- `src/layout.rs` 从可执行文件推算资源与安装根（安装版资源在 macOS `Resources/app`、其他平台 `app/`），并统一通过 `coda_core::storage::DataRoots::resolve` 解析数据目录与 Bot 工作区（覆盖环境变量若为相对路径先依当前目录转绝对）。
- `src/child.rs` 的 `Backend` 持有 `coda_core::supervisor::runtime::GatewayHost` 与组合根 `Native`：启动时建立 `Native` 与稳定回环网关，通知主窗口打开公开回环地址；退出与更新交接时按依赖顺序幂等释放网关、调度器、A2A 任务、活跃回合、外部 MCP、浏览器、后台插件、QuickJS 插件池、LAN TLS／云端接力、对外 MCP 监听，最后 `Leases::releaseAll()`。
- `src/native.rs` 是组合根：建立 `DesktopAccountAuthority`（桌面 SSO 凭据存 OS 钥匙串、由 Rust 代发带凭据请求、不提供 `getToken`）、`OfflineProviderStore`、模型授权、`SettingsStore`、记忆、外部 MCP（`McpClients`）、浏览器／ffmpeg／ASR 原生执行器、`PluginRuntime`（v2 插件在 `crates/codaPluginHost` 的 QuickJS 中执行）、`NativeLink`（LAN TLS 与 `RelayAgent` 接力）、`RemoteClient`（连接另一台电脑）与 `McpHost`，以 `coda_runtime::desktop::routesWithRegistry` 与 `ControlRoutes` 组成全部业务路由，再经 `GatewayHost::ensureStartedWith(.. withNativeRoutes(..).withStaticPage(assets/web))` 启动网关，最后启动 `BackgroundPlugins` 与 `BotScheduler`。工作区占用由进程内 `coda_core::lease::Leases` 单一持有；剪贴板文字经 `Shell` trait 在 blocking worker 调用 `src/clipboard.rs`（arboard，图片剪贴板尚未接入）。钥匙串故障一律直接报错，不静默降级回旧加密文件。
- 页面只连公开回环入口；不向本机网络开设额外命令接口。`src/window.rs` 负责主窗口、托盘、关窗隐藏及深链转发，导航与外部链接核对委派至 `NavigationPolicy`。
- `src/` 只保留 Rust 宿主与窗口脚本（`macChrome.js`、`winChrome.js`）；Bun sidecar 时期的 TS 源码与依赖已退役，不得恢复。

Windows 的 Tauri 主窗不显示系统标题栏。页内按钮可最小化、最大化／还原及关窗隐藏；只允许当前 loopback 主页操作自己的窗口，不开通用 invoke。`winChrome.js` 经 `chrome.webview.postMessage` 只能发 JSON 字符串（`["codaWindow",动作]` 先 `JSON.stringify`），`winChrome.rs` 以 `TryGetWebMessageAsString` 读取：wry 的 IPC 处理器先于 `codaWindow` 注册，读到数组等非字符串消息会回错误，WebView2 随即不再调用后注册的处理器。这串字也会被 wry 转交 Tauri IPC，解析失败只在页面 console 留一条错误。拖动带交给 WebView2 的 `app-region`，边缘缩放交给 Tauri，未提供悬停最大化钮的 Win11 贴靠菜单。沿用原页面不透明的 Coda 背景及 36px 高拖动带、46px 宽按钮，深／浅主题不依赖 Mica；保留蓝色系统外框及阴影，不指定强调色。三个按钮（最小化、最大化／向下还原、关窗隐藏且进程保留）已以真实鼠标点击验收；Mica 背景未确认。macOS 的 Tauri 主窗维持 `TitleBarStyle::Overlay` 与 40px 拖动带，背景启用 `Effect::LiquidGlassRegular`（macOS 26+ 原生液态玻璃）并自动回退至 `Effect::UnderWindowBackground`（macOS 13–15 原生毛玻璃）；通过 `macChrome.js` + `macChrome.rs`（仅限当前 loopback 主页顶层 frame 的 `WKScriptMessageHandler` `codaWindow`，不开通用 invoke）承接 `.electrobun-webkit-app-region-drag` 原生窗口拖动（`performWindowDragWithEvent:`）、依系统偏好 `AppleActionOnDoubleClick` 执行的双击缩放／最小化、即时 `NSWindow`／`NSApp` 深浅色与跟随系统外观同步（`appearance:light|dark|system`，并通过 `NSDistributedNotificationCenter` 的 `AppleInterfaceThemeChangedNotification` + `NSUserDefaults["AppleInterfaceStyle"]` 向前端回报真实系统深浅状态，避免 `NSWindow.appearance` 污染 `prefers-color-scheme`）、原生全屏／平铺窗口行为（`FullScreenPrimary | Managed | FullScreenAllowsTiling`）与重载后可恢复的全屏顶栏边距连动（`sync`），并向前端标记 `html.macGlass` 启用通透底层样式（遵循 `prefers-reduced-transparency` 回退）；原生层同时在玻璃视图与 `WKWebView` 之间挂载随窗口同步缩放的半透明底层色膜（跟随主题与「降低透明度」设置，页面仅在主题模糊渐显切换期间短暂承接实色底板（Coda 与模块页面的圆形遮罩切换直接透出原生玻璃）），并改以原生 `NSWindow` 全屏与实时缩放通知（`NSWindowWillStartLiveResizeNotification`／`NSWindowDidEndLiveResizeNotification` → `html.macLiveResizing`）取代 `WindowEvent::Resized` 轮询，于拖拽窗口边缘期间暂停浮层 `backdrop-filter` 离屏模糊以保持跟手；原生菜单栏由 `macMenu.rs` 提供（`⌘,`、`⌘N`、`⌘R`、`⌘Q` 及系统编辑／窗口角色，字标停留与非主页状态下不抢先显窗或误派发）；启动阶段另由 `macSplash.rs` 显示屏幕正中四周渐隐的原生毛玻璃「Coda.」启动字标（`NSVisualEffectView` + 内切椭圆余弦遮罩 + 三团漂移光晕，跟随 `settings.json` 的 `ui.theme`），期间主窗口隐藏建立，页面经 `Ready` 回报就绪并满足最短 0.5 秒停留（最长 20 秒兜底）后淡出字标（`0.28s`）并于 `90ms` 时停用系统默认开窗缩放、原地交叉淡入主窗口（`0.16s`），同时派发 `coda:window-reveal` 由前端衔接快速马赛克模糊渐清晰揭幕。隔离验证先在新数据目录的 `settings.json` 写 `{"settings":{"setupGuideDone":true}}`，不改用户设置。

- 开发数据默认保存在当前工作树的 `.tauriDev/`，可用 `CODA_DEV_ROOT` 整体切换。开发构建的资源根是仓库 `build/`（节点与扩展取自 `build/{nodes,ext}/`，17 个内置工具组已原生编译进 `codaRuntime::builtinTools`），安装版取自包内资源目录；页面由 Vite 提供，网关把原生路由以外的请求转给 `CODA_DEV_VITE_PORT`。
- 发布树接口：`bun run --cwd apps/desktop/shell package:tauri`（依环境变量 `CODA_APP_PRODUCT`：`bot` | `work` | `harness` | `science`，缺省 `bot` 组装对应 Cargo feature `product-<product>`、应用名、bundle ID 与前端）。版本由共用配置解析；未指定构建 hash 时自动产生，未提供 `CODA_DESKTOP_UPDATE_HELPER` 时由 Cargo 构建。助手随包置于 `Resources/app/`，在打包前签名。macOS 本机构建（未设 `macCodesign=1`/`0` 且非 CI）会自动选用本机已有签名证书（`Developer ID Application` 优先，其次 `Apple Development`，不触发公证）以固定签名识别、避免每次重装变更 ad-hoc CDHash 触发 macOS 登录钥匙串重复授权，必要时可传 `macCodesign=0` 或 `APPLE_SIGNING_IDENTITY=-` 显式退回 ad-hoc。`bot` 构建档工作台、Harness 与 Science 模块包均固定使用已安装的签名包（`CODA_WEB_WORKBENCH=installed`、`CODA_WEB_HARNESS=installed`、`CODA_WEB_SCIENCE=installed`）；独立 `work`、`harness` 与 `science` App 内嵌对应前端并停用其他模块。产物在 `build/desktop/tauri/<macArm64|windowsX64|linuxX64>/`（Mac 为 `Coda Bot.app` / `Coda for Work.app` / `Coda Harness.app` / `Coda for Science.app` 与对应 `.dmg`）。版本文件在 bundle 的 `Resources/version.json`。
- `native.rs` 启动时通过 `coda_core::lease::setAppName` 写入当前产品名称，确保同机多个 App 共同打开同一 `.coda.json` 工程时 `.coda/lease.json` 冲突提示准确显示占用 App，并注入 macOS 原生 `systemOcr` 辅助程序路径（`apps/desktop/shell/native/systemOcr.swift`，经 Vision 实况文本 + PDFKit 离线识别，随 `audioTranscriber`/`systemAudioTap` 同步编译签名打入 `Resources/app/`）以及按产品构建档跳过无关内置插件目录同步（如 `harness` 与 `science` 独立 App 不同步 `nodes`/`ext`/`agents`）。
- 内测直接安装 Tauri，不从 Electrobun 跨引擎换装。已安装 Tauri 的自身更新仍使用原有信任公钥与独立 `tauri-update` 清单。`src/{update,handoff,page}.rs` 只以当次可信主文件确认就绪及保存批准；原 apply 响应 flush、旧服务退出后才可提交。已有批准在同一页再进入 Work 或打开后台工作区也会失效。远端离线错误页不代表本地启动失败。
- 宿主执行的每条 Bash 命令都有独立进程组（Unix）或 Job（Windows），支持取消与超时（`crates/codaRuntime/src/shell/`，进程组原语在 `coda_core::supervisor::processGroup`）。命令先在私有目录登记；宿主封存目录阻止新命令，只探测登记的进程组，不依文件内 PID 杀进程。后台后代进程未退出即取消更新交接；新版回滚必须等候，不能同时启动旧版。可拦截的退出在 `ExitRequested` 等原生资源与后代停妥才放行，失败保留原状态且可再试。旧 PGID 若由无关进程组重用，可能保守误挡交接，不会据记录终止该进程组。
- macOS Tauri→Tauri 实机换装未验证。原生对话框、剪贴板、浮窗、音频、平台视觉及已有数据仍须分别验收。

## 开发、构建与更新

`bun run dev`、`bun run dev:server` 和 `bun run dev:desktop` 共用 `apps/desktop/shell/scripts/dev.ts`：Rust 宿主以 `cargo run --locked -p coda-desktop` 从源码启动（单 Rust 宿主，不起 Bun），Vite 提供前端热更新。`bun run build` 与 `bun run build:desktop` 组装当前平台的 Tauri 应用（macOS 同时生成 DMG）。`bun run package` 与 `bun run package:desktop` 经桌面包的 `scripts/release.ts --packageOnly` 生成本机安装包。

根 `appVersion.ts` 解析版本（`appVersion` 环境变量优先，默认取根 `package.json` 的 `version`）；`apps/desktop/shell/tauri.conf.json` 定义应用名与 bundle ID，`apps/desktop/shell/scripts/desktopConfig.ts` 汇总桌面构建配置。

沿用既有 Tauri 的 bundle ID：Coda Bot 維持 `local.coda.desktop` 与 `stable-<平台>-<架构>-tauri-*`；独立 App 使用 `local.coda.<product>`（`local.coda.work`、`local.coda.harness`、`local.coda.science`）与 `stable-<product>-<平台>-<架构>-tauri-*`。全部桌面 App 统一沿用 SSO 公开原生客户端 `codaDesktop`（`http://127.0.0.1:{port}/oidc/callback`），本机凭据按各自安装目录与 bundle ID 隔离存储。应用数据、账号凭据与工作台/Harness 签名包继续按原 Tauri 规则管理。

`scripts/packModule.ts`、`scripts/packWorkbench.ts`、`scripts/packHarness.ts` 与 `scripts/packScience.ts` 负责生成并签名平台无关的前端模块包（`workbench-<版本>.*`、`harness-<版本>.*` 与 `science-<版本>.*`）；`scripts/packHarnessAgent.ts` 负责 Harness 可选远端助手（`crates/codaHarness/agent`）：用 `[profile.agent]`（体积优先）为 `x86_64-unknown-linux-musl` 与 `aarch64-unknown-linux-musl` 各构建一个静态二进制（以 `rust-lld` 链接，不需要交叉 gcc），生成 `harnessAgent-<版本>-<架构>` 与 `kind: "harnessAgent"` 的签名声明 `harnessAgent-<版本>.sig.json`（覆盖版本、协议号与各架构的大小和 SHA-256，与应用更新共用同一把 Ed25519 密钥），由 `publishRelease.ts` 调用并与模块包一同上传；**发布构建机须先执行 `rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl`**。`scripts/cliRelease.ts` 与 `scripts/packCli.ts` 负责 Coda Harness CLI 形态（锁定的 `codacli` 终端程序 `coda`）的本机构建、`kind: "cli"` 更新密钥签名（`cli-<CLI版本>.sig.json`）及 npm 包目录组装（`@codabot/cli` 及平台可选依赖子包），并已接入 `selfBuild.ts`、`linuxRelease.sh` 与 `publishRelease.ts` 发布链路（详见 [`docs/development.md`](../../../docs/development.md)）。

## 安装约定

- **独立数据目录**：生产环境数据目录固定位于安装目录的 `data/`（Windows 与 `app/` 同级；macOS 位于 `.app` 所在目录，Coda Bot 用 `data/`、独立 App 按产品用 `data-work` / `data-harness` / `data-science` 以免同目录共存冲突，只读目录回退 `~/Library/Application Support/coda-<product>/data`；Linux 系统级只读安装回退到 `<XDG_DATA_HOME 或 ~/.local/share>/coda-<product>/data`），由 `coda_core::storage::DataRoots::resolve` 统一解析，更新安装或 `.deb` 覆盖安装均不覆盖用户数据（见 [AGENTS.md §模块边界](../../../AGENTS.md)）。
- **构建 Origin 配置**：构建桌面应用时须显式设置 `CODA_DESKTOP_ACCOUNT_ORIGIN`（以及网关与工作台 Origin），不得把 `/sso/` 页面路径当作 Origin 或回退到旧域名（见 [AGENTS.md §本地测试与桌面落地](../../../AGENTS.md)）。
- **本地清理与安装边界**：本地重装与构建清理只限本项目桌面 APP 与构建产物，必须保留数据库、工程、素材、凭据与配置（见 [AGENTS.md §本地测试与桌面落地](../../../AGENTS.md)）。
- **文件操作规范**：自有脚本与运行时代码统一使用 `@coda/file` 读写磁盘；客户端脚本不得新增 `@coda/file/bun`（见 [AGENTS.md §模块边界](../../../AGENTS.md)「Rust 优先」）。

## 相关文档

- [开发与构建指南](../../../docs/development.md)
- [模块边界说明](../../../docs/moduleBoundaries.md)
- [跨端接力与工程清单](../../../docs/crossDeviceHandoff.md)
