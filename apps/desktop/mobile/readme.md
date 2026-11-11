# Coda Bot Android

首版只提供 Coda 会话列表、聊天、详情、设置和「创作」（图片、视频、音乐异步生成），没有 Work、画布、文件编辑器或远程桌面入口。页面仍在 `apps/desktop/web`，聊天组件、流式消息、模型选择、附件、授权卡和账号服务与桌面共用；移动端导航位于 `components/mobile/`。

## 账号接力与本地配对、本机独立对话

- **已连接电脑/服务器后端（两条独立链路）**：
  - **账号登录接力链路（打通桌面端 / 移动端 / 服务器后端）**：在桌面端或服务器后端的“设置 → 设备互联”中可开启接力并设为**该账号的主工作区**（可选指定主工作区目录）。其他桌面端、手机端或服务器后端登录同一账号后自动同步并接力连接在线的主工作区，也可在“连接电脑 → 账号接力”中选择同一账号下的任意在线设备。接力链路具备**内网/云端自适应切换**：当手机与电脑处于同一局域网时自动走内网接力直连（端口 `43124`），手机外出离开内网时自动无缝切换到云端 Relay。**接力严格鉴权**：仅限同一登录账号可用，且在接力链路上仅能使用当前登录账号有权限的模型（经 SSO `/v1` 网关核验，屏蔽并拒绝本机离线自定义供应商模型）。
  - **本地扫码或配对码直连（仅本地链路）**：在电脑“设置 → 设备互联”开启“允许其他设备连接”（或使用 Linux 后端配对信息）后，手机通过扫描二维码或输入局域网地址 + 12 位数字配对码完成本地配对直连。
  - 连接后客户端经 `connection.proxy` 透明代理到目标机器后端，直接展示并操作目标机器上的全部 Coda 会话、群聊、分组、记忆、例行任务与工具，同步识别并展示已登录的账号与额度，授权卡、模型选择卡与提问卡直接在当前聊天交互。
- **未连接电脑后端（本机对话模式）**：未连接或断开远程连接时，手机运行本机 `@coda/server/app`，直接使用手机上已登录账号（经 SSO `/v1` 网关）或已配置自定义供应商所拥有的模型进行对话、聊天。手机在账号面板内直接输入账号密码（及两步验证码）登录，由本机服务向 SSO 完成认证并经 PKCE S256 换取 OIDC 令牌，账号与自定义供应商凭据密封保存在应用私有目录，不跳转外部系统浏览器；手机本机不启动插件、MCP、例行任务调度器或本地终端工具。

## 界面与操作

- 会话列表采用头像、名称、最近消息、时间与折叠分组；左上角设置按钮实时展示当前登录账号头像徽章，列表顶部在识别到同账号主工作区或在线电脑时提供一键「同步主工作区 / 连接同步」入口；底部搜索，右上角新建。详情页提供重命名、分组、资料库和电脑连接状态（区分内网接力、云端接力与本地直连）。
- 聊天页顶部是返回、会话标题和详情入口；底部固定输入条。“+”中提供附件、模型和上下文入口，语音与发送保留在输入条上。触屏 Enter 换行，点击发送或 Ctrl / Command + Enter 发送。
- 设置采用全屏分组列表，本机模式下复用账号、供应商、个性化和关于面板，连接电脑模式下同步展示电脑端已登录账号与实时额度；不加入未实现的订阅、保管库、通知或时区开关。权限只影响下一次工具请求，不放宽电脑自身策略。
- 路由记录页面层级，系统返回与界面返回保持一致。已打开聊天保持挂载，返回列表或设置不取消回复。消息继续虚拟滚动，复杂工具表单按需加载。
- 跟随系统方向与旋转锁定，状态栏与底部导航栏透明沉浸（图标颜色随主题切换），内容经页面安全区与原生容器避让刘海、状态栏、底部导航条与软键盘。聊天界面固定 100% 视口，旧横屏缩放值保留在设置记录但不用于手机首版。

## 设备连接

通过列表左下角、列表顶部同账号横幅或“设置 → 连接电脑”管理设备连接，分为两条清晰边界的链路：
1. **账号接力（推荐，仅登录账号可用）**：登录同一账号后自动同步在线主工作区，或手动选择同账号下的桌面端/服务器后端开启接力；同一内网下自动走内网接力直连，外出自动切换云端 Relay；仅可使用当前登录账号有权限的模型。
2. **本地扫码连接（仅本地链路）**：在电脑“设置 → 设备互联”开启“允许其他设备连接”，手机扫描二维码或从相册选择二维码图片完成本地配对。
3. **配对码连接（仅本地链路）**：输入局域网地址与 12 位数字配对码完成本地配对。

设备连接沿用原有配对、撤销、心跳与共享目录边界。切换连接会重启手机入口以锁定新的电脑目标；会话与账号文件保留，进行中的流按原有规则取消。

电脑需保持运行和联网。局域网使用设备互联端口（默认 `43123`），公网使用指向该端口的 HTTPS 代理；不公开未鉴权的主服务端口。连接电脑后请求经 `connection.proxy` 直连代理到电脑后端，断开后切回手机本机对话后端。

构建必须显式设置 `CODA_DESKTOP_ACCOUNT_ORIGIN`、`CODA_DESKTOP_GATEWAY_ORIGIN`、`CODA_DESKTOP_WORKBENCH_ORIGIN`，与桌面主线一致使用 `https://auth.codabot.app`、`https://gateway.codabot.app`、`https://web.codabot.app`。业务代码不硬编码域名。

使用官方 **Bun 1.4.2 Android** 运行时，仅构建 `arm64-v8a`。打包参考社区 [minapk](https://github.com/jjtseng93/minapk) 的原生库目录启动方式；通过 Gradle 与 Android SDK 构建，不依赖其终端环境。Bun 运行时随 APK 安装到原生库目录，JS、WASM 和页面复制到应用程序目录，设置与工作区保存在独立的数据目录。来源和许可证见 [thirdParty.md](thirdParty.md)。

启动时先用系统 WebView 加载独立的本地能力预检页面，通过后直接进入 Coda Bot。检测项与网页入口共用 `@coda/web/browserCapabilities`，检查 12 项 JavaScript 与 CSS 能力，避免旧内核在加载业务依赖时先白屏。

APK 不再内置备用浏览器内核（原 GeckoView 约占安装包 62%）。系统 WebView 无法初始化、无法完成预检或缺少能力时显示启动错误，列出缺少的能力，提示到应用商店更新「Android System WebView」或 Chrome 后重新打开，不继续进入业务页面。不添加旧内核 polyfill；安装了新版 Chrome 或另一份 WebView APK，也不代表系统已切换到该版本。本机页面和后端可在离线时启动，在线模型仍需网络。

## 后台生成

Bun 由前台服务 `native/src/mobileService.kt` 持有，不随 Activity 结束。服务端每秒统计本机后台工作数（运行中且不在等主人答卡的 Coda 回复，加上执行中的媒体任务），变化时在标准输出写一行 `CODA_MOBILE_ACTIVITY=<数量>`：大于 0 时服务进入前台并显示「Coda 正在后台生成」常驻通知（类型 `dataSync`），降为 0 时撤下通知；界面已关闭且数量为 0 时停止 Bun 与服务。Android 13 起首次出现后台工作时申请一次通知权限，拒绝不影响运行。重新打开应用时复用仍在运行的 Bun。

聊天流断开（切到后台、锁屏、划掉应用、网络切换）只停止推送，回复在服务端照常跑完；回到对话后页面读取会话续上，运行期间每 2 秒刷新一次，不再逐字流式显示。连接电脑时工作在电脑上运行，手机不需要前台服务。

「创作」页（`components/mobile/mobileStudio.vue`）在 Coda 工作区（`~/.coda`）调用桌面共用的 `/api/ai/media/generate` 与 `tasks/*` 异步接口，结果写入 `assets/generated/`，可保存到手机；提交后可以离开页面，回来按原请求标识查询，不重新提交。

## 构建

脚本支持 Windows 与 macOS，需要 Bun、JDK 17 或更新版本，以及已接受许可的 Android SDK 目录。`setup` 自动安装 Platform 37.1 和 Build Tools 36.0.0；Windows 用 PowerShell 解压，macOS 用系统 `unzip`。Windows 在仓库根目录执行：

```powershell
# 本机已有的 SDK / JDK；其他机器按实际安装路径调整。
$env:ANDROID_HOME = 'D:\SDK'
$env:JAVA_HOME = 'D:\Android Studio\jbr'

# 首次配置时，在同一 SDK 目录接受许可。
& "$env:ANDROID_HOME\cmdline-tools\latest\bin\sdkmanager.bat" --licenses

bun install
bun run --cwd apps/desktop/mobile setup
bun run --cwd apps/desktop/mobile typecheck
$env:CODA_DESKTOP_ACCOUNT_ORIGIN = 'https://auth.codabot.app'
$env:CODA_DESKTOP_GATEWAY_ORIGIN = 'https://gateway.codabot.app'
$env:CODA_DESKTOP_WORKBENCH_ORIGIN = 'https://web.codabot.app'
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
androidRelease=1 bun run --cwd apps/desktop/mobile build
```

macOS 的 `/usr/bin/java` 只是占位程序，未注册 JDK 时无法运行，需显式设置 `JAVA_HOME`。

`setup` 显式下载固定版本 ARM64 Android Bun 和 Gradle 9.6.0，校验 SHA256 后分别缓存到 `build/mobile/runtime`、`build/mobile/gradle`；随后由 AGP 9.4.0 自动安装所需 SDK，并准备构建依赖，Gradle 缓存位于 `build/mobile/gradleHome`。SDK 自动安装要求该目录已接受许可。`build` 使用 `--offline` 并禁止 SDK 下载；缺少 SDK 或缓存时先重新执行 `setup`。

`build` 复用根目录的 `build:server` 准备共用前端和服务依赖，再构建手机聊天宿主。APK payload 只保留 `server.js`、共享代码块、`web` 与文档读取所需依赖，不再复制节点、可执行工具、扩展、技能或 MCP stdio；构建机上的 anydoc 原生平台包（如 `anydoc-darwin-arm64`）在 Android 上无法加载，打包时删除，只保留 `anydoc-wasm` 回退。`revision.txt` 标识本次资源快照，更新原子替换程序资源，保留用户数据。发行包沿用 R8 优化与资源裁剪。

输出：`build/mobile/codaMobile.apk`。包名为 `com.coda.mobile`，最低 Android 8 / API 26，目标 API 34。本地和 CI 共用仓库内公开的默认签名 `native/defaultSigning.keystore`，别名为 `androiddebugkey`，密码均为 `android`。沿用此前本地默认签名，不再每次生成密钥，后续版本可直接覆盖安装并保留应用数据。

版本默认沿用 `electrobun.config.ts` 的 `app.version`，可通过 `appVersion` 指定 `X.Y.Z`。Android `versionCode` 按 `X × 1000000 + Y × 1000 + Z` 生成，Y、Z 不超过 999，结果须在 1–2100000000 内；更新时使用更高版本号。

## GitHub Actions

在 Actions 中选择 **Debug build → Run workflow**，将 `target` 设为 `androidArm64` 可单独构建 ARM64 APK，选择 `all` 会同时构建桌面与 Android。版本留空时使用所选标签或项目配置。Android 默认生成 debug 包，可在本次运行的 Artifacts 或 Summary 中下载。开启 `androidRelease` 会启用 R8 和资源裁剪、关闭 `debuggable` 并去掉文件名中的 `-debug` 后缀；发布和分发应使用此模式。两种模式使用相同默认签名，无需配置 Android Secrets。

现有 **Release Coda Bot** 工作流在推送 `vX.Y.Z` 标签或手动发布时，会并行构建桌面与 Android，全部成功后将 `coda-X.Y.Z-android-arm64.apk` 附加到同一个 GitHub Release。Android APK 暂不上传到桌面更新托管接口，应用内「前往 GitHub 更新」会打开最新发布页。

CI 使用 Windows 2025 自带 JDK 17 和已接受许可的 Android SDK 目录；依赖安装后，mobile `setup` 负责准备所需 SDK 与构建依赖，再执行离线 `build`。默认签名文件直接来自源码，Android 构建不读取签名 Secrets。

本地需要复现发布构建时，设置 `androidRelease=1`，然后执行同一个 mobile `build` 命令。

## 安装到 ARM64 设备

```powershell
$adb = Join-Path $env:ANDROID_HOME 'platform-tools\adb.exe'
& $adb devices -l
& $adb -s <设备序列号> install --no-incremental -r build/mobile/codaMobile.apk
& $adb -s <设备序列号> shell am start -W -n com.coda.mobile/.mobileActivity
```

设备序列号以 `adb devices` 输出为准；仅支持运行 ARM64 原生库的设备，不再提供 x86_64 APK。

打开后进入 Coda 会话列表。创建会话、查看聊天与设置、选择模型、连接电脑后发起后台任务；覆盖安装保留账号和会话数据，卸载会清除。真实登录、模型生成、授权回传及真机键盘需要分别验收，构建通过不等于这些链路均已通过。

## 手机会话与附件

会话与附件使用应用私有目录，文件接口仍复用 Coda Bot 的工作区路径校验与原子保存。手机首版不提供 Work 工程入口，既有工程数据保留。通过 Android 系统文件选择器导入文件，通过系统保存对话框导出文件；系统选择器返回的 `content://` 地址不作为后端普通文件路径使用。

保存对话框默认请求打开内部存储的 `Download` 目录，用户仍可选择其他位置；系统不支持该初始目录时会使用自身默认位置。本机 MuMu 的「下载」快捷入口存在写入授权异常，测试时请使用「内部存储 → Download」。该位置已完成导出并核对文件一致。

程序资源与用户数据分开存放：更新 APK 可以替换页面和插件，不能覆盖设置、项目或生成素材。需要迁移或卸载前，应先导出需要保留的文件。

```powershell
& $adb -s <设备序列号> logcat -s CODAMobile AndroidRuntime
& $adb -s <设备序列号> shell am force-stop com.coda.mobile
```

本机开发先执行 `bun run build:server` 准备真实前端和插件，再运行 `bun run --cwd apps/desktop/mobile dev`，打开终端打印的完整 URL。开发数据单独保存在 `build/mobile/data`。

## 当前范围

- 复用真实 Coda Bot 前后端和聊天组件；Bun 仅监听本机随机端口，应用会话鉴权覆盖页面、接口和流式请求。
- 在线模型仍需要联网、当前站点账号和有效权益；本地安装不等于离线运行云端模型。
- 文件、终端、构建、插件和 FFmpeg 等执行全部交给已连接电脑；不在手机上提供这些工具。
- 有后台工作时由前台服务保活；部分厂商系统仍会清理后台，需要用户关闭电池优化或允许自启动。
- Bun Android 仍为实验性支持。MuMu 的验证不能代替 ARM64 真机验证；真实手机上的系统 WebView 预检提示、离线启动、相机、文件导入导出、内存、媒体编解码及前台服务后台行为仍需单独确认。
- 支持 Windows、macOS 本地构建和 GitHub Actions APK 构建与签名，不包含应用商店上架流程。
