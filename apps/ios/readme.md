# Coda Bot · iOS 与 iPadOS

可在当前设备处理的授权卡在说明下方显示「允许…」。点按钮或卡片打开授权选项，选定后才提交决定。

最低系统 26。原生应用由 `codaIos.xcodeproj` 中的 Swift / UIKit 入口和 `coda-ios` Rust 静态库组成，复用根 Cargo workspace。产品范围、设备授权和验收清单见[立项设计](../../docs/iosNativeDesign.md)，跨端接口生成见[开发白皮书](../../docs/developerWhitepaper.md)。

## 入口

[开场](./app/welcome.swift)将角色建议填入草稿。[Bot 对话](./app/bot.swift)在输入框左侧放附件，右侧共用一个内核与模型菜单。本机单聊选中模型后可按模型目录选择思考强度。主工作机单聊选中内核后，在同一菜单内直接切换到模型列表。打开内核菜单时预取账号模型，已授权的主工作机同时读取两种原生目录。点选后先展示缓存，后台刷新，电脑确认前暂不能选模型或发送。快速切换时顺序写回，等待中的选择只保留最后一项。Codex 只有一个入口，原生模型和 Coda 模型在模型菜单分组列出，选择对应模型时切换通道。本机群聊选择成员。主工作机单聊的原生选项和媒体能力来自[签名目录查询与宿主事件](../../docs/botLocalKernelsDesign.md#原生模型与对话)。

[对话页](./app/conversation.swift)支持快速置底和展开[工具调用参数与结果，含 JSON 格式化](../../docs/iosNativeDesign.md#消息正文与复制)，高德地图工具结果显示原生地图、路线叠加、地点标记、横向地点图片卡和天气预报卡。地点图片直接从高德返回的在线 URL 加载，使用进程内图片缓存和仅内存的 URL 缓存，不把图片写入会话目录。按消息标识提供[查找定位](./app/chatFind.swift)、左滑删除和长按菜单。工具、提问、附件和报错共用[消息卡片](./app/messageCard.swift)，正文图片由[在线图片](./app/onlineImage.swift)加载。[手机查询](./app/phoneQuery.swift)在回合中提供[当前位置、附近地点和天气](../../docs/iosLocationDesign.md)。[Markdown 解析](./app/messageMarkdown.swift)和[气泡排版](./app/markdownBody.swift)负责[消息正文与复制](../../docs/iosNativeDesign.md#消息正文与复制)。角色和群聊移除走[双向删除](../../docs/botContinuity.md#双向删除)。

[账号设置](./app/settings.swift)显示浏览器回调后的[登录进度](../../docs/botContinuity.md#登录处理)，退出登录时可选择仅退出或[切换账号并清理本机历史](../../docs/botContinuity.md#切换账号与接力权限)。

[主工作机](./app/botContinuity.swift)负责[按账号绑定](../../docs/botContinuity.md#切换账号与接力权限)、[离线与手动断开](../../docs/botContinuity.md#离线和手动断开)、前台同步、[缺失附件提示](../../docs/botContinuity.md#存量对话与附件)和切换前对齐，[执行端选择](./app/application.swift)按稳定角色标识接续。已绑定设备使用签名接口操作主工作机的三种单聊内核，Rust 维护授权与合并。见[对话同步](../../docs/botContinuity.md)。

| 位置 | 职责 |
| --- | --- |
| `app/application.swift`、`app/controls.swift` | 五入口导航、设备选择、iPad 分栏、系统菜单定位、编辑器和通用列表 |
| [触控反馈](./app/touchFeedback.swift) | 前台窗口的 UIKit 触感、菜单及确认操作 |
| [会话侧栏](./app/sessionSidebar.swift) · [会话卡片](./app/sessionCards.swift) | 模块一级页右划展开、卡片与底部操作，复用 [Bot](./app/bot.swift) 列表和宽屏分栏 |
| `app/transport.swift`、`bridge.h`、`src/lib.rs` | 进程内调用、受限分块通道、取消、宿主生命周期与[容器变更后的会话恢复](../../docs/iosNativeDesign.md#43-覆盖安装后的会话恢复) |
| `app/clientApi.swift`、`app/pixelFrames.json` | 跨端契约和设计资源的生成结果，不直接修改 |
| `app/moduleDock.swift`、`app/composerLight.swift`、`app/pixelStatus.swift` | 系统标签栏底栏、模块菜单和拖放编辑、输入与录音动效、像素状态 |
| `app/botPortraits.swift` | 按当前执行端和角色目录读取自定义头像，供列表、开场和群聊消息复用 |
| `app/modelMenu.swift`、`app/providerEditor.swift` | 圆形模型菜单、[品牌图标](./app/modelIcon.swift)与[共用别名](../../packages/modelIcons/readme.md)、供应商配置与连接测试 |
| `app/bot.swift`、`app/conversation.swift`、`app/settings.swift` | 角色、房间、模型、交互卡与回复校验、记忆与账号 |
| `app/attachments.swift`、`app/attachmentStrip.swift`、`app/voiceClip.swift` | 系统照片与文件选择、草稿附件预览与移除、长按空输入区转写和电脑单聊的[原声录制](../../docs/iosNativeDesign.md#录制原声) |
| `app/work.swift`、`app/harness.swift`、`app/terminal.swift`、`app/science.swift`、`app/news.swift` | 电脑接力界面，程序与项目在电脑执行 |
| [外部内核提问页](./app/elicitForm.swift) | 表单提问的解析、校验与提交，规则同[桌面提问卡](../../packages/harness/src/acp/acpElicitForm.ts) |
| `app/harnessTui.swift`、`app/harnessInput.swift` | Harness 远程 TUI 会话页，与对话页共用的附件、命令、计划与任务输入栏 |
| `buildRust.sh`、`src/bin/iosRelease.rs` | Xcode 构建阶段、iOS 本地构建与签名导出 |

[应用图标](./app/appIcon.icon/icon.json)使用 Icon Composer，图层来自[品牌矢量标识](../../brand/logo/mark/logoMark.svg)。外观见[原生界面](../../docs/designSystem.md#133-原生-ios-与-ipados)。

## 开发

在 Apple 芯片 Mac 安装支持 iOS 26 的 Xcode 和模拟器运行时。在仓库根目录执行下列命令。

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
xed apps/ios/codaIos.xcodeproj
```

选择 `codaIos` 和 iPhone 或 iPad 模拟器。Xcode 解析锁定的 SwiftTerm 后，如提示启用构建插件，请先核对来源、版本和生成器。Xcode 构建阶段会自动链接对应目标的 Cargo 产物。使用命令行时让 Xcode 根据目标选择 SDK，避免给在 Mac 上运行的包插件强制指定手机 SDK。

```sh
xcodebuild -project apps/ios/codaIos.xcodeproj -scheme codaIos -configuration Debug -destination 'generic/platform=iOS Simulator' build
```

模拟器调试保留 Xcode 默认的本地签名和应用标识，供系统钥匙串识别。关闭签名会导致凭据无法保存。构建参数中仅对未签名的通用真机产物禁用签名。

应用显示名为 Coda Bot。Debug 使用独立开发标识，Release 使用原 iOS 产品标识。测试用模拟器与真机分别验收。SwiftTerm 使用 MIT 许可证，来源与版本见 [SwiftTerm 1.99.6](https://github.com/migueldeicaza/SwiftTerm/tree/v1.99.6)。签名和导出参数见[开发与构建](../../docs/development.md#原生-ios-构建)。
