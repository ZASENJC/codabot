# Bot 本体与能力隔离

[返回仓库总纲](../../AGENTS.md) · 本页是总纲的强制细则，路径以仓库根为准。

## 会话与权限

- **定位与切换**：bot（界面名 Coda）是产品本体，工作区在 `~/.coda`，每个 Coda 有专属文件夹 `cd-<uuid>`，顶层 `shared/` 共用。Work、Harness、Science 等模块装进 Coda Bot 使用，不是与 Coda 并列的“模式”。
  Coda 与各已安装启用模块按路由与左侧垂直居中的竖向一级入口胶囊切换：Coda 为 `/coda`，Work 为 `/work`、`/workbench` 与 `/workspace`，Harness 为 `/harness`，Science 为 `/science`，保留 `/home`、`/canvas`、`/module/*` 重定向。
- **切换不中断工作与页面记忆**：在一级入口间切换时，各模块最后停留的页面隐藏留在后台，切回时原样继续、不重新进入（Work 首页与协作空间、Harness、Science；设置引导预览页除外）。已打开的 `/workbench` 只在切到 `/coda` 或 `/harness` 时留在后台保活；进入 `/science` 前先经守卫保存并释放后台 `/workbench` 的租约后卸下，但记住该工程，回到 Coda、Harness 或 Work 时重新挂载并领取租约。
  离开 `/science` 前照常经离开守卫（`registerScienceLeaveGuard`）停流、保存并释放租约，页面留在后台，切回时重新领取（他端占用时询问接管，不接管则回到入口页）。留在后台的协作空间被换成别的 Work 页面、Coda 在后台打开画布或关闭 Work / 协作空间显示时，先确认放弃未保存的文档。
- **代码归属**：宿主无关的人设、提示词、回复决策与权限放 `packages/bot`（不读写磁盘、不导入 `apps/*`）；客户端原生回合装配放 `crates/codaRuntime`（桌面 `src/desktop/`、Android `src/mobile/`），由外壳注入网关、模型和工具权威。
- **运行位置**：本体运行在用户自己的设备上，桌面、安卓、设备互联与 Web 接力共用 `apps/desktop/web` 与 `crates/codaRuntime`。Android 卡牌舞台 MVP 只提供 Coda 对话界面（原「创作」页前端已移除）：连接电脑后端时直连代理电脑；未连接时运行进程内单 Rust 宿主（`Platform::Phone` 纯对话，工具目录为空，不含群聊协作），凭据经 `AndroidKeyStore` AES-256-GCM 密封保存。
  Coda 回复在页面断开后继续运行，只有主人点停止才中止；Android 由前台服务保活 Rust 宿主，原生 iOS 遵守系统后台时限并按会话恢复。数据保存在实际执行的本机，云端宿主须用户另行确认。
- **会话与文件边界**：bot 与 Work 的会话互不出现。bot 只经 `workbench` 工具操作最近项目中、通过当前请求工作区校验的工作台，由发起对话的页面在后台执行。已绑定 iOS 的签名单聊由[主工作机](../botContinuity.md#工作台操作)的主窗口协调，实际承载 Work 的本机窗口凭自己的租约一次性领取并执行。两种情况都拒绝操作主人正在 Work 编辑的其他工程或他端占用的工程，不直接改工作台 JSON。没有可用执行页面时不派发。
  bot 文件工具只在 `~/.coda` 内读写：写限于当前 Coda 的 `cd-<uuid>/` 与顶层 `shared/`、`assets/`、`skill/`，`.agent/`、`.coda.json`、`bots.json` 只读。
- **权限审查**：bot 的每次 Coda 工具调用都经 `packages/bot` 的 `reviewToolCall()` 按主人选的权限模式（自动 / 每次询问 / 完全访问）审查：需要授权的操作须主人在授权卡上允许，没有提问通道时直接拒绝（唯一例外是权限连接器：IM 里主人的回合与例行任务运行可按主人长期授权放行「需要授权」一档，没命中则登记待批、到 App 批准后自动继续，见 `docs/imConnectorDesign.md`）；自动模式下主人本轮原话已明确要求的操作可经复核执行，复核失败退回授权；硬性禁止的破坏性命令在任何模式下都不执行。
  harness 工具、bot 间协作与例行任务工具只对主人开放，统一由 `toolsForSender()` 判定；宿主和插件都不能放宽。长期授权只能由主人在权限连接器设置或 App 里的授权卡上给出（匹配规则在 `packages/bot` 的 `matchStandingGrant()`），改 IM 连接一类（`connector.change`）、硬性禁止与必须逐次确认的操作都不受长期授权影响。
- **周边能力隔离**：社交平台连接等周边能力作为可单独启停与配置的内置工具或自定义插件隔离实现，对话核心不含平台专属代码与提示词（内置连接器后端在 `crates/codaRuntime` 原生实现、配置面板在 `apps/desktop/web` 按需懒加载，自定义连接器走 v2 工具插件）。
  所有 IM 平台上的授权（群聊认出主人、长期授权、待批请求）统一由内置的权限连接器 `permissionConnector` 管理，数据在受保护的 `<data>/toolData/permissionConnector/`，只经宿主路由写入（Coda 经 `appOperation` 发来的管理请求一律拒绝），IM 连接器只登记自己、不另存授权。
  QQ 会话记忆按白名单为每个群聊、私聊各建一套独立记忆库，放在主 Coda 文件夹下的 `QQ记忆/<会话目录>/.memory/`，与主记忆库及其他会话互不可见，只经 `crates/codaRuntime/src/qqChatMemory.rs` 读写（见 `docs/imConnectorDesign.md` §7）。

## 单聊本地内核

桌面本机主人手动单聊，以及经单独授权的原生 iOS 主工作机接力单聊可选择电脑上的 Codex 或 agy。群聊、后台与普通接力不得获得外部内核权限。切换只给电脑本机主人和已批准 Bot 设备上的真人，首次数据授权只给真人，都不做成工具。首次向各外部内核交接前按 Bot 确认。原生工具执行遵循 CLI 权限，直接继承主人当前完全访问模式，其他模式不自动批准，Coda 自有工具审查保持不变。宿主为该回合分别签发只读回忆和[模块工具](./tools.md)许可。回忆不向普通 MCP 客户端开放，不传群聊，不授予写记忆权限。模块调用取当前 Bot、发起端、插件绑定和实际可用工具的交集，每次经过宿主审查。终止或撤权时一并收回，外部 CLI 自身的原生权限不作为宿主授权。其余入口仍用原有内核。见[单聊立项](../botLocalKernelsDesign.md)。

## 主工作机与对话同步

登录后存量对话归首次登录账号。桌面与原生 iOS 直接同步单聊、群聊和附件，默认角色合并，冲突保留，删除双向传播。按发行方、租户、主体、主机与获批设备隔离，电脑逐台批准和撤销。设备签名与票据经专用 Bot 接力接口验证，签发和管理只给真人。凭据、供应商及完全访问设置留在电脑，原始本机接口不开放给手机。详见[对话同步](../botContinuity.md)。
