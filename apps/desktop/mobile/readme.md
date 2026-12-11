# Coda Bot Android

MVP 只提供 Coda 会话（单聊、群聊与分组）与设置，是一屏卡牌舞台：顶栏、当前会话、辉光输入浮岛与底部卡牌带，没有 Work、创作、画布、文件编辑器或远程桌面入口（设计与取舍见 [docs/mobileCodaDesign.md](../../../docs/mobileCodaDesign.md)）。页面仍在 `apps/desktop/web`，聊天组件、流式消息、模型选择、附件、授权卡、卡牌与账号服务与桌面共用；手机根组件是 `components/mobile/mobileStage.vue`，卡牌带是 `cardRail.vue`。

## 连接电脑与本机模式

- **连接电脑**：
  - **账号接力**：在电脑的“设置 → 设备与工具 → 设备互联”中可开启接力并设为**该账号的主工作区**（可选指定主工作区目录）。其他电脑或手机登录同一账号后自动同步并接力连接在线的主工作区，也可在“连接电脑 → 账号接力”中选择同一账号下的任意在线设备。接力链路具备**内网/云端自适应切换**：当手机与电脑处于同一局域网时自动走内网接力直连（端口 `43124`），手机外出离开内网时自动无缝切换到云端 Relay。**接力严格鉴权**：仅限同一登录账号可用，且在接力链路上仅能使用当前登录账号有权限的模型（经在线 `/v1` 模型网关核验，屏蔽并拒绝本机离线自定义供应商模型）。
  - **本地扫码或配对码直连（仅本地链路）**：在电脑“设置 → 设备与工具 → 设备互联”开启“允许其他设备连接”后，手机通过扫描二维码或输入局域网地址 + 12 位数字配对码完成本地配对直连。
  - 同账号接力连接后客户端经 `connection.proxy` 透明代理到目标机器后端，直接展示并续写目标机器上的 Coda 主会话历史记录、群聊与分组，同步识别并展示已登录的账号与额度。界面仍是手机 Coda（不提供 Work），能力等同在电脑本机使用 Coda：对话使用电脑上的全部工具，可在手机上新建、删除、分组 Coda，切换权限模式与个性化，批准手机发起回合的授权卡；只有账号与供应商、设备配对、切换电脑自身连接等须在电脑本机完成，离线自定义模型不可用（手机保存的例行任务到点后同样只用账号模型）。电脑本机正在回复的 Coda 不能从手机追加或代答，需等本轮结束后再发送，反之亦然。已连接电脑时手机本机不再按首版接口白名单过滤，请求原样交给电脑，权限由电脑按连接身份判定。仅本地配对直连未核验同一登录账号身份，仍按受限设备限权，会话隔离在独立的 `devices/` 线程中。
- **未连接电脑**：手机运行进程内单 Rust 宿主（`crates/codaRuntime/src/mobile/` + `apps/desktop/shell/src/mobile.rs`），支持登录、设置模型供应商与本机纯对话（`Platform::Phone`，工具目录为空，不支持群聊协作）。媒体生成接口（`/api/ai/media/*`、`/api/mobile/studio/state`）在宿主里保留，MVP 界面不提供入口。登录与桌面相同：可选登录渠道由 SSO 公开 `GET /api/meta` 的 `sites` 决定（不在客户端写死合作站点），点「前往浏览器登录」后在系统浏览器的 SSO 页面完成登录，浏览器回调手机本机端口，由本机宿主经 PKCE S256 换取 OIDC 令牌，回到应用自动同步；应用内不提供账密表单。账号、离线自定义供应商与设备互联凭据经 `keyring-core` + `tauriPlugin/.../mobileVault.kt` 使用 Android Keystore（AES-256-GCM）硬件密封保存在 `<filesDir>/data/keystoreVault/`，Keystore 异常硬返 503，绝不降级明文，原有加密文件同签名升级时自动迁入；手机本机不启动插件、MCP、例行任务调度器或本地终端工具。

## 界面与操作

- **卡牌舞台**（`mobileStage.vue`）：打开即进入上次的会话（记在执行后端设置 `mobileLastChat`，找不到时用默认 Coda）。顶栏左侧是设置（登录后显示账号首字），中间是会话名（点按打开该牌的操作菜单）和运行位置胶囊，右侧是新建；有新版时多一个下载按钮。已打开的会话保持挂载（空闲的最多保留 4 个），切牌、打开设置都不取消正在接收的回复。
- **运行位置胶囊**：接力时显示「主力机 / 接力 · 设备名 · 内网 / 云端」，本地配对直连显示「本地直连 · 设备名」，电脑离线显示危险色，本机模式显示「本机」，识别到同账号在线电脑时追加「可接力 设备名」。点按打开「连接电脑」。
- **卡牌带**（`cardRail.vue`）：与桌面卡牌栏同一套牌（`botCard`）与顺序（`effectiveDockKeys`，含分组牌），横向滚动吸附，停在中央的牌就是当前会话；经过中央时轻触感，停稳才切换。点牌把它滚到中央；点分组牌在其后就地展开成员（底下铺组内头像色的淡渐变），当前会话所在分组自动展开；末尾是新建牌；长按牌（480ms）打开操作菜单：重命名、更换头像、移到分组、资料库、群聊成员、删除，分组牌是重命名与解散。软键盘打开时卡牌带收起，让浮岛贴着键盘；语音胶囊进行中卡牌带变淡且不可点。
- **辉光输入浮岛**（`messageInput.vue` 的 `mobileChat`）：单行高 56px、`--uiRadiusXl` 圆角，常驻 G2 光云（回复进行中或语音时光云流动），左侧是模型圆钮（模型、思考强度与上下文上限都在它的弹层里），右侧是附件、上下文用量（有用量时）与发送。触屏 Enter 换行，点发送或 Ctrl / Command + Enter 发送；打开输入法时消息列表自动置底并随软键盘高度同步贴底。
- **长按语音**：按住输入框 450ms，浮岛缩成 184px 的辉光小胶囊，声纹与光云随音量起伏，上方气泡显示实时识别文字与提示。松开发送；按住向左拖过 72px 松开取消，向右拖过 72px 松开只把文字填进输入框。没听清时提示重试，不发送空消息。识别引擎见下文「语音输入」。
- 设置是从底部滑到状态栏下方的卡片浮窗（点遮罩或左上角收起，二级面板在卡片内左右切换），挂在路由 `?view=settings&panel=` 上，系统返回与界面返回一致。分组依次为账号、连接与模型（连接电脑、模型供应商）、Coda（权限、个性化）、通用（外观）、支持（反馈问题、检查更新、关于）；本机模式下复用账号、供应商与个性化面板，连接电脑模式下同步展示电脑端已登录账号与实时额度。权限只影响下一次工具请求，不放宽电脑自身策略。
- 「关于 Coda」是手机专用页面（`components/mobile/mobileAbout.vue`，检查更新只在设置「支持」组）：Coda 线稿字符画（经 `lib/glyphFigure.ts` 用 2D 画布静态绘制）与名字、标语作为一组居中，页脚是版本、QQ 交流群（含二维码）与官网；全页用系统衬线字体，没有中文衬线字体的设备中文退回系统黑体。按住页面 480ms 后字符画与文字持续乱码，直到松开（在窗口上监听松开、取消与切到后台），松开后约 640ms 逐字归位；减弱动效时只震动、不播放。
- 浮窗从底部进入、向下退出，动效曲线均为非线性（见 `docs/designSystem.md` §13.2）。点按、系统返回、换牌与长按经原生 `window.codaNative.haptic(kind)`（只接受 `tap`/`back`/`long`，原生限频 40ms，走系统触感反馈、不申请震动权限）触发震动。
- 报错通知、反馈弹窗与提交动画与桌面共用 `components/feedback/`；手机上反馈弹窗是底部弹层，提交时缩成四角圆角的卡片。设置「反馈问题」可主动打开。
- 更新：每次打开应用由手机本机服务 `GET /api/mobile/update` 读取官网 `https://codabot.app/api/latest` 的安卓最新版本，以及 APK 旁的同名说明 `coda-<版本>-android-arm64.md`（不带凭据、不跟随重定向、10 秒超时、64 KB 上限；说明缺失时仍提示新版）。有新版时顶栏新建按钮左侧显示下载按钮，点击弹窗展示版本对比与更新说明，「下载新版」交给系统浏览器下载 APK，不在应用内安装。设置「检查更新」与关于页可手动重新检查。
- 昨日用量胶囊与「打印我今天的用量小票」口令与桌面 Coda 页共用 `dailyUsage`，系统返回先收起小票。
- 跟随系统方向与旋转锁定，状态栏与底部导航栏透明沉浸（图标颜色随主题切换），内容经页面安全区与原生容器避让刘海、状态栏、底部导航条与软键盘。聊天界面固定 100% 视口。

## 语音输入

Android 系统 WebView 没有 Web Speech 识别，长按语音走原生桥（`tauriPlugin/.../mobileSpeech.kt`，前端入口 `apps/desktop/web/src/lib/speechInput.ts`）：

- 页面调用 `window.codaNative.speechStart(lang)` 取得会话号，`speechStop()` 结束并交出文字，`speechCancel()` 丢弃；`speechAvailable()` 查询系统是否有识别服务。结果经页面事件 `codaSpeech` 回传：`state`（starting / listening / stopping / idle）、`level`（0–1 音量，约 30 次/秒）、`result`（累计文字、已确认部分、是否最终）与 `error`（`permission`、`unavailable`、`audio-capture`、`network`、`busy`、`language-not-supported` 等）。
- 只对本机宿主页面开放，同一时刻只有一个会话；Activity 暂停时取消，销毁时释放。Android 12 起优先用设备端识别（`createOnDeviceSpeechRecognizer`），端侧未安装当前语言的离线语音包或不可用时自动回退系统默认识别服务。
- 首次使用时按需申请 `RECORD_AUDIO`，拒绝后提示「需要麦克风权限」，允许后再长按即可。
- 按住期间系统识别器遇到停顿会自行结束，桥会累计已确认的文字并接着收音，松开后才交出最终文字；识别服务 5 秒内不回最终结果时按已有文字结束。中文直接相接，其他语言按词加空格。
- 音量由识别器回传，前端不另开麦克风（Android 上另开会和识别器抢麦克风）。没有系统识别服务的设备（部分国产系统未内置）提示「这台设备没有可用的语音识别服务」。

## 设备连接

点顶栏的运行位置胶囊或“设置 → 连接电脑”管理设备连接，分为两条清晰边界的链路：
1. **账号接力（推荐，仅登录账号可用）**：登录同一账号后自动同步在线主工作区，或手动选择已开启接力的同账号电脑；同一内网下自动走内网接力直连，外出自动切换云端 Relay；仅可使用当前登录账号有权限的模型。
2. **本地扫码连接（仅本地链路）**：在电脑“设置 → 设备与工具 → 设备互联”开启“允许其他设备连接”，手机扫描二维码或从相册选择二维码图片完成本地配对。
3. **配对码连接（仅本地链路）**：输入局域网地址与 12 位数字配对码完成本地配对。

设备连接沿用原有配对、撤销、心跳与共享目录边界。切换连接会重启手机入口以锁定新的电脑目标；会话与账号文件保留，进行中的流按原有规则取消。

电脑需保持运行和联网。局域网使用设备互联端口（默认 `43123`），公网使用指向该端口的 HTTPS 代理；不公开未鉴权的主服务端口。连接电脑后请求经 `connection.proxy` 直连代理到电脑后端，断开后切回手机本机服务。

构建必须显式设置 `CODA_DESKTOP_ACCOUNT_ORIGIN`、`CODA_DESKTOP_GATEWAY_ORIGIN`、`CODA_DESKTOP_WORKBENCH_ORIGIN`，与桌面主线一致使用 `https://auth.codabot.app`、`https://gateway.codabot.app`、`https://web.codabot.app`。业务代码不硬编码域名。

采用进程内单 Rust 原生宿主（`libcoda_desktop_lib.so`）与 Tauri 2 Android 外壳（`apps/desktop/shell/gen/android` + `tauriPlugin`），仅构建 `arm64-v8a`，不再携带 `libbun.so` 或 JS 服务端脚本；前端静态页与资源通过 `assets/payload/web` 释放到应用程序目录，设置与工作区保存在独立的数据目录（`<filesDir>/data` 与 `<filesDir>/.coda`）。来源和许可证见 [thirdParty.md](thirdParty.md)。

启动时先用系统 WebView 加载独立的本地能力预检页面，通过后直接进入 Coda Bot。检测项与网页入口共用 `@coda/web/browserCapabilities`，检查 12 项 JavaScript 与 CSS 能力，避免旧内核在加载业务依赖时先白屏。

APK 不再内置备用浏览器内核（原 GeckoView 约占安装包 62%）。系统 WebView 无法初始化、无法完成预检或缺少能力时显示启动错误，列出缺少的能力，提示到应用商店更新「Android System WebView」或 Chrome 后重新打开，不继续进入业务页面。页面初始化失败时：已接力电脑的手机先自动重试 2 次，仍失败就切回本机模式（记为主动断开，不再自动同步回同一台电脑）；本机模式失败显示错误页，附可复制的最近日志，建议覆盖安装最新版，仍不行再卸载重装。原生宿主启动失败同样显示标题、原因与可长按复制的日志。不添加旧内核 polyfill；安装了新版 Chrome 或另一份 WebView APK，也不代表系统已切换到该版本。本机页面和宿主可在离线时启动，在线模型仍需网络。

## 后台生成

Rust 宿主由 `tauriPlugin/.../mobileService.kt` 持有并在进程内运行，不随 Activity 结束。本机对话回合（`POST /api/bot`、`POST /api/bot/intro`）与媒体提交/状态恢复入口（`POST /api/ai/media/generate`、`POST /api/ai/media/tasks/recover`）在首次准备前持有请求租约，经 JNI 同步调用 `mobileService.prepareForeground(runId)`，原生确认 Service 已进入 `dataSync` 前台状态后才执行模型/媒体请求；Activity 每次 `onResume()` 都确保 Service 存在，只在 Activity 前台可见或服务已在前台时允许新任务。无法启动前台服务或确认超过 5 秒会明确返回 503，不调用模型；失联不会被当作空闲。通知仍为「Coda 正在后台生成」，Android 13 起首次后台工作时申请一次通知权限，拒绝不影响前台服务运行。

Activity 结束或任务被划掉时，原生通过 JNI 调用 `nativeSetLifecycle(revision, false)` 更新递增生命周期版本。Rust 宿主先关闭新任务入口，并在每 1 秒定时轮询与活跃计数变化时通过 `reportActivityCount(runId, count, revision, acceptingWork)` 回报媒体与对话活跃数；原生仅在版本仍匹配、界面仍关闭且确认活跃数为 0 时停止宿主和 Service。重新打开会递增版本并重新开放入口，旧的空闲确认失效。请求租约直到处理函数/流式响应真正结束才释放，覆盖断流后的准备与落盘。连接电脑时工作在电脑上运行，不走本机任务握手。

接力电脑时，聊天流断开（切到后台、锁屏、划掉应用、网络切换）只停止推送，回复在电脑上照常跑完；回到对话后页面读取会话续上，运行期间每 2 秒刷新一次，不再逐字流式显示。连接电脑时工作在电脑上运行，手机不需要前台服务。

Activity 回到前台时启动普通 Service；锁屏亮起或刚从其他应用切回时系统可能仍判定应用在后台并拒绝启动（`BackgroundServiceStartNotAllowedException`），此时不再让 Activity 崩溃，改在窗口获得焦点后补启动。

自动同步主工作区（首次启动、未主动断开时切回前台、或新完成账号登录后识别到同账号在线电脑）会切换连接并重启手机入口。用户主动断开远程连接切回本机模式后，状态持久化在应用私有数据目录 `mobileConnection.json`（`manualDisconnect: true`），跨应用重启、随机端口变更、前台刷新与进入会话均不再自动重连远程，直至用户在界面上显式点击连接/同步或重新完成一次账号登录。手机宿主经 `RemoteClient`（`crates/codaRuntime/src/routes/connection/runtime.rs`）的 `busyCheck`/`isSwitching` 互斥：本机仍有请求租约、回复或媒体任务时返回 `reason: "busy"` 不切换；切换期间新任务入口返回 503，`/syncPrimary` 结束即释放（已切换时连接已改写，之后的接口都转发到电脑，本机任务入口不再可达）。手动连接与断开不受后台自动同步阻塞，并递增切换代次使在途自动同步失效。

## 构建

脚本支持 Windows 与 macOS，需要 Rust（`aarch64-linux-android` target）、Bun、JDK 17 或更新版本，以及已接受许可的 Android SDK（含 Platform 37.1、Build Tools 36.0.0 与 Android NDK，未设置 `ANDROID_NDK_HOME` 时自动扫描 `$ANDROID_HOME/ndk/`）。QuickJS（`rquickjs-sys`）没有 Android 预生成绑定，构建时用 bindgen 现场生成，脚本让它使用 NDK 自带的 libclang 与 sysroot，不必另装 LLVM。Windows 在仓库根目录执行：

```powershell
# 按实际安装路径填写 SDK / JDK。
$env:ANDROID_HOME = '<Android SDK 路径>'
$env:JAVA_HOME = '<JDK 17 路径>'

# 首次配置时，在同一 SDK 目录接受许可。
& "$env:ANDROID_HOME\cmdline-tools\latest\bin\sdkmanager.bat" --licenses

bun install
bun run --cwd apps/desktop/mobile setup
bun run --cwd apps/desktop/mobile typecheck
$env:CODA_DESKTOP_ACCOUNT_ORIGIN = 'https://auth.codabot.app'
$env:CODA_DESKTOP_GATEWAY_ORIGIN = 'https://gateway.codabot.app'
$env:CODA_DESKTOP_WORKBENCH_ORIGIN = 'https://web.codabot.app'
# 本地开发构建 debug 包（使用默认调试签名）：
bun run --cwd apps/desktop/mobile build

# 发布构建（androidRelease=1）必须提供私有发布密钥：
$env:CODA_ANDROID_KEYSTORE = 'C:\密钥目录\codaAndroidRelease.jks'
$env:CODA_ANDROID_KEYSTORE_PASSWORD = '<Keystore 密码>'
$env:CODA_ANDROID_KEY_ALIAS = 'coda'
$env:CODA_ANDROID_KEY_PASSWORD = '<密钥密码>'
$env:androidRelease = '1'
bun run --cwd apps/desktop/mobile build
```

macOS（以 Homebrew 安装的 `android-commandlinetools` 与 `openjdk@17` 为例）：

```bash
export ANDROID_HOME=/opt/homebrew/share/android-commandlinetools
export JAVA_HOME=/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home
sdkmanager --licenses
bun install
bun run --cwd apps/desktop/mobile setup
bun run --cwd apps/desktop/mobile typecheck
export CODA_DESKTOP_ACCOUNT_ORIGIN=https://auth.codabot.app
export CODA_DESKTOP_GATEWAY_ORIGIN=https://gateway.codabot.app
export CODA_DESKTOP_WORKBENCH_ORIGIN=https://web.codabot.app
# 本地开发构建 debug 包：
bun run --cwd apps/desktop/mobile build

# 发布构建（androidRelease=1）必须提供私有发布密钥：
export CODA_ANDROID_KEYSTORE="$HOME/codaAndroidRelease.jks"
export CODA_ANDROID_KEYSTORE_PASSWORD="<Keystore 密码>"
export CODA_ANDROID_KEY_ALIAS="coda"
export CODA_ANDROID_KEY_PASSWORD="<密钥密码>"
androidRelease=1 bun run --cwd apps/desktop/mobile build
```

macOS 的 `/usr/bin/java` 只是占位程序，未注册 JDK 时无法运行，需显式设置 `JAVA_HOME`。

`setup` 下载固定版本 Gradle 9.6.0 并校验 SHA256 后缓存到 `build/mobile/gradle`，执行 `cargo fetch --locked` 并通过 AGP `prepareDependencies`（app 与 tauri-android、tauri-plugin-opener、coda-mobile-plugin 各库子项目）准备 Android 构建与 Kotlin/rustls 依赖，Gradle 缓存位于 `build/mobile/gradleHome`。SDK 自动安装要求该目录已接受许可；全部模块统一按 SDK Platform 37.1 编译（tauri 自带库写死的 36 在根 `build.gradle.kts` 里改掉），不需要另装 Platform 36。`build` 使用 `--offline` 并禁止 SDK 下载；缺少 SDK、NDK 或缓存时先重新执行 `setup` 并安装对应 NDK。

`build` 先构建统一前端页面（输出到 `build/mobile/web`，不覆盖桌面构建的 `build/web`；设 `CODA_SKIP_SERVER_BUILD=1` 时跳过并沿用已有的 `build/web`），再以 `--features custom-protocol` 与 `TAURI_ENV_TARGET_TRIPLE=aarch64-linux-android` 交叉编译 `libcoda_desktop_lib.so`（Cargo 目标目录默认 `build/mobile/cargoTarget`，编译并发默认 4，可用 `CARGO_TARGET_DIR`、`CARGO_BUILD_JOBS` 覆盖）并生成 Wry/Tauri Kotlin 桥接，随后优先调用 `setup` 锁定的 Gradle 9.6.0 离线组装 APK。APK payload 只保留静态前端资源 `web/` 与 `revision.txt`，不再打包 `libbun.so`、`server.js`、node_modules、节点或插件。`revision.txt` 标识本次资源快照，更新原子替换程序资源，保留用户数据。发行包沿用 R8 优化与资源裁剪。

输出：`build/mobile/codaMobile.apk`。包名为 `com.coda.mobile`，最低 Android 8 / API 26，目标 API 34。

### 图标

安卓图标全部由 `brand/logo/source/buildLogos.py` 从 `logoSource.png` 生成到 `brand/logo/android/`，`build` 把其中的资源目录原样复制进 APK，不在构建脚本里另写图标资源。换图或调整版式时重新运行脚本（依赖用 `uv` 临时安装，见脚本开头），只把 `android/` 拷回仓库即可，其他平台的产物不受影响：

| 资源 | 尺寸（mdpi → xxxhdpi） | 用途 |
| --- | --- | --- |
| `mipmap-*/ic_launcher.png`、`ic_launcher_round.png` | 48 / 72 / 96 / 144 / 192 px | 旧式方形与圆形启动图标 |
| `mipmap-*/ic_launcher_foreground.png` | 108 / 162 / 216 / 324 / 432 px | 自适应图标前景：人物按方形图标的版式放在 72dp 可见区内，底部延伸到 108dp 图层边缘，任何遮罩与动效下都不露截断线 |
| `mipmap-*/ic_launcher_monochrome.png` | 同上 | Android 13 起的主题图标单色层（只保留线条，系统按主题着色） |
| `mipmap-anydpi-v26/ic_launcher*.xml`、`values/ic_launcher_background.xml` | — | 自适应图标定义与白色背景层 |
| `drawable-*/ic_stat_coda.png` | 24 / 36 / 48 / 72 / 96 px | 后台生成通知的小图标（白色填充、线条镂空，留 2dp 边距） |
| `playStoreIcon512.png` | 512 px | 应用商店图标，不进 APK |

### 签名与升级迁移

- **调试构建（默认）**：未设置 `androidRelease=1` 时生成 `debug` 包，使用仓库内的调试签名 `native/defaultSigning.keystore`（别名 `androiddebugkey`），仅用于本地开发调试。
- **发布构建（`androidRelease=1`）**：强制使用私有发布密钥，不再使用或回退到仓库内的 `defaultSigning.keystore`。构建脚本通过环境变量（Gradle 亦支持同名属性）读取：
  - `CODA_ANDROID_KEYSTORE`（本机 keystore 文件路径）或 `CODA_ANDROID_KEYSTORE_BASE64`（keystore 文件的 Base64 编码，临时解码到 `build/mobile/androidSigning<随机后缀>/release.keystore`，目录 `0700`、文件 `0600`，构建后只删除本次创建的临时目录，外部传入的密钥文件不清理）
  - `CODA_ANDROID_KEYSTORE_PASSWORD`（Keystore 口令）
  - `CODA_ANDROID_KEY_ALIAS`（密钥别名）
  - `CODA_ANDROID_KEY_PASSWORD`（密钥口令；PKCS12 格式与 `CODA_ANDROID_KEYSTORE_PASSWORD` 相同）
  缺少任一配置时，构建在开始前直接报错中止；口令仅经子进程环境变量传递，不进入命令行参数或日志。构建结束时执行 `apksigner verify --verbose --print-certs` 打印签名证书 SHA-256 指纹，并校验签名证书与公钥不等于仓库默认密钥（纵深防御）。
- **首次生成私有发布密钥**：使用 JDK 自带的 `keytool` 生成 PKCS12 格式发布密钥：
  ```bash
  keytool -genkeypair -v \
    -keystore ~/codaAndroidRelease.jks \
    -storetype PKCS12 \
    -keyalg RSA -keysize 4096 -validity 10000 \
    -alias coda \
    -dname "CN=CodaBot Release, O=CodaBot, C=CN"
  chmod 600 ~/codaAndroidRelease.jks
  ```
  生成后**必须将密钥文件与口令离线安全备份**，严禁提交到代码仓库、写入镜像或打印到日志。Android 覆盖升级要求新旧 APK 的签名证书一致，一旦丢失私有发布密钥，已安装用户将无法直接覆盖升级。
- **旧版默认签名包升级说明**：此前已安装由仓库默认调试密钥（`defaultSigning.keystore`）签名的旧版本 APK 的设备，在升级到私有发布密钥签名的公测/正式包时，Android 会因签名证书不同拒绝直接覆盖安装（`INSTALL_FAILED_UPDATE_INCOMPATIBLE`）。升级前请先在应用内导出需要保留的文件，**卸载旧包后再安装新包**；切换为固定私有发布密钥后，后续版本即可正常覆盖安装并保留应用数据。

版本默认沿用 根 `appVersion.ts` 解析的版本，可通过 `appVersion` 指定 `X.Y.Z`（或 `X.Y.Z-(dev|alpha|beta|rc).N`）。

## 发布

Android 发布包由维护者自部署发布链路构建：`selfBuild.ts` 选中 `androidArm64` 时以 `androidRelease=1` 与私有发布签名构建，产物 `coda-X.Y.Z-android-arm64.apk` 附加到 GitHub Release。`publishRelease.ts` 在含 Android 时把发布说明（去掉 HTML 注释标记）另存为 `coda-X.Y.Z-android-arm64.md`，先于 APK 上传到 R2（只进 R2，不进 Release 附件），供应用内更新弹窗读取；APK 没有更新清单，官网按 R2 中的 APK 文件名判断最新版本。仓库不提供 GitHub Actions 构建，发布流程见 [`docs/development.md`](../../../docs/development.md)「发布、更新与插件同步」。

本地需要复现发布构建时，配置上述 `CODA_ANDROID_*` 环境变量并设置 `androidRelease=1`，然后执行同一个 mobile `build` 命令。

## 安装到 ARM64 设备

```powershell
$adb = Join-Path $env:ANDROID_HOME 'platform-tools\adb.exe'
& $adb devices -l
& $adb -s <设备序列号> install --no-incremental -r build/mobile/codaMobile.apk
& $adb -s <设备序列号> shell am start -W -n com.coda.mobile/.MainActivity
```

设备序列号以 `adb devices` 输出为准；仅支持运行 ARM64 原生库的设备，不再提供 x86_64 APK。

打开后进入卡牌舞台。滑动卡牌带切换会话、长按输入框语音、查看设置、选择模型、连接电脑后发起后台任务；覆盖安装保留账号和会话数据，卸载会清除。真实登录、模型生成、授权回传及真机键盘需要分别验收，构建通过不等于这些链路均已通过。

## 手机会话与附件

会话与附件使用应用私有目录，文件接口仍复用 Coda Bot 的工作区路径校验与原子保存。手机首版不提供 Work 工程入口，既有工程数据保留。通过 Android 系统文件选择器导入文件，通过系统保存对话框导出文件；系统选择器返回的 `content://` 地址不作为后端普通文件路径使用。

保存对话框默认请求打开内部存储的 `Download` 目录，用户仍可选择其他位置；系统不支持该初始目录时会使用自身默认位置。部分模拟器的「下载」快捷入口可能存在写入授权异常，此时请改用「内部存储 → Download」。

程序资源与用户数据分开存放：更新 APK 可以替换页面和插件，不能覆盖设置、项目或生成素材。需要迁移或卸载前，应先导出需要保留的文件。

```powershell
& $adb -s <设备序列号> logcat -s CODAMobile AndroidRuntime
& $adb -s <设备序列号> shell am force-stop com.coda.mobile
```

## 当前范围

- 复用真实 Coda Bot 前端聊天组件与进程内单 Rust 宿主；Rust 本机网关仅监听 `127.0.0.1` 随机端口，启动票据换 `HttpOnly; SameSite=Strict` Cookie 覆盖页面、接口和流式请求。
- 在线模型仍需要联网、当前站点账号和有效权益；本地安装不等于离线运行云端模型。
- 文件、终端、构建、插件和 FFmpeg 等执行全部交给已连接电脑；不在手机上提供这些工具。
- 有后台工作时由前台服务保活；部分厂商系统仍会清理后台，需要用户关闭电池优化或允许自启动。
- MuMu 等模拟器的验证不能代替 ARM64 真机验证；真实手机上的系统 WebView 预检提示、离线启动、相机、文件导入导出、内存、媒体编解码及前台服务后台行为仍需单独确认。
- 支持 Windows、macOS 本地构建与签名，正式包经维护者自部署发布链路产出，不包含应用商店上架流程。
