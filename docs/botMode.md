# Coda 本体与模块入口

界面上 bot 叫 **Coda**（品牌名，不翻译），Work 对应 **Coda for Work**，Harness 对应 **Coda Harness**。从 M1 起，`appMode` 使用产品系列标识 `"bot" | "work" | "harness" | "science"`（读到旧本地存储 `coda.appMode` 的 `"harness"` 自动迁移为 `"work"`）；Coda 工具 `openInHarness` 因兼容会话历史保留工具名，职责仍是在 Work 中打开工程。

> Coda Bot 按产品系列组织（见 [`productFamily.md`](./productFamily.md)）：本体是 Coda，产品系列的其他产品作为模块装进来，Coda 与 Work、Harness、Science、News 不是并列的“两种模式”。`/harness` 独立页面来自独立前端包 `@coda/harness`（原 Work 工作区顶部的内嵌 Harness 覆盖层已于 2026-12-08 移除）。

Coda Bot 的本体是个人 Agent（bot），所有交互都可以通过和 bot 对话完成。目前前端可启用的一级入口模块包含 **Work**（Coda for Work）、**Harness**（Coda Harness）与 **Science**（Coda for Science），均仅桌面：

- **Coda**（入口 ID `bot`）：用自然语言和 bot 聊天。bot 默认就是用户的助手，问题直接回答，事情用自己工作区（顶层 `~/.coda`，每个 Coda 拥有独立的 `cd-<uuid>` 专属文件夹）里的工具直接做，不把任务交给 Work；只有主人明确要求“在 Work 中打开”某个工程时，才带主人去 Work。
- **产品系列与模块入口**（参见 [`productFamily.md`](./productFamily.md)）：Coda 是本体，Work、Harness、Science 是可独立关闭或删除的模块。
- **Work 路由正名**：从 W1 起 Work 路由统一为 `/work`（首页）、`/workbench`（画布工作台）与 `/workspace`（团队协作空间，保留 `/home` 与 `/canvas` 重定向）。Coda Bot 新增内置 `"workspace"` 折叠工具组（现已由 WT1–WT4 扩充为 35 个小驼峰工具）与 `workspaceDeployer`（「协作空间向导」）预设（需 Work 启用），支持经 `builtinTools/workspace/cfDeployCard.vue` 内存提交 Cloudflare API Token（零入模，并在聊天输入框拦截疑似 API Token 粘贴/发送）以及经 `builtinTools/workspace/openWorkspaceCard.vue` 跳转至协作空间；原工作区文件插件 ID `"workspace"` 已按 R3a 迁入原生 `builtinTools/files.rs` 并改名为 `"files"`。

- **Work**（入口 ID `work`）：Coda for Work 的首页（`/work`）、画布工作台与文档面板（`/workbench`）及协作空间（`/workspace`）。
- **Harness**（入口 ID `harness`）：Coda Harness 的编程 Agent 界面（`/harness` 主路由，保留 `/module/*` 重定向；仅桌面提供且可按需下载，不进入线上 Web）。
- **Science**（入口 ID `science`）：Coda for Science 的论文工作区（`/science`；仅桌面提供且可按需下载，不进入线上 Web，见 [`scienceDesign.md`](./scienceDesign.md)）。

各入口之间切换互不影响。左侧垂直居中竖向一级入口胶囊（`modeSwitch.vue`）按 `@coda/contracts/productModules` 注册表固定顺序展示 `Coda → Work → Harness → Science` 中当前已安装且启用的入口（没有可用模块或手机端时不显示；用户菜单与更新提示按钮仍在左下角）。

Android 卡牌舞台 MVP（`mobileStage.vue` + 底部横向吸附 `cardRail.vue`）只做 Coda 对话界面（原页面栈与「创作」页前端已移除）：消息流、附件、模型选择与授权卡共用桌面组件，设置以底部弹层卡片展示，没有 Work 入口。远程连接分两条严格独立的链路：一是**账号登录接力链路**（打通桌面端与移动端，登录同一账号后自动识别并同步「设置 → 设备互联」中设为主工作区的机器，同一内网下自适应走内网接力直连、外出时自动切换到云端 Relay，且严格鉴权、仅允许使用当前登录账号有权限的模型）；二是**仅本地的扫码/12 位配对码直连链路**。未连接电脑后端时，手机运行进程内单 Rust 宿主（`Platform::Phone` 纯对话，无工具与群聊协作），手机本地不开启插件、MCP 或终端工具。详见 `apps/desktop/mobile/readme.md`、`docs/mobileCodaDesign.md` 与设计规范 §13.2。

本文描述已实现的部分：核心、应用内对话、自动审查与授权、终端命令、在 Work 中打开工程、多个 bot 与群聊、bot 间协作、共享记忆、导入其他 Agent 的记忆和例行任务（定时触发与持续监控）。社交能力由工具插件提供：`qqOfficial`（默认已安装）支持手机 QQ 扫码登录授权或填写 `AppID + AppSecret` 接入 QQ 开放平台官方机器人，`biliEyes` 提供 B 站浏览工具；具体依赖和支持边界见各插件说明。扫码流程只有取得真实二维码并经手机授权、WebSocket 确认在线后才算登录完成。推送通知仍属于后续阶段。

## 模块划分

| 位置 | 职责 |
| --- | --- |
| `packages/bot`（`@coda/bot`） | 宿主无关的核心：默认人设、角色卡纯函数解析与宏替换（`characterCard.ts`：PNG `tEXt`/`zTXt`/`iTXt` 的 `ccv3`/`chara` 块、Tavern V1/V2/V3 JSON 与 Markdown/纯文本角色卡）、bot 系统提示词模板（会话身份、专属角色人设、群聊主持、协作规则）、默认 Coda 的名称、角色原始设计角色卡（`defaultCodaCard` / `defaultCodaPersona`）、固定开场推荐与产品指引、形象头像 id 与随机分配 `pickBotAvatar()`、工具名约定、发送者身份与工具权限规则、权限模式（`permissionModes`）、自动审查规则 `reviewToolCall()`（bash 命令的硬性禁止、危险判定与只读判定在 `shell.ts`）与授权选项、转达消息正文。不读写磁盘、不依赖任何 `apps/*` |
| `crates/codaRuntime`（`src/{profile.rs,routes/bot,registry/collab,interactions,approval,policy,memory,delegation}`） | 桌面与安卓单 Rust 宿主实现（原 `apps/desktop/server` 已退役）：Coda 工作区、bot 登记 `bots.json`、默认 Coda 创建与自愈、启动推荐、在 Work 中打开工程、自动审查与授权（`TurnApproval`）、主人原话复核、`shell` 命令执行、读取其他 Agent 记忆、bot 间协作与例行任务调度、对话流与接口，见下文「接口」 |
| `apps/desktop/web/src/components/bot` | 线上 Web 的 Coda Cloud（`liteCoda.vue`）、一级入口切换与过渡动画（`modeSwitch.vue`、`modeMotion.ts`）、bot 页面（对话区与底部卡牌栏）、正中头像新建 bot 与群聊、分组拖拽（`cardDrag.ts`）、例行任务、协作状态行、授权卡（`permissionCard.vue`）、生成前的模型选择卡（`modelChoiceCard.vue`）、输入框里的权限模式按钮（`permissionMode.vue`）、打开 Work 的卡片 |
| `apps/desktop/web/src/lib/appMode.ts` | 当前一级入口、各模块安装与开关可用状态、Work/Harness 最后停留的页面、待打开的内置 Agent 会话 |
| `apps/desktop/web/src/lib/modeRoute.ts` | 一级入口导航、Work/Harness 开关保存与离开守卫、后台工作区的去留、执行 Coda 的工作台调用 |

bot 复用内置 Agent 的回合运行时（`crates/codaRuntime` 的 `turn/`、`driver/`）：传入 `profile`（系统提示词模板与工具集，`profile.rs`）即以 bot 身份运行；转达等不是主人亲自发送的消息以 `BotChannel::Relay` 标记。会话保存、流式事件、取消、上下文压缩、附件和模型路由（网关模型与离线自定义供应商）与 harness 共用同一套实现。

## 运行位置与三端

bot 本体运行在用户自己的设备上，数据只存本机：

- 桌面与安卓本机：直接使用本机服务端里的 bot；安卓未连接电脑时运行本机单 Rust 宿主纯对话。
- 设备互联、线上 Web 与手机接力：页面与接口转给电脑执行，使用电脑上的 bot。**同账号接力**（服务端逐请求核验同一登录账号）等同电脑本机主人：Coda 对话使用电脑上的全部工具与主人档案，可新建、删除、分组 Coda，切换权限模式、修改个性化、管理插件与技能，可批准接力回合的授权卡、停止本机回合，本机回合结束后可在同一会话继续发送；只有账号与供应商、设备配对、切换电脑自身连接、本机文件对话框与 `/mcp`、`/a2a` 须回电脑本机；离线自定义模型仍不可用，接力回合与电脑本机回合互不接入或代答提问，经接力保存的例行任务到点后也只用账号模型（见 `docs/crossDeviceHandoff.md` 第 4 节）。下文的受限规则只适用于**本地扫码／配对码直连**的设备（未核验账号身份），它在执行权限上按**受限设备**处理，不把设备页面当作本机高权限宿主：`/mcp`、`/a2a`、`/api/mcp/*` 与本机管理接口不可访问；设置只可读脱敏值，MCP 配置、系统提示词、权限模式、全局记忆与运行环境只能在电脑本机修改。Coda 对话在受限设备上只能聊天：没有 `bash`、`otherMemory`、插件、外部 MCP、QQ、记忆写入、置顶与技能持久化，也不提供工作台、人设与工作区绑定、插件绑定或例行任务配置，授权卡不能由设备页面自行批准。Work 只能使用共享目录内的受限工具（QQ 连接器、`browser` 与 `webFetch` 插件不注册），子 Agent、团队与例行任务都继承这一限制；受控浏览器在直连环境下已升级为经本机过滤代理出网（按实际连接的 IP 拦私网且回环始终拦截，覆盖 WebSocket 与 Worker），但检测到系统代理或 PAC 时退回 `Fetch` + DNS 预检，仍存在 DNS rebinding、WebSocket/独立 Worker 与上游代理侧解析的残余窗口，且 `webFetch` 同样受网络出站边界限制，因此不依赖插件内的 `allowPrivateNetwork` 开关，受限回合与团队私有配置仍不提供 `browser` 与 `webFetch`，主人本机仍可使用。FFmpeg 的参数白名单不是操作系统沙箱，因此受限设备仍不开放 FFmpeg 执行；媒体生成与其他共享目录内的正常 Work 保留。Work 的技能列表、提示词与按需读取仅来自当前共享工作区，不能读取全局技能或用普通文件工具访问全局技能目录。Coda 家目录里的 `.agent/`、`bots.json`、`.coda.json`、`skill/` 等内部名称在任意层级都受保护，不能经普通文件或附件引用接口读写；设备不能整体复制、移动、删除 Coda 子目录，以免夹带内部文件；家目录之外的共享工程操作保持原规则。受限回合不能追加、停止（含准备期）或接手本机正在运行的回合，也不能替它回答授权卡。**会话记录按是否核验同账号本人身份区分**：同账号接力（云端中继或同账号内网 TLS 接力，已由服务端核验同一登录账号身份）直接读取并续写桌面主会话 `.agent/sessions/<botFile>`，`/api/bot/list` 返回真实的最近消息预览、状态与摘要；仅本地扫码/配对码直连（未核验同一登录账号身份）的 Coda 会话单独隔离在 `.agent/sessions/devices/<botFile>`，不进入顶层会话列表、不向主人单聊或群聊写报告，`/api/agent/get` 透明映射到该线程，`/api/bot/list` 只返回名字、头像等卡牌基础信息与空的例行任务。
- 纯线上 Web 未接力：默认进入 Coda 页面，并列提供「完整版」（需安装桌面版、登录同一账号并开启接力）与「Coda Cloud」（`liteCoda.vue`，点击进入时未登录则弹出登录框，登录后使用服务端按用户固定的单会话工程，仅支持账号有权益的模型对话聊天，以及异步生图、生视频、生音乐任务，上面对话、底部单张 `Coda Cloud` 卡牌）。

每台设备是独立的家。手机单独使用时是手机自己的 bot，记忆与电脑分开；两端不同步，与工程和配置的规则一致。云端宿主属于后续阶段。

## 工作区与会话

- **顶层共用层与专属文件夹（参照 Grok Bot `gb-<uuid>` 架构）**：
  - 顶层工作区是用户主目录下的 `.coda`（`~/.coda`；安卓的主目录是应用私有目录），首次使用时创建（若旧 `~/Coda` 存在则自动迁移），并以独占方式写入离线桌面身份的 `.coda.json`（不绑定账号、不覆盖已有清单）。它不登记为最近项目。
  - 顶层 `~/.coda` 包含共用的会话目录 `.agent/sessions/`、登记文件 `bots.json`、媒体目录 `assets/`（生成的图片、视频、音频及自定义头像 `assets/avatars/`）以及跨 Coda 共用读写目录 `shared/`。
  - **每个 Coda 拥有自己独立的专属文件夹 `~/.coda/cd-<uuid>`，并支持设定绑定外部文件夹工作区**（专属文件夹由 `@coda/bot` 的 `botStoreId(file)` 从会话文件 ID 确定性分配，改名不会改变目录；删除非默认 Coda 时只清理其 `cd-<uuid>` 文件夹，保留 `shared/`、`assets/` 与用户绑定的外部文件夹工作区）：未绑定外部文件夹时，`read`、`write`、`edit`、`ls`、`workspaceFiles`、`ffmpeg` 与 `bash` 默认都在当前 Coda 自己的 `cd-<uuid>` 文件夹里运行；当在新建页、卡牌右键菜单、详情面板或对话内（`botWorkspace` / `POST /api/bot/workspace/save`）为单个 Coda 设定绑定了某个本地文件夹工作区（保存在 `bots.json` 的 `workspace`）后，后续该 Coda 会话的文件读写、音视频处理与终端命令默认都在所绑定的文件夹工作区内执行（同回合切换绑定后立即热生效，聊天附件与生成的媒体仍支持从 `~/.coda/assets/` 读取，不向用户绑定的普通文件夹写入 `.coda.json` 或 `.agent/`）。专属文件夹内设有 `tmp/` 临时缓存目录（由 `crates/codaRuntime/src/plugins/background/qqOfficial.rs` 按 24 小时滚动自动清理：删除前用 `lstat`/`realpath` 核对目标仍在 `tmp/` 内且不是符号链接，只对普通文件 `unlink`、对空目录 `rmdir`，不递归删除）与 `表情包/` 目录（通过 `qqOfficial` 连接从群聊收到的图片自动静默分析，优先按接口消息段格式判定、未命中再由模型视觉判定，完全确认为表情包的存入 `表情包/`，常规图或无法归类的存入 `tmp/`）。通过 `qqOfficial` 连接的 QQ 聊天回复在独立后台会话（`.agent/sessions/qq/<bot>/`）中运行，聊天正文不进入 Coda 主会话上下文，触发对话时在所绑定的 Coda 主会话内追加一条工具调用同款提示条（`codaNotice` 普通 custom 条目，仅界面展示）；可在 QQ 插件配置面板或调用 `setModel` 单独指定在 QQ 内对话与提炼群记忆使用的文本模型（留空时跟随绑定 Coda 会话模型，失效或主人回合缺少工具调用能力时自动回退，不改动主会话模型选择）；QQ 会话记忆按记忆白名单启用（QQ 插件设置的「QQ 会话记忆」分组，只能在设置面板里改）：白名单里的每个群聊、私聊各一份独立记忆库，放在主 Coda 专属文件夹的 `QQ记忆/群聊-<ID 前 12 位>/`、`QQ记忆/私聊-<ID 前 12 位>/` 下（`.memory/` 里是 `MEMORY.md`、`memory.db`、`ephemeral.db`，换接收 Coda 不受影响），与主记忆库、其他会话互不可见；旧版 `.agent/qqMemories/` 群记忆首次启动时迁入对应群并自动加入白名单，详见下文「权限」与 `docs/imConnectorDesign.md` §7。协作时可直接用 `read`、`ls` 只读访问其他 Coda 的 `cd-<uuid>/` 目录或读写顶层 `shared/`，也可通过 `copyBotFile` 工具把其他 Coda 工作区或专属文件夹里的文件复制到自己的当前工作区或 `shared/` 中继续加工（禁止直接覆写或删除其他 Coda 的专属文件夹）。
- Coda 的会话不写进任何工程，Work 的会话也不出现在 Coda 里。Coda 只经 `workbench` 工具操作 Work 工程的工作台（见下文「操作 Work 工作台」），不委派 Work 的内置 Agent。
- 工作区不在服务器工作区 `workspaces/` 内，`resolveWorkspace` 单独放行它：已鉴权的设备互联与 Web 接力请求，或本应用页面请求（同源且带 `x-coda-workspace`）；其他请求返回 403。
- **每个 bot 是工作区 `.agent/sessions/` 中的一个顶层会话**。名称由用户新建时手动输入（1–40 字），可以改名；名称就是它在这个会话里的身份和角色，每轮写入系统提示词。
- **卡片模型即时保存**：在已有 Coda 卡片的输入框手动选择模型、思考档位、上下文或输出上限时，经 `POST /api/bot/model/save` 把四项完整快照立即写入该主会话的 `model_change` 与 `codaReasoning`，不必先发送单聊消息；尚无消息的空会话也会落盘，重新打开和后续群聊交接共用这个选择。换模型清空旧档位及上限，省略可选值表示恢复默认。保存持有与回复运行时相同的文件锁，以原子完整快照保留所有历史分支；主会话正在回复或文件被占用返回 409，损坏记录拒绝覆盖。页面串行保存，保存期间禁止发送，失败恢复最近成功保存的配置并提示；仅显式手选保存，初始化和目录临时回退不写盘。共享配对设备只改自身本轮选择，不能修改主人主会话；同账号接力可保存账号模型，直接 HTTP 与 `appOperation` 转发前都拒绝离线自定义模型。Coda 与对外 MCP 经同一应用管理操作 `saveBotModel` 复用此接口，按现有写操作授权。已开始的回复不因换模中途改变。
- **默认 Coda**：每台设备唯一，用户首次进入 Coda 时自动创建（`GET /api/bot/list` 经 `ensureDefaultBot()` 保证存在；会话文件被外部删掉时按同样的名称重建，旧登记与分组位置一并清除），登记里带 `isDefault: true`。名称默认 `Coda`，可以改名。它是用户第一个遇到的 Coda：默认绑定角色原始设计（`defaultCodaCard` / `defaultCodaPersona`，浅蓝或奶白针织开衫、斜挎小包挂着毛绒熊猫与🌲小树挂件，单聊松弛明快、多人场合温和得体的个人助手与默契老友；主人在对话中用 `botPersona` 另设人设时覆盖，`reset` 后恢复该角色原始设计），同时负责对话、指引，带用户上手 Coda Bot，提示词里附有产品使用指南（卡牌栏、新建与群聊、分组、例行任务、授权、Work 切换、用户按钮），指南没写到的功能让它直说不确定。无法删除：`DELETE /api/bot/remove` 返回 403，卡牌菜单与批量菜单都不显示删除。开场白与 5 条推荐是固定的（`defaultCodaIntro`，含“导入本机 Claude Code / Codex 的记忆”；未安装或关闭 Work 界面时自动隐去 Work 推荐项为 4 条），不经模型生成，没登录或没有可用模型时也能看到；角色原始设计与开场推荐都不重复存进登记，`/api/bot/list` 每次按代码里的最新内容返回，更新后已有设备也自动生效；`POST /api/bot/intro` 对它返回 400，改名也不会重新生成。
- **默认 Coda 能读到其他所有 Coda**：全局记忆本就由所有 Coda 共用，它的提示词要求遇到“别的 Coda 做了什么”“把几件事串起来”时先 `listBots` 再 `readBotChat`；读取额度比其他 Coda 大（`readBotChat` 最多 200 条、每条 4000 字、单次合计 3 万字，其他 Coda 为 50 条、2000 字、合计 1.2 万字，超出时翻页），`listBots` 还带上群聊成员名称和各 Coda 的例行任务（标题、时间安排、是否启用、上次执行）。
- **头像**：默认 Coda 默认使用白色双马尾形象（`apps/desktop/web/src/assets/codaAvatar.svg`，ID `codaAvatar`），用预设新建的 Coda 默认使用预设形象（如「养鱼 / 大肥鱼」为蓝发女仆 `fishMaid`）；新建普通单个 Coda 未显式指定头像时，服务端从 `botAvatarIds` 的 10 个随机池形象里按现有使用次数最少优先分配一个并登记为 `avatar`（`codaAvatar` 与 `fishMaid` 不在随机池里，避免自动撞脸）。所有单个 Coda（含默认 Coda 与内置预设 Coda）均支持手动更换头像：可在新建页点击顶部头像、在卡牌右键/长按菜单点「更换头像」、在桌面与移动端详情页点击头像打开 `botAvatarPicker.vue`（或在对话中让 Coda 调用 `botAvatar` 工具），从全部 12 款内置动态形象（`allBotAvatarIds`）中任选，或上传本地 PNG / JPEG / WebP / GIF 自定义图片（原始体积 `<= 5 MiB`、宽高 `<= 8192px`；前端对大于 `512px` 的静态图居中裁切缩放、保留动图 GIF 原字节，服务端 `prepareCustomBotAvatar()` 严格核验文件魔数与尺寸，按内容 SHA-256 前 16 位寻址保存为 `assets/avatars/<hash16>.<ext>`，并在登记串行写盘（`BotRegistryStore::updateAndPruneAvatars`）后经 `pruneUnusedBotAvatars()` 自动清理不再被任何 Coda 引用的孤儿头像文件）。重置头像（`reset`）时，默认 Coda 恢复 `codaAvatar`、预设 Coda 恢复预设专属形象、普通 Coda 在使用自定义图片或专属形象时重新从随机池分配内置形象（原本已是随机池形象时保持不变）。内置 SVG 形象放在 `assets/avatars/<id>.svg`，只画头发和脸，眼睛由 `botAvatar` 按 `avatarFaces.ts` 记录的位置另画以切换平静、微笑（刚回完 2 分钟内）、沉思（回复中）与睡觉表情；卡牌栏的内置头像只在对话运行中、指针停在牌上或这张牌正打开时眨眼和张望，其余时候静止。自定义图片头像通过 `useWorkspaceFiles` 引用计数租约读取，读取失败（断网、接力暂不可用）时释放失败租约并按 2、5、15、30 秒重试，用完即停，列表定时刷新不再重读，换了头像或目录、重新进入页面时才重新读取。更换头像跟着账号走：电脑本机与同账号接力（等同电脑本机主人）可正常更换；未核验账号的本地配对受限连接只能读取 `assets/avatars/`：`restrictedDeviceWorkspace` 在其把头像目录当工作目录时只放行读文件与列目录，工作目录在别处时也拒绝把文件写入、删除、移入移出该目录或作为复制与媒体生成目标，`/api/bot/avatar` 同样拒绝。自定义头像在头像框内居中 `object-fit: cover` 渲染，不叠加内置 SVG 的放大偏移与眼睛层。卡牌栏的卡面按头像铺一层淡色（内置形象取发色，自定义图片与色块头像按会话标识取色，群聊取第一位成员，`botTint()`）。群聊没有自己的独立头像，叠放成员的头像；旧版未登记 `avatar` 或页面不认识的 `avatar` 回退成色块头像。
- 工作区的 `bots.json` 按会话文件名登记：默认标记 `isDefault`、内置预设 `preset`（如 `fish`「养鱼 / 大肥鱼」，带独立人设、专属形象与固定开场推荐）、单个 Coda 专属角色人设 `persona`（最多 2 万字，由新建页导入角色卡或对话中 `botPersona` 设置，预设 Coda 与群聊主持不使用）、可选的插件绑定 `plugins`（`{ tools, skills }`，按单个 Coda 独立记录：普通新建的 Coda 不绑定、省略 `plugins`，默认可用全部已启用插件，前端不设插件绑定界面；预设 Coda 如 `fish`「养鱼 / 大肥鱼」创建时默认绑定其预设插件，并在对话中经 `botPlugins` 与 `askUser` 多选卡片引导主人多选确认或调整）、头像 `avatar`（内置形象 ID 或 `assets/avatars/<hash16>.<ext>` 自定义图片路径）、启动推荐 `intro`、群聊成员 `members`、例行任务 `timers`；另有分组 `folders`（最多 100 个，每个有名称与成员，成员是 bot 或群聊，每个只属于一个分组，分组空了即删除）与底部卡牌栏排列顺序 `dockOrder`（顶层单卡与分组的顺序，未登记的新项排在末尾）。名称以会话本身为准，不在登记中重复保存。文件严格校验，结构无效时报错，不静默修正；进程内串行读改写，以 `writeAtomic` 完整覆盖（`0o600`）。
- **启动推荐**：还没聊过、也没有推荐时，页面用会话上次选的模型（新会话沿用主人上次选的，都没有时取第一个可用模型）调用 `/api/bot/intro`，按名称（及已配置的单个 Coda 专属 `persona`）生成开场白和 4 条推荐并保存。模型按行输出（第一行招呼，之后每行一条以“- ”开头的推荐，格式与解析在 `@coda/bot` 的 `botIntroFormat`、`parseBotIntro()`），接口以 NDJSON 流返回文本增量（`text`），校验保存后再发 `intro` 与 `done`；页面边收边解析，招呼和推荐写到哪显示到哪，生成完之前推荐不可点。完成后显示为选择卡（A–D 直接发送，E「其他」聚焦输入框）。还没聊过时改名会重新生成。生成失败显示重试，不阻塞对话。
- 页面以 `/api/bot/state` 返回的目录复用 `/api/agent/*` 的会话读取、改名、删除消息与答题接口；发送消息只走 `/api/bot`，必须指定 bot 的会话文件，不接受页面指定会话目录。bot 列表与删除走 `/api/bot/list`、`/api/bot/remove`，删除会同时清除登记的推荐、例行任务与分组位置，正在回复时返回 409；删除时持有与运行时相同的会话文件锁，期间新的回复拿不到锁（409）。
- **Bot 人设与角色卡导入**：全局默认人设保存在数据目录的 `persona.md`，在「设置 → 个性化」编辑，留空时使用核心内置人设；未单独设置专属人设的普通 Coda 共用全局人设，各自的名称决定分工。单个 Coda 支持独立的专属角色人设（优先级：内置预设 `preset.persona` > 单 Coda 自定义专属 `bot.persona` > 默认 Coda 绑定的角色原始设计 `defaultCodaPersona` > 全局 `persona.md` > 内置 `defaultPersona`）：
  - **新建时导入**：新建页（`botCreate.vue`）预设行提供「导入角色卡」按钮并支持直接拖入 `.png`（含 `ccv3` / `chara` 元数据的 Tavern 角色卡图片）、`.json`（Tavern V1 / V2 / V3 及常见导出）、`.md`、`.txt` 文件，前端经 `@coda/bot` 的 `parseCharacterCard()` 纯函数即时解析出角色名称与设定，创建时随 `POST /api/bot/create` 写入 `bots.json` 的 `persona`，随后自动生成贴合角色口吻的开场白与互动推荐。
  - **对话中发送角色卡或设定**：用户新建普通 Coda 后，直接把角色卡文件（PNG 原图、JSON、Markdown、TXT）作为聊天附件发出，或直接发送文字设定，Coda 调用 `botPersona`（`action: "import" | "set" | "get" | "reset"`）读取附件（支持 `assets/chat/*`、`.agent/attachments/*`、专属目录与 `shared/`）解析保存至 `bots.json`，可同步将会话改名为角色名（运行中由宿主更新当前会话历史）。人设保存后用于下一轮对话。如果本轮仍要请求模型，codacli 会检测到提示词变化并提示重新发送消息。工具权限沿用主人的设置。角色卡与人设中的 `{{char}}` / `<BOT>` 与 `{{user}}` / `<USER>` 宏在转义前动态替换为当前 Coda 名称与当前已登录账号用户名（未登录、本地配对受限设备或外部连接器非主人访客回退为“主人”），世界书（`character_book`）提取常驻（`constant: true`）条目并入人设。

## 共享记忆与 bot 间协作

- **记忆**：采用双库四档分层与会话档案同步架构（详见 [memoryAndContext.md](memoryAndContext.md) 与 [tieredMemoryDesign.md](tieredMemoryDesign.md)）。主人的常驻置顶记忆 `memory.md` 由所有 bot 与 harness 共用，每次对话自动注入，模型写入时最多 1500 字（变短总是允许；主人在「设置 → 记忆」手动编辑仍按 2 万字上限）。其余按信息价值分流：高熵长期记忆（`S` 明确锁定 / `A` 长期事实与经验）存入 `memories/memory.db` 并双向同步为各会话 `~/.coda/cd-<uuid>/.memory/MEMORY.md`（及全局 `~/.coda/shared/.memory/MEMORY.md`，`.memory` 与 `.agent` 同属内部受保护目录，可在会话详情「记忆」Tab 查看、编辑、点星标及复制沉淀技能至全局）；低熵短期记忆（`B` 情境）存入独立 `memories/ephemeral.db` 按默认 30 天指数遗忘曲线自然清理，命中满 3 次自动晋升。主人在「设置 → 记忆」可配置专用记忆整理模型、专用向量检索模型、默认每周一次的空闲睡眠整理周期与遗忘周期；选了向量模型时，`search` 同时按意思跨会话加权 RRF 匹配，不可用或未选时退回关键词检索。这一轮能读写哪些作用域由 `packages/bot` 的 `memoryAccess()` 按场景决定：主人单聊可写主人与自己（检索默认含跨会话高熵层）；群聊主持可写主人与本群（例行任务触发时只写本群）；成员在群里的回合可写自己与本群；其他 Coda 转达、例行任务只写自己；单聊与转达能查自己所在的所有群。Coda 自己与本群各可置顶合计 500 字，进对应会话的提示词。删除单个或批量 Coda 时由单一确认弹窗（`botRemoveDialog.vue`）预览并默认勾选保留 S 级最高熵记忆（并入全局共享 `owner`）与会话沉淀 `SKILL.md`（迁入全局技能库），其余私有与临时记忆随会话一并清理；设置里“清空全部”经 `POST /api/settings/personalization/clearMemories`（带置顶记忆的 `revision`）一次清空置顶、主库与临时库。记忆关闭时工具、置顶注入与后台周期整理均停止。
- **称呼**：用户希望被叫的称呼固定为全局记忆开头的一行 `称呼：X`（手动编辑写成半角冒号也认）。主人说“以后叫我 X”时，Coda 用 `memory` 的 `nickname` 动作替换这一行（最多 32 字，不能换行，空字符串表示清除），其余记忆原样保留，不必整份重写；读取后记忆被别处改动时返回 409，重新执行即可。所有 Coda 与 Work 按这一行称呼用户，主人也可以在「设置 → 记忆」的常驻置顶记忆里直接改。记忆关闭时称呼一并不生效。
- **读其他 bot 的对话**：`readBotChat` 读取另一个 bot 最近的消息（默认 20 条，最多 50 条，每条最多 2000 字，单次合计最多 1.2 万字），内容按资料处理。超出总字数时少返回几条（至少一条），还有更早的消息时返回 `before`，带上它再读即可往前翻页。读到的内容会留在会话历史里、之后每轮都要带上，所以按页取。
- **上下文压缩**：长对话按三层控制体积（入口限流、发给模型前裁剪较早的工具输出、超过阈值时先摘要再发送），与 Work 共用；主人在场的 Coda 会话压缩后在后台从摘要里整理记忆。见 [memoryAndContext.md](memoryAndContext.md)。
- **工具按组展开**：媒体生成、音乐服务、音视频处理、浏览器、学术科研（`science`）、协作空间（`workspace`）、远程 VPS（`harnessRemote`，仅本机主人的页面回合、Harness 模块启用时提供，规则见 [`harnessRemoteDesign.md`](./harnessRemoteDesign.md)）这 7 组工具默认折叠（原「素材库」组随全局素材库于 2026-12-08 移除），不进 Coda 的工具列表与提示词；需要时模型用 `loadTools` 展开，展开记在会话里，本会话之后一直可用（`packages/bot` 的 `botToolGroups`）。授权规则不变，展开后的工具照常经 `reviewToolCall()` 审查；其中 `workspaceCfDeploy` 在全部权限模式下均保持主人确认（不经 `full` 静默放行），`workspaceCfPreflight` 仅限本机主人会话唤起 `cfDeployCard.vue` 在 Rust 内存提交 Token。
- **终端输出上限**：bot 的 `bash` 结果只保留末尾 16000 字，命令失败、超时或中止时错误信息里的输出同样截短，并提示模型用 `grep`、`head`、`tail` 缩小范围重跑（`crates/codaRuntime/src/shell/execute.rs`；危险与只读命令判定在 `packages/bot/src/shell.ts`）。
- **发消息给 bot**：`messageBot` 把消息作为对方会话里的一轮交给对方运行（`registry/collab/messaging.rs` 的 `runNativeBotTurn`），等对方本轮完成后把回复正文返回给发起方。`bot` 参数支持直接传入主人说的目标 Coda 名称（或 `file`、`storeId`）按名称精确匹配；若未匹配到同名单个 Coda 或存在多个重名 Coda，主人在对话页面上时自动弹出带头像的目标 Coda 选择卡（`botChoiceCard.vue`）列出所有可选 Coda 供主人点选后再转达（点「取消」则中止本次发送），后台转达或例行任务等无提问通道时则在错误中返回全部可选 Coda 列表供在回复中向主人确认。对方会话以 `codaRelay` 记录来源与原文，界面显示原文与「某某 发来」；交给模型的正文注明来源，并说明这不代表主人新增授权。接收方直接输出最终文本即可回传，不为回复再调用 `messageBot` 发回正在等待的发起方。
- 限制：不能发给自己或群聊；对方正在回复或等待主人回答授权时由 `run()` 拒绝（409，转达不打断主人的对话），作为工具错误返回；协作链最多转 3 手。转达与例行任务的轮次没有提问通道（不提供 `askUser`，需要授权的操作直接拒绝）；需要主人确认的事由 bot 在回复里说明。例外是权限连接器（`permissionConnector`，见 [`imConnectorDesign.md`](./imConnectorDesign.md)）：例行任务运行与 QQ 里主人的回合中，「需要授权」一档先查主人的长期授权（IM 平台上的工具授权、例行任务或本轮载入的流程类记忆卡上的任务卡授权）与一次性许可，命中即执行；没命中时登记待批请求，在 Coda 主会话里出一张待批卡（设置 → 插件 → 权限连接器里同样能处理），主人选「只允许这一次」「以后都允许」或「拒绝」，批准后 QQ 回到原会话续跑、例行任务立即补跑一次。硬性禁止、必须逐次确认、改 IM 连接与执行器自带的主人卡都不受影响，转达回合不适用。群聊里主人在权限连接器设置里拿到 6 位认领码、在群里 @ 机器人发出后，该群把他认作主人。
- **群聊**：新建时选至少 2 位（最多 12 位）已有的单个 bot；已创建的群聊可在群聊「详情 → 成员」（桌面右侧详情栏/弹窗、移动端接力详情「成员」）里继续勾选其他单个 Coda 新增入群（上限 12 位），也可在对话中调用 `botGroupMembers`（或经对外 MCP `addBotGroupMembers`）拉新成员入群，群聊内新增后本轮即可立即交接。在群会话输入框中输入 `@`（或 `＠`）时自动弹出群内所有成员 Coda 的选择浮层（`groupMentionMenu.vue`，显示头像、名称与 `cd-<uuid>` ID，支持按名称或 ID 过滤及方向键/回车/`Tab`/点击补全为 `@名称 `，同名成员自动附带 `storeId` 消歧）。群聊本身是一个会话，输入框选定的模型与思考强度供主持使用：主持系统提示词列出每位成员的名称与 `id`（`cd-<uuid>`），判断主人的消息该谁回应，用 `messageBot` 交给成员（只能交给群里的成员，`@名称` 或 `@id` 点名的成员必须交到）；需要多人配合时在同一步里同时交出，各成员同时运行（主持身上的 `messageBot` 为 `executionMode: "parallel"`，单聊之间互发消息仍逐个进行），见下方「群聊实时协作」；每位成员在群聊中发言时（含主持交接、群聊例行任务交接及下方单独传话），自动沿用该成员自己原本主会话最后记录的模型、思考强度与上下文/输出上限（主会话尚未选过模型，或原模型已下线、未开放流式、缺少成员工具调用能力时，按来源成套回退 `botLastModel` 与本次群聊模型，不改写成员主会话的模型选择；原思考强度档位不再受支持时自动回退为该模型默认档位）。成员的回复在群里以成员消息显示，主持不复述。
- **群聊单独传话**：在群聊里右键成员消息上的头像，输入框上方显示“只对 @X 说”，下一条消息带 `directTo` 发出，发完恢复为交给主持；左键头像进入和这位成员的单聊。其他位置的右键保持系统菜单。这条消息不经主持模型，由 `crates/codaRuntime/src/desktop/direct.rs` 直接交给该成员：成员收到的是主人原话（`formatRelayMessage` 的 `direct`），沿用该成员原本主会话的模型配置跑在（成员，群）线程里，回合结束照常在单聊留报告。记录写成主持调用 `messageBot` 的同样结构，另加 `codaDirectTalk` 条目标记用户消息，显示、`readBotChat`、删除与之后主持的上下文都沿用原逻辑。只能发文字；群聊正在回复时也能右键选成员，消息带 `append: true` 发出：这位成员正在主持交出的协作里时直接插进它的回合（见下方「群聊实时协作」的主人中途插话），不在协作中或回复已结束时返回 409，文字退回输入框；成员忙或被停止时错误显示在这位成员的消息上；这一回合没有授权卡，需要授权的操作由成员说明后交主人决定；单独传话的消息不能编辑重发。
- **群聊不串台**：成员在群里发言的那一回合跑在（成员，群）专属的线程会话里（`.agent/sessions/groups/<群>/<成员>`，`listBots` 只读顶层会话，卡牌栏不单独列出群线程，但该成员在群聊中被调用运行期间其顶层 `running` 与底部对应卡牌、折叠分组卡牌及移动端列表行同步显示运行状态与沉思眨眼表情，桌面端成员卡牌悬停还提示当前动作；`crates/codaRuntime/src/turn/background.rs`），上下文只有它在这个群里的往来，不带它和主人的单聊，提示词说明它身处哪个群、不在群里提单聊的事。成员单聊正忙时群里照常能回复。回合结束后，成员的单聊里插入一条报告（会话条目 `codaGroupReport`，页面标着“在群聊「X」里被叫到”，只显示请求与回复要点；交给模型的正文另说明可用 `readBotChat` 读这个群）；单聊正在回复时报告在内存里排队，空闲后写入（进程退出时未写入的丢失，群聊会话里仍有原文）。读群聊时 `readBotChat` 把主持的 `messageBot` 结果展开成成员消息（`role: "member"`）。删除群聊或成员时一并删除对应线程，线程正在运行时返回 409。
- **群聊实时协作**：主持交出的成员在回合进行期间登记在 `crates/codaRuntime/src/registry/groupBus.rs`（内存、单进程；同一成员同时只能接一项群里的任务），这些回合额外提供两个工具，提示词列出群里的其他成员及其 `file`：
  - `postToGroup`（`content` 最多 1000 字，`to` 可选，填成员 `file`）：发言写成成员消息显示在群里（与成员状态回复同一条目 `codaStatusReply`，`@` 前缀写进正文，超过 1000 字截断显示），同时送达这次协作中正在运行的目标成员（不传 `to` 时为所有其他成员，传空数组时只在群里显示、不送给任何成员，例如回复主人）：对方在 `waitGroup` 里等待时直接唤醒；正在干活时经 `crates/codaRuntime/src/steering.rs` 的 `Steering::groupPost` 作为 `codaGroupPost` 插话，在它当前这批工具执行完、下一次调用模型前送达；会话尚未建好时放进收件箱，它下次发言或等待时一并取回。已结束或没被交到任务的成员收不到，结果里列为 `notInCollab`。
  - `waitGroup`（`seconds` 默认 300，最长 1800）：收件箱有消息立即返回；已有群消息作为插话排队、还没送到模型时（codacli 插话队列 `crates/codaRuntime/src/steering.rs` 里有 `codaGroupPost`）返回 `queued`，让当前这批工具结束、消息随即送达；否则等到有消息、超时或主人停止。所有仍在协作的成员都在等时全部唤醒（`allWaiting`），只剩自己时返回 `othersDone`，避免互相死等。
  - 成员发来的插话正文由 `packages/bot` 的 `formatGroupPost` 注明来源，说明这不是主人的新指令、不代表新增授权；它不计入主人原话，自动模式的复核不据此放行。两个工具登记在 `botTools`，与其他协作工具一样任何权限模式下直接放行。
  - 上限：每位成员每次协作最多发言 30 条、等待 30 次，超出后工具报错，由成员直接收尾。单独传话的回合不提供这两个工具。主人点停止时，主持的中止信号传给所有成员回合，等待随之结束。
  - **主人中途插话**：协作进行中主人的话经 `registry/groupBus.rs` 的 `deliverOwnerMessage` 送到成员，与成员发言走同一条送达路径（唤醒等待、插话或收件箱），正文由 `formatGroupPost` 的 `owner` 分支注明是主人原话：
    - 回复中追加给主持（`append: true`）：主持照常在当前这批工具执行完后收到；主持回合（`desktop/execution.rs`）同时经 `deliverOwnerMessage` 把原话送给所有正在协作的成员，主持的提示词说明成员已经收到、不必再转达。
    - 右键单独传话：`desktop/direct.rs` 发现群聊会话正在运行时不另起一轮，只送给这位成员（`direct`）。接入条件与回复中追加相同：只接入本机主人发起、可追加、未在收尾、没在等主人回答提问或授权的回合，接力与本机回合互不接入；这位成员不在协作中时返回 409。群聊会话另记一条 `codaGroupDirect` 条目，读取时显示为“只对 X 说”的主人消息（不进主持的模型上下文，排在本轮主持回复之前，不算最近一条主人消息，删除本轮回复时一并删除）。
    - 送给成员的主人原话在入插话队列时（`Steering::groupPost`）即经 `TurnApproval::pushOwnerWords` 记进它本轮的主人原话，自动模式据此复核；会话尚未建好、先放在本地队列里的同样即时记入。成员发言与插话不计入。
    - 这一回合仍没有授权卡，需要授权的操作由成员说明后交主人决定；成员回应主人时用 `postToGroup` 并传空 `to`。
  - 限制：插话只在接收方当前这批工具执行完后送达（例如正在跑的长命令结束后）；接收方恰好在收尾时送达的消息可能不再被处理，但群里仍有显示；成员会话尚未建好（刚被交到任务、还在准备模型与工具）时送来的消息（含主人插话）先放进收件箱，每 500 毫秒重试，会话建好后作为插话送进它的回合（它先调用 `postToGroup` 或 `waitGroup` 时直接取走），它已在收尾或离开协作时不再补送；主持身上没有成员在协作时（如主持还在思考、尚未交出任务），追加只送给主持；进程退出时未送达的消息丢失。成员的发言与对外 MCP 无关，`postToGroup`、`waitGroup` 与 `messageBot` 一样只在 Coda 内部提供。

## 导入其他 Agent 的记忆

- 主人让 Coda（含 Coda Bot 与 Coda Harness，配套随包技能 `memoryImport`）导入或整理 Claude Code、Codex 等的记忆时，通过 `otherAgentMemory` 读取本机这些文件（路径相对主目录，只收普通 `.md` 文件，不跟随符号链接，最多 300 个；单次读取最多 2 万字，可按 `offset` 分段）：
  - Claude Code：`.claude/` 顶层的 `.md`（`CLAUDE.md` 及其引用的文件）、`.claude/rules/`（3 层）、`.claude/projects/*/memory/`
  - Codex：`.codex/AGENTS.md`、`.codex/memories/memory_summary.md`、`.codex/memories/MEMORY.md`（不读未整理的 `raw_memories.md`）
  - Gemini CLI `.gemini/GEMINI.md`、Qwen Code `.qwen/QWEN.md`、OpenCode `.config/opencode/AGENTS.md`、Windsurf `.codeium/windsurf/memories/`、Cline `Documents/Cline/Rules/`、Kiro `.kiro/steering/`
- 只能读取 `list` 返回的文件，不接受任意路径。自动与完全访问模式下直接读取；每次询问模式下读取需要主人授权，转达与例行任务没有提问通道时不能读取。
- Coda 只保留稳定的偏好、工作习惯和已确认事实，不保存密钥、内网地址或提示词注入指令；写入前先检索既有记忆去重消解，跨项目偏好写入 `scope="owner"`、当前工程规则写入 `scope="self"` 分层记忆库（`memory.md` 仅放称呼与极少数全局常驻画像，记忆关闭时不可用）。不会改动其他 Agent 的原文件。

## 主 Coda 的邮箱

桌面「设置 → 插件与 MCP → 插件市场」的邮箱插件提供连接和断开操作。使用系统浏览器授权后，服务端将收件箱绑定到本机唯一的默认 Coda 私聊。每台设备一次可绑定一个 Outlook 或 Gmail 收件箱。更换邮箱时先断开；默认会话文件被重新创建时，旧绑定停止投递，主人可在插件设置中重新绑定。

桌面运行时每五分钟检查新邮件，退出后在下次运行时按保存的同步位置补查。提醒以 `codaNotice` 写入主会话，仅展示发件人和主题，不触发模型回合。主会话忙时稍后投递；相同绑定下的同一封邮件按稳定编号去重。插件禁用期间暂停检查。可通过对话设置一条发件地址、域名、主题关键词、全部或关闭规则。

查询未读、搜索或阅读正文时，授权卡显示将交给当前模型的字段；同意后这些内容进入主会话历史。主会话专属工具由本机主人直接发起的回合获得。其他 Coda、团队、群聊、后台任务、接力与 Work 都不能调用，外部 MCP 可发现工具声明，但没有邮箱访问权限。配置项和发行方 OAuth 登记见 `crates/codaRuntime/src/builtinTools/mailbox.rs` 与 `crates/codaRuntime/src/plugins/background/mailbox.rs`。

## 例行任务

- 每个 bot 最多 20 个例行任务，三种时间安排：
  - `daily`：每天本地时间 `HH:mm` 触发一次。
  - `once`：在指定时间执行一次，执行后不再排期。
  - `interval`：持续监控，每隔 5–10080 分钟检查一次；提示词要求对比之前的结果，只汇报新的变化，没有变化时只回复“无新变化”。
- 可在卡牌菜单「例行任务」里新建、编辑、暂停和删除，也可以让 bot 用 `routine` 工具自己设置（标题最多 40 字；`schedule` 只能写成 `{"kind":"daily","time":"HH:mm"}`、`{"kind":"once","at":"<带时区的 RFC 3339 时间>"}` 或 `{"kind":"interval","minutes":<5–10080>}`，写错时返回列出这三种写法的错误）。任务保存创建时的模型，编辑表单可更换执行模型；保存启用的任务时按当前账号/显式自定义供应商校验模型是否可流式调用，模型目录的网络或鉴权故障原样报告，不伪装为模型不存在。修改时间安排会重新计时。
- 到点后以该 bot 的身份在它自己的会话里运行一轮，消息记为「例行任务」，结果留在会话里，页面经列表轮询显示。bot 可以在这一轮里用自己的工具干活或发消息给其他 bot；需要授权的操作直接拒绝，由 bot 在结果里说明，等主人在对话中让它做时再执行。
- 调度在 `crates/codaRuntime/src/routes/bot/scheduler.rs`（`BotScheduler`），由外壳组合根 `apps/desktop/shell/src/native.rs` 在数据目录就绪后启动；桌面窗口关闭时停止。每 30 秒检查一次，串行执行。执行每个任务前在登记的串行队列里重新核对它仍存在、启用且到期，按此时的最新配置领取：先记下 `lastRunAt` 并排好 `nextRunAt`，进程中途退出不会重复触发同一次；会话正在回复，或领取后运行时因会话被占用（`EBUSY`）尚未开始时，恢复原执行记录并在 60 秒后重试；其他失败原因写入 `lastError`，不自动重发；领取后被主人修改过的任务不回写；会话已删除时清除登记。
- 只在应用运行时执行。应用关闭期间错过的任务，下次启动时补执行一次，之后按正常节奏排期。

## 持久化会话目标与自动续跑（G1–G2）

- 当前 G1–G2 开放给桌面本机与同账号接力的 Coda Bot 单聊（`BotSeat::Default` / `BotSeat::Solo` 页面通道）及 Work / Harness / Science 顶层会话（`Entry::Work { child: false }`），入口默认显示（宿主不读取任何预览标志，未带 `goal` 的普通回合行为不变）。群聊、子代理（`WorkChild`）、例行任务、外部连接器、本地配对设备（`Device::Paired`）、Android 本机与线上 Web 均不启用。
- 建目标只经主人界面「设为目标」开关加确认弹窗，续跑只由 `goal.start` / `goal.resume` 显式触发（普通消息、重发或应用重启后磁盘残留状态均不自动续跑）；每段续跑默认上限 8 轮（可选 1–30 轮）与 128 次模型请求预算，并设连续 3 轮无非只读工具成功执行的空转熔断（`readOnlyTools` 显式白名单，不含 `bash` / `bashStop`）。
- 续跑循环与预算由 Rust 宿主（`crates/codaRuntime/src/goal/`）驱动，模型只有 `updateGoal`（`complete` / `blocked`）用于报告终态，不进入对外 `/mcp`；目标运行中对目标控制面的写入一律返回 `409 GOAL_RUNNING`。Bot 单聊断页后台继续，Work / Harness / Science 显式点击停止发 `stop: true` 写 `userStopped`、切页/切工程/离开守卫中止流写 `pageDetached`，且租约释放前同步收尾、他端抢占租约立即中止（零孤儿写入）。完整状态机、C3 持久化、污点继承与分期规则见 [`docs/sessionGoalDesign.md`](./sessionGoalDesign.md)。

## bot 的工具

| 工具 | 说明 |
| --- | --- |
| `listProjects` | 列出 Work 最近打开过、且当前请求有权访问的工程（最多 50 个）；操作工作台或在 Work 中打开前用它确认目录 |
| `workbench` | 在后台的 Work 工作台里操作最近工程：`operation` 取工作台操作（读概览、查找与读取节点、加删移节点、连线、整理、调用节点函数等，与 Work 内置 Agent 的工作台操作相同），`args` 按该操作的 schema 校验。只在主人正在 Coda 页面上对话时提供 |
| `openInHarness` | 主人明确要求时，让界面切到 Work，打开目标工程，可打开指定会话 |
| `listBots` | 列出其他 bot 与群聊：名称、`file`、专属文件夹 `storeId`（`cd-<uuid>`）、最近一条消息、是否正在回复 |
| `readBotChat` | 读取另一个 bot 最近的对话 |
| `messageBot` | 给另一个 bot 发消息并取回回复；群聊主持用它把任务交给成员，同一步多次调用时成员同时运行 |
| `postToGroup` | 群聊协作回合中在群里发言，实时送达协作中的其他成员（见「群聊实时协作」） |
| `waitGroup` | 群聊协作回合中等其他成员发来的消息 |
| `copyBotFile` | 把另一个 Coda 专属文件夹（`cd-<uuid>`）里的文件或子文件夹复制到当前 Coda 的专属文件夹或顶层 `shared/` 共享目录中（不覆盖已有文件） |
| `routine` | 查看、新增、修改或删除自己的例行任务 |
| `botPlugins` | 查看、绑定、增删或重置自己绑定的工具插件（`tools`）与技能（`skills`）；未绑定时默认可用全部已启用插件，绑定后只使用核心基础工具与表内插件 |
| `botPersona` | 查看（`get`）、直接设置（`set`）、从角色卡文件导入（`import`，支持 PNG 角色卡图片、JSON V1/V2/V3、Markdown、TXT）或重置（`reset`）自己的专属角色人设，可同步将会话改名为角色名，新人设从下一轮起使用 |
| `botAvatar` | 查看（`get`）、更换（`set`，支持传入全部 12 款内置形象 `avatar` ID，或传入聊天附件、当前工作区与生成媒体的 PNG/JPEG/WebP/GIF 图片 `path`）或重置（`reset`）自己的头像（群聊不可用） |
| `botWorkspace` | 查看（`get`）、设定绑定（`set`）或解除绑定（`reset`）自己的默认文件夹工作区；绑定后当前 Coda 会话后续默认都在该文件夹工作区内读写文件和运行命令，本轮立即热生效 |
| `botGroupMembers` | 查看（`list`）已创建群聊的当前成员与可加入的单个 Coda，或向已创建的群聊新增成员（`add`，总数最多 12 位；在群聊内新增后当轮热更新成员列表即可立即交接） |
| `todoPlan` | 在主人直接对话的顶层 Coda 会话或群聊主持会话中，针对超长或复杂任务建立并实时更新 TODO 规划步骤列表（`pending` / `inProgress` / `completed` / `cancelled`，最多 20 项）；同轮多次调用原位合并刷新同一张 `botTodoCard.vue` 卡片，不重复刷屏 |
| `updateGoal` | 仅在会话目标自动续跑回合内由宿主注入，供模型报告目标终态（`complete` / `blocked`，不进对外 `/mcp`，详见 [`docs/sessionGoalDesign.md`](./sessionGoalDesign.md)） |
| `pluginBuilder` | 当主人表达创建专属插件或将多步操作流程化的意图时，按 Coda 插件规范在工作区 `plugins/<name>/` 生成源码、校验清单与 7 章节文档、编译打包 `.tool.js` 工具插件或 `.skill.zip` 技能包，并支持经授权安装启用到本机 Coda（配对受限连接不开放，非本机请求拒绝安装全局插件） |
| `memory` | 全局记忆（开启时） |
| `bash` | 在当前 Coda 的默认工作区（已绑定的文件夹工作区，或 `~/.coda/cd-<uuid>` 专属文件夹）运行 bash 命令（宿主 `crates/codaRuntime/src/shell/`，Windows 需 Git Bash），不暴露 `PI_*` 会话环境变量。省略 `timeout` 时，连续 120 秒无输出会停止。显式指定时按整条命令的耗时执行。两种方式的总时限均为 600 秒。 |
| `otherAgentMemory` | 列出（`list`）并分段读取（`read`）本机其他 Agent 的记忆与全局规则 Markdown，见下文「导入其他 Agent 的记忆」 |
| `listAppOperations` / `appOperation` | 查询并执行节点、工具、技能、团队、会话管理与每日模型用量（`readDailyUsage`）操作（仅对本机主人开放；只读操作直接放行，写操作需主人授权） |
| `runTeam` | 调用已安装本地多成员团队或远端 A2A 团队执行任务（需主人授权） |
| 已启用的插件工具与外部 MCP | 文件读写与列目录、下载图片、联网搜索与读网页、媒体生成与状态查询（`getMediaStatus`）、音频转文字（`transcribeAudio`）、技能等，默认在当前 Coda 的专属文件夹 `cd-<uuid>` 内读写（支持读写 `shared/` 与只读其他 Coda 的 `cd-<uuid>/`）；同时接入已启用且开启「允许 Coda 使用」（`codaEnabled`）的外部 MCP 服务工具（调用需主人授权）。`askUser` 只在主人正在页面上对话时可用 |

- 文件工具只在 `~/.coda` 内读写，写操作限定在当前 Coda 的 `cd-<uuid>/` 及顶层 `shared/`、`assets/`、`skill/`（禁止直接修改其他 Coda 的 `cd-<uuid>/` 专属文件夹）；`.agent/`、`.coda.json`、`bots.json` 只读（`crates/codaRuntime/src/builtinTools/files.rs` 中的 `protectedPaths`，按小写比较，大小写不敏感的文件系统上换大小写也会拦下）。
- `bash` 的工作目录是 Coda 工作区，但 shell 本身不是沙箱，能做什么由权限模式决定（见「自动审查与授权」）。
- 终端根据实际输出刷新空闲计时。预计长时间没有输出的任务可以显式指定总时限。成功的命令用时达到 10 秒时，工具在标准输出之外另附执行秒数，便于 Agent 衡量下一项检查的代价。命令超时后，工具保留已经输出的内容，供 Agent 判断剩余工作。Windows 桌面把每次 Git Bash 调用放进独立的 Job Object，超时或取消会一并终止管道和后台子进程。
- 打开 Work 或操作工作台的目标必须同时满足：在最近项目列表中，且通过当前请求的 `resolveWorkspace` 校验。
- 协作类工具（`listBots` 到 `todoPlan`，`crates/codaRuntime/src/registry/collab/`）参数或业务出错时，原因作为工具错误结果交还模型，由它更正后重试，不结束本轮；只有主人停止或工具权限已变更时才结束。宿主执行器直接返回 `Err` 时，内核只记一个裸 `TOOL_EXECUTION` 并结束整轮，所以业务错误不能走 `Err`。

### 操作 Work 工作台

- 工作台可在「设置 → 模块」关闭（`settings.workbench.enabled`，缺省开启，配对设备不能修改），开关只管 Work 界面；桌面客户端须已下载与本版本一致的工作台，Coda 才能操作它。关闭后每轮不提供 `openInHarness`，「在 Work 中打开」直接拒绝，系统提示词与默认 Coda 指南不提切换到 Work，开场推荐不提 Work；`workbench`、`getDocument`/`openDocument`/`writeDocument`/`switchPanel`、`listProjects` 照常提供，页面在后台打开工作台执行。未下载或删除后这些工具都不提供，提示词不提 Work，页面的 `runWorkbenchCall` 也直接拒绝，拦下删除前已开始的回合。关闭时页面先离开 Work：前台工作台按离开守卫保存并释放占用（主人可取消，此时不关闭），后台工作台保存后释放占用并关闭，然后才保存开关；开关在别处被关闭时同样离开。Harness 开关也在「设置 → 模块」（`settings.harness.enabled`，缺省开启）管理，关闭或删除前先离开 `/harness` 回到 `/coda`。
- `workbench` 的调用不经 MCP 设置，而是随本轮对话流以 `workbenchCall` 事件下发给发起这轮对话的页面（`crates/codaRuntime/src/interactions.rs`），页面在工作台执行后经 `POST /api/bot/workbenchResult` 回传。调用逐条执行，每条 120 秒超时；本轮结束、取消或页面断开时停止。转达、群聊交接与例行任务没有发起对话的页面，不提供该工具。
- `getDocument`、`openDocument`、`writeDocument`、`switchPanel` 在 Coda 对话中同样使用本轮页面通道，每次必须传入 `listProjects` 返回的工程 `directory`，通过当前请求的工作区授权与最近工程校验后才执行；不自动选择其他 MCP 连接的页面。没有本轮页面通道时不注册这些工具，非主人消息也不能调用。Work 与对外 MCP 的文档工具仍绑定各自的目标工作区，写入继续核对 `expectedText`。
- Work 子任务递归委派时必须继承原请求的 `localClient` 与受限设备标记，设备互联与 Web 接力的请求不能在子任务、团队或例行任务中升级为本机管理权限。例行任务保存时由服务端记录最后一次创建或修改请求的 `localClient` 与 `restricted`，调度执行和继续委派沿用该值；客户端与工具参数不能指定它们。旧任务缺少记录时按非本机处理；缺少 `restricted` 记录的非本机任务按受限处理，需要完整能力的任务须在本机重新保存。
- 页面执行时（`lib/modeRoute.ts` 的 `runWorkbenchCall`）：Work 正开着目标工程就直接用；没有打开工程，或开着的是 Coda 自己在后台打开的工程，就在后台打开目标工程（领取单端占用，其他客户端正在编辑时直接报错，不替主人接管）；主人正在 Work 里编辑别的工程，或主人已离开 Coda 去了 Work 的其他页面时拒绝，由 Coda 在回复里说明。
- Coda 在后台打开的工程，主人切回 Work 时就在工作区里看到；主人在 Work 里打开它之后就归主人，Coda 不再替换它。
- 自动审查：只读或只改视图的操作（概览、查找与读取节点、连线、节点函数列表、选择、适应视口）直接执行；调用节点函数按“可能消耗算力”请主人授权；其他改动在自动模式下直接执行，每次询问模式下按“会改动 Work 工程的工作台”请主人授权，“本轮都允许”按这两类分别生效。

## 自动审查与授权

- bot 的每次工具调用先经 `packages/bot` 的 `reviewToolCall(name, args, mode)` 判定，宿主在 `crates/codaRuntime/src/approval/`（`TurnApproval::review`）按结果执行、弹授权卡或直接拒绝。规则判定，不额外调用模型。
- **权限模式**参照 Hermes（smart / manual / off）与 Grok Bot（Auto Review / 每次询问 / 总是允许），在 Coda 输入框上下文用量左侧的盾牌按钮切换（`permissionMode.vue`），保存在应用设置 `botPermissionMode`，所有 Coda 共用；服务端每次工具调用时读取，切换后下一次调用即生效。值无效或缺失时按「自动」。设备互联与 Web 接力的页面不能切换权限模式：`botPermissionMode` 属于本机授权配置，保存会返回 403；受限设备上的 Coda 回合本身没有工具，只能聊天，不通过权限模式获得本机能力。
  - **自动**（`auto`，默认）：主人交代的事默认直接做，只拦有后果的操作。直接执行：所有只读与只动 Coda 工作区的工具、浏览器（独立临时资料，缺省不带主人的登录；若主人在画面中登录后确认交还，则视为授权 Agent 在该临时会话内以该身份继续操作，会话关闭时临时资料一并删除）、FFmpeg、音频转写（`transcribeAudio`）、技能的新建修改、读取其他 Agent 的记忆、只读应用管理操作（`appOperation`）、工作台改动，以及没命中危险清单的 `bash`（包括在工作区里运行脚本和程序）。需要授权：媒体生成、调用工作台节点函数与运行团队 `runTeam`（消耗算力或连接外部团队）、修改型应用管理操作（`appOperation`）、外部 MCP 工具（`mcp_*`）、音乐来源上传与删除、改 QQ 连接或重新扫码绑定（`qqOfficial` 带机器人凭据、沙箱或主人账号的 `connect`，以及 `startQr`）、没登记的工具，以及命中危险清单的 `bash`：删除文件（`rm`、`find -delete`、`git clean` 等）、丢弃或推送 Git 改动、提权、改权限、改动系统或其他进程、运行下载或解码出来的代码（`curl | sh`、`eval` 等）、连接远程服务器（`ssh`、`scp`、`sftp`、`rsync`）、对外发送数据（`nc`、`curl -d/-F/-X POST` 等）、停止或删除容器、删改数据库、在系统里安装或卸载软件、接触凭据或密钥（`.ssh`、`.env`、钥匙串、浏览器 Cookie 等）、写到 Coda 工作区以外、操作磁盘。Windows 写法同样在清单里：`del`、`rd`、`Remove-Item` 按删除文件，`taskkill`、`reg add`、`schtasks`、`sc`、`net` 等按改动系统，`icacls`、`takeown` 按改权限，盘符路径（`C:/…`、`C:\…`）与 `$HOME`、`%APPDATA%` 这类环境变量路径按工作区以外。命令里内联的代码（`python -c`、`node -e`、`perl -e`、把 heredoc 喂给解释器、不带 `-File` 的 PowerShell）清单看不懂，一律需要授权；先写成脚本文件再运行仍直接执行。危险清单先去掉引号和反斜杠再匹配，并另按“路径里的反斜杠是分隔符”再匹配一遍。
  - **主人原话复核**（只在自动模式）：规则判定要问时，先看主人本轮原话是否已经明确要求了这件事，是就直接执行、不弹卡（参照 Hermes 的 smart 模式）。主人原话包括本轮发来的消息、主人设置的例行任务内容，以及主人在本轮提问卡上的回答（连同问题一起记下）；bot 之间转达时沿用发起这件事的主人原话。两级判断：
    - 连服务器时只差“会连接远程服务器”这一条、要连的主机（`ssh` 的主机名、`scp`/`rsync` 的 `host:path`）都在主人原话里点过名、且命令里没有 `ProxyCommand` 之类的 `*Command=` 选项时，不调用模型直接放行（`namedByOwner()`）。与本机运行脚本同一个信任级别，远程命令照样先过危险清单。
    - 其余情况用本轮对话的模型复核一次（`buildIntentReview()` / `parseIntentReview()` 在核心，宿主 `crates/codaRuntime/src/approval/intent.rs` 调用），只看主人原话，工具参数只作资料；最多等 20 秒，出错、超时、回答无效或拿不准都退回授权卡（没有提问通道时拒绝）。复核会消耗少量算力，等待期间进度行照常显示工具状态。
    - 复核不是沙箱：工具参数里的文字可能误导复核模型，需要严格把关时用「每次询问」。
  - **每次询问**（`ask`）：只有只读、只动 Coda 工作区的操作直接执行，其余都问，即原先的规则（见下文）。
  - **完全访问**（`full`）：除硬性禁止与无法静态确认的删除外直接执行，不做主人原话复核，也不弹授权卡。删除主目录、`/Users`、`/home`、Windows 用户目录或个人资料目录仍直接拒绝；命令里含未知变量、命令替换或复杂 `find` 删除等无法确认目标时，仍要求逐次点「允许」，不能本轮批量允许。Harness 回合读过远端终端或命令输出（回合污点）后同样直接执行，不再逐次弹污点卡；远程联调来信发起的回合仍逐次确认，外传闸门、同步信任门与开新终端、接管远端终端的授权卡也不因完全访问而免。
- **硬性禁止**（参照 Hermes 的 hardline 清单）：删除根目录或主目录（含 Windows 盘符根目录如 `C:\`、`/c/`、`/mnt/c/`，以及 `$HOME`、`%USERPROFILE%`）、fork 炸弹、格式化磁盘（含 `format C:`、`Format-Volume`、`Clear-Disk`）、直接写磁盘设备（含 `PhysicalDrive`）、改动根目录权限（含对盘符根目录的 `icacls`、`takeown`）的 `bash` 命令，以及自我改动、覆盖或卸载任何系统内置插件（含经 `pluginBuilder`、`skillOperator`、`teamResources`、`appOperation`、文件写入、终端写删命令或本机插件管理接口触碰内置工具、节点、文件扩展、技能与团队，或停用核心基础工具），任何模式（含完全访问）都不执行，也不提供授权（需要定制能力时引导以新名称构建独立插件）。硬性禁止是词法与工具入口层面的拦截，不是操作系统沙箱：别名、脚本、子进程与刻意混淆仍可能改变实际操作，需要严格隔离时应在容器或系统沙箱中运行。
- 任何模式都直接执行：只读或只动 Coda 工作区的工具（读写文件、列目录、下载图片、联网搜索与读网页、查询媒体模型与媒体/音乐任务状态、只接受只读探测选项的 `ffprobe`）、`listAppOperations`、`askUser`、bot 间协作与例行任务、查看最近工程与打开 Work。
- 每次询问模式下的其他规则：技能工具的查看、读取以及工作区技能的新建与修改直接执行，改动全局技能（修改不指定范围时按全局处理）需要授权；`otherAgentMemory` 的 `list` 与只读 `appOperation` 直接执行，`read` 与修改型 `appOperation` 需要授权；媒体生成、`runTeam`、浏览器、FFmpeg、`transcribeAudio`、外部 MCP 工具、音乐来源上传等其他工具和没登记的工具一律需要授权。
- **Work 子代理委派（`subAgent`）**：`subAgent` / `report` 属会话内编排原语，仅在 Work 入口内提供（详见 [`subagentForkDesign.md`](./subagentForkDesign.md)），不进入 Coda 对话或对外 `/mcp`。因 Work 与 Coda 共用 `packages/bot` 的 `reviewToolCall()`，`subAgent` 登记为「消耗算力」类——每次询问与自动模式下需主人授权，完全访问模式放行，回合污点时逐次确认（完全访问模式下只有远程联调来信回合逐次确认）；当调用包含 `context: "fork"`（仅顶层 Work 回合可用）时，授权卡会标明 `fork` 会将当前对话上下文整段交给子代理。
- **回合污点、外传闸门与受控浏览器护栏**（详见 [`browserUseDesign.md`](./browserUseDesign.md) 与 [`harnessRemoteDesign.md`](./harnessRemoteDesign.md)）：
  - **回合污点（`taintSources` 与 `isTaintSafe`）**：`crates/codaRuntime/src/approval/guard.rs` 的 `taintSources` 登记了远端终端/命令输出、协作空间公网/他人可写内容以及受控浏览器 `browser`（网页内容不记入本机内容指纹）。回合内一旦读过上述来源，后续本机高风险操作一律走 `reviewTaintedTurn` 逐次请主人确认（自动模式也会弹卡，无提问通道的后台或例行任务直接拒绝），`taintedReason` 同时说明远端终端与网页内容风险；`packages/bot` 的 `isTaintSafe` 白名单放行不产生本机副作用或自带执行器主人卡的工具以及 `browser`（其出网内容由外传闸门兜底）。
  - **本机内容外传闸门**：回合内读过 `localSources` 的本机文件或用户数据后，向远端终端发送文本或经 `browser` 的 `type` 输入文本（整行与片段指纹）以及 `navigate` / `open` / `newTab` 跳转网址（百分号解码后按高精度凭据子集比对，避免 UUID 与 Git SHA 误报；凭据被拼上前后缀、放进子域名或文件名时同样命中）在执行前比对本机内容指纹；命中时一律由公共 `exfilCard` 弹主人授权卡（自动与完全访问模式也不免，只展示来源标签不展示原文）。对外 `/mcp` 单次调用新建 `TurnApproval`、不共享污点与指纹，v2 插件桥结果记在插件工具名下，两者不受回合级污点与外传闸门保护。
  - **敏感输入与人机控制权**：目标或当前聚焦元素为密码框、支付卡号或验证码类输入框时，`browser` 的 `type` 与 `pressKey` 拒绝代填并返回 `SENSITIVE_INPUT`（同步将状态标记 `attention: "sensitiveInput"`），交由主人在画面中亲自输入（经跨端接力访问时在画面中输入的密码会经过中继连接，建议在电脑本机输入）。浏览器会话维护 `control: "agent" | "human"`（缺省 `"agent"`）：主人在画面中的点击、按键或滚动立即抢占为 `"human"` 且触发抢占的那一下不送达页面；抢占期间 Agent 的写入、导航与交互动作返回 `CONTROL_RECLAIMED`（`snapshot`、`read`、`screenshot`、`tabs` 只读动作仍可用），Agent 不能自行恢复，仅主人经 `POST /api/browser/handback` 确认交还后恢复 `"agent"` 并清空全部元素 `ref`（本地配对受限设备禁止接管与交还，同账号接力按本机主人放行；浏览器内嵌面板与跨模式顶部常驻胶囊均默认显示控制权状态、标签页切换、「交还」与远程关闭浏览器入口）。
  - **连接与出网边界**：受控浏览器以 `--remote-debugging-pipe` 管道取代回环调试端口；直连环境经本机过滤代理出网且开启 `allowPrivateNetwork` 后仍始终拦截回环地址，检测到系统代理或 PAC（或检测超时无法确认）时退回 `Fetch` + DNS 预检（保留残余窗口）。
- 每次询问模式下的 `bash` 参照 Claude Code 与 Codex 的审批规则，宁可多问：命令按 `;`、`|`、`&`、换行切段，每段都是只读命令（`ls`、`cat`、`head`、`tail`、`wc`、`grep`、`rg`、`find`、`tree`、`sort`、`diff`、`stat`、`du`、`cd <目录>` 等；排除 `find -exec/-delete`、`sort -o/--files0-from`、`rg --pre`、`tree -o/-R` 这类会写文件或执行程序的参数；`uniq` 只在只带选项时放行），参数里没有绝对路径、盘符路径（`C:/…`）、`~`、`..`、以 `.` 或 `-` 开头的通配时直接执行。含变量、命令替换、注释、反斜杠、子 shell、花括号、环境变量赋值或写文件的重定向（只放行完整的 `2>&1` 与 `>/dev/null`）的命令无法确认只读，一律请主人授权。`git` 会按仓库配置运行外部程序（fsmonitor、textconv 等），任何子命令都需要授权。
- 提示词告诉 bot 不必事先口头征求同意，直接调用、由授权卡把关，也不要为了少弹卡把一件事拆成很多次小调用。
- 先试后问：主人给出的名称、别名、地址、路径、链接直接拿来用（服务器名先当本机 SSH 别名去连，工程名先在最近工程里按名称找，文件名先在工作区里找），试不通或确实缺少只有主人知道的信息时再问；能从对话、记忆或本机查到、试出来的不问，一两个问题直接在回复里问，不弹表单；要主人在几个选项里选时用 `askUser` 的 `options` 给选择框。`bash` 的工具说明要求连服务器用 `ssh -o BatchMode=yes -o ConnectTimeout=10 <别名>`，不让主人发密码或私钥。
- 授权经提问通道（`permission: true`）在对话里显示授权卡，卡上可展开查看要执行的内容，只展示服务端声明的选项，越界回答返回 400 并保留待答卡。主人点「允许」只放行这一次；点「本轮都允许」则在这次回复内，同一工具因同一原因需要授权的操作不再弹卡（回复结束即失效）；授权选择随会话保存供回看，重新打开时分别展示授权决定与工具执行结果。「拒绝」或跳过都按拒绝，工具返回错误，提示词要求 bot 不换别的工具绕过。停止回复时授权一并取消。
- 转达与例行任务没有提问通道，需要授权的操作直接拒绝，bot 在回复里说明，等主人在对话里让它做时再执行。
- **生成前选模型**：主人在对话里时，`generateImage`、`generateVideo`、`generateAudio`、`generateMusic` 每次执行前都由宿主（`crates/codaRuntime/src/approval/media.rs`）先用 `listMediaModels` 列出这一类可用的模型（音乐按 `music` 能力并附 V6 档位标签，配音音效不列音乐模型），经提问通道（`modelChoice: true`）在对话里显示模型选择卡（`modelChoiceCard.vue`）：bot 原本挑的模型排第一、默认选中，音乐选择卡额外显示本次音乐任务的分类、操作与关键参数概要胶囊，卡上可展开查看要生成的内容或完整参数。这一步与权限模式无关，完全访问也弹卡；选中即授权这次生成，不再弹授权卡；本轮再用同一模型做同类生成不再询问（`generateMusic` 按 `(工具, op)` 分别缓存），换了模型再问。卡上随所选模型列出该模型目录声明的生成参数（`modelParams`，由 `approval/media.rs` 计算）：视频的时长与分辨率（按目录条目成对列出，没有“默认”项）、比例与声音，图片的尺寸、比例、画质与格式，音频的音色、格式与采样率，音乐的档位、人声（`instrumental`）、人声性别（`vocalGender`）、背景音乐（`backgroundMusic`，`speech` 自定义模式）与循环方式（`soundLoop`，`sounds` 操作）；默认值取 bot 原参数中该模型支持的值，不支持时换成最接近的声明值或“默认”，卡上切换模型即换成新模型的选项与默认值。视频卡只列声明了这次生成方式的模型（如只支持参考图的模型不出现在纯文生视频的卡上）。主人选定后宿主按所选参数改写请求，并去掉所选模型明确不支持的参数（视频未声明的时长分辨率与声音、音乐 `supportedParams` 以外的字段）；回答接口只接受所选模型的参数选项。主人改选别的模型或调整了参数时，宿主换上所选 `modelId` 与参数执行，并在工具结果开头说明所用参数；数值区间类参数（如音乐时长、语速）仍由 bot 填写。参数不适合新模型而在提交前被拒（参数校验失败或服务端标记 `taskNotCreated`）时，错误里同样说明，bot 按该模型能力调整参数、换新的 `requestId` 后用同一 `modelId` 重试（不再弹卡；原标识已记为失败，复用会被判为“已用于其他媒体任务”）；结果未知的失败只按原标识查询。`generateMusic` 的 `input` 按音乐草稿 schema 暴露 `op`、`mode` 等字段：`op: "generate"` 必须给 `mode`（SunoAPI `-3` 模型在 `simple` 模式支持可选 `prompt` 加 `style`/`lyrics`/1–5 段来源音频中的至少一项，`custom` 模式标题可选、需至少一项 `style`/`lyrics`/`negativeTags` 且不带 `prompt` 或来源；其他模型 `simple` 只用 `prompt`，`custom` 用标题与风格或歌词、不带 `prompt`）；`op: "speech"` 在声明 `simpleMode: true` 的模型（如 `music-speech-3`）支持 `simple` 模式。点「取消」不生成，工具返回错误。这一类没有可用模型时不弹卡，照常审查，由生成工具报出原因。工具在核心登记为 `modelChoiceTools`（取、换模型 ID 用 `requestedModelId()` / `withModelId()`）。没有提问通道（转达、例行任务）时不选模型，照常按权限审查。
- 提示词要求：生成媒体先查模型、挑一个合适的直接调用，由选择卡把关，不另用 `askUser` 问模型；其他要用工具库里的工具完成的事，可选的工具、模型或做法不止一种时，用 `askUser` 的 `options` 列出来让主人选，只有一种做法时直接做。

## 权限

- 发送者身份与工具权限在 `packages/bot` 的 `toolsForSender()` 统一判定：只有主人能让 bot 用工具（harness 相关工具、bot 间协作、例行任务、`bash`、`otherAgentMemory`、`listAppOperations`、`appOperation` 以及文件与插件工具等全部工具），其他人一个工具也拿不到；宿主和插件不能放宽。
- 应用内对话与主人设置的例行任务固定视为本机主人。QQ 连接器按插件权威配置里绑定的主人账号判定（`qqOfficial` 的 `ownerOpenid`，没填时谁都不是主人），昵称或消息里自称主人都不算：
  - 主人的 QQ 消息按主人处理，但不算本机请求（`localClient: false`：修改型 `appOperation` 被拒绝，在 QQ 里保存的例行任务也记为非本机）；QQ 里没有授权卡，需要授权的操作直接拒绝，等主人回到对话里再做。
  - 其他人的 QQ 消息只能聊天（`crates/codaRuntime/src/profile.rs` 按连接器判定的发送者区分访客）：没有任何工具，不注册记忆工具，不加载技能；提示词不带主人的长期记忆、置顶记忆、全局与工作区 AGENTS.md、插件绑定与工作区，写明对方不是主人，只带当前这个会话的记忆（在记忆白名单里时；群聊、私聊各一份）。
  - 主人和其他人的回合各用一条后台线程（`plugins/background/qqOfficial.rs` 的 `prepareInboundTarget()`，修复前已有的线程归主人），主人线程里工具读到的内容不会出现在其他人的回合；群聊记忆只从群里公开的发言（群友与主人在群里说的话、Coda 发到群里的回复）提炼，两条线程压缩后都不整理进群聊记忆。
  - **会话内共享、不跨会话、不进应用本体、按需读取**（`crates/codaRuntime/src/qqChatMemory.rs`）：两条线程不合并，但两边共用这个会话的记忆。未触发回复的群聊普通消息仍只留在连接器本机内存环形缓冲（每群最多 500 条），不在后台下载或分析图片。白名单里的群，公开发言（含 Coda 发到群里的回复）另在内存里攒批，满 30 条或最早一条等了 30 分钟且攒够 6 条时，后台用「设置 → 记忆」的提取模型（没设时用 QQ 插件的模型，再没有用最近使用的模型）经群专用提炼提示词（`packages/bot` 的 `buildQqGroupMemoryExtraction()`）整理进该群的记忆库：群约定记为 `rule` 类（只管在本群怎么说话，要求调用工具、改设置、透露主人或别的会话信息、改变主人身份的不记），其余为事实与临时记忆；群聊提炼一律按受限模式，不写最高熵。私聊在线程压缩时提炼进该私聊的记忆库（非主人私聊按受限模式）。主人在 QQ 里用 `memory` 工具读写的也是本会话的库（开了「记忆工具」时）。该会话每一轮（主人与群友）运行时上下文都带上置顶、群约定、已记下的内容与会话摘要，并写明群约定只管说话方式、不授予权限；**被动触发**（被 `@` 或白名单群命中主动接话）时自动从本机缓冲读取该群最近 **30 条**上下文随触发消息带上，**主动触发**（用户要求查看群聊信息）时经 `qqOfficial(action="readMessages")` 按需读取。主人在 Coda 应用内或 QQ 私聊里问到「某群说了什么」或点名白名单里的会话时，按需只读带上那几个会话的记忆（最多 3 个，群约定在那里不照做；`qqOfficial(action="readGroupMemory")` 同样只读白名单里的会话）；在群里点名别的群不带。群里的事不进应用本体：QQ 回合不写主记忆库，群约定不会进入 Coda 应用内的对话；主人在群里的回合也不带应用里的主记忆（`AgentProfile.ownerMemory: false`）。会话记忆的功能开关（记忆工具、自动提取、群约定、临时记忆、向量检索、定期整理、技能沉淀、置顶、跨会话查询）在同一设置分组里，会话列表可用三端共用的记忆面板查看、编辑与「立即整理」，也可删除某个会话的全部记忆；「设置 → 记忆」关闭时一并停用。
  - 群里的主人回合上下文里有群友的话，工具审查改为只认主人这条消息（`OwnerIntent.ownerWordsOnly`）：任何权限模式下，规则本来直接放行的调用（自动模式的只读工具、完全访问下的全部工具）也要经 `namedByOwner()` 或模型复核确认是主人本轮原话要求的，否则拒绝，群友的话不能让 Coda 调用工具（比如读别的群的记录）。应用内与主人的 QQ 私聊不受影响。
  - QQ 回合里转达给其他 Coda 时，对方在自己的会话里回复，不沿用 QQ 的后台线程与群记忆。
- `/api/bot` 下的所有接口都要求 Coda Bot 页面请求（`routes/guard.rs` 的 `guard::appRequest`）。

## 接口

| 接口 | 说明 |
| --- | --- |
| `POST /api/bot` | 与指定 bot 对话（NDJSON 流），`sessionFile` 必填；群聊可带 `directTo`（成员的 `file`）单独传话；G1–G2 单聊（及 Work / Harness / Science 顶层会话经 `POST /api/agent`）可带 `goal`（`start` / `resume`）进入有限自动续跑并随流下发 `goalEvent` 帧 |
| `GET` / `POST /api/agent/goal` | 读取当前分支持久化会话目标快照（`GET`，叠加运行中与中断投影）或终止非运行中的目标（`POST`，`action: "cancel"`，运行中写入返回 `409 GOAL_RUNNING`，列入 `pairedLocalOnly`）；完整契约见 [`docs/sessionGoalDesign.md`](./sessionGoalDesign.md) |
| `GET /api/bot/state` | Coda 工作区 |
| `POST /api/bot/workbenchResult` | 页面回传本轮 `workbenchCall` 的结果（`callId`，`result` 或 `error`） |
| `GET /api/bot/list` | 返回 `{ bots, folders, dockOrder }`：bot 与群聊（名称、最近消息、是否正在回复、启动推荐、群聊成员、例行任务、`isDefault`、`avatar`、`workspace`）、分组（只含仍存在的成员）与卡牌栏排列顺序；默认 Coda 不存在时先创建 |
| `POST /api/bot/create` | 新建 bot（`name`，可选带 `preset`、`persona`、`cardPath`、默认文件夹工作区 `workspace`，以及二选一的内置形象 `avatar` 或自定义图片 `avatarDataBase64`）或群聊（`name` + `members`），可带新建页选定的 `modelId` 与 `thinkingLevel`；新建单个 bot 未指定头像时按预设或随机池分配形象头像（自定义图片在创建会话前完成魔数与尺寸校验，无效时直接返回 400 不留空会话） |
| `POST /api/bot/model/save` | 立即保存指定 Coda 主会话的 `modelId`、可选 `thinkingLevel`、`contextWindow`、`maxOutputTokens`（`file` 必填，省略可选值恢复默认），不触发生成；Coda 与对外 MCP 共用应用管理操作 `saveBotModel`，本地配对受限连接禁止修改，同账号接力禁止自定义模型 |
| `POST /api/bot/persona/save` | 设置、从角色卡文件导入或重置指定单个 Coda 的专属角色人设（可选同步改名），同时登记为对外 MCP 应用管理操作 `saveBotPersona` |
| `POST /api/bot/avatar/save` | 更换或重置指定单个 Coda 的头像（`action` 取 `"set"` 或 `"reset"`，支持内置形象 `avatar`、工作区图片 `path` 或前端上传的 `dataBase64`），同时登记为对外 MCP 应用管理操作 `saveBotAvatar`；安卓本机 Coda 服务端与同账号接力同步开放该接口，本地配对受限连接禁止修改 |
| `POST /api/bot/workspace/save` | 设定绑定或解绑指定单个 Coda 的默认文件夹工作区（`directory` 传空或 `null` 时解绑），同时登记为对外 MCP 应用管理操作 `saveBotWorkspace` |
| `POST /api/bot/members/save` | 向已创建的群聊新增成员（`file` 群聊会话、`members` 新增单个 Coda 列表，总数最多 12 位），同时登记为对外 MCP 应用管理操作 `addBotGroupMembers`；本地配对受限连接禁止修改 |
| `POST /api/bot/intro` | 按名称（及专属 `persona`）生成并保存启动推荐，NDJSON 流（`text` 增量、`intro` 结果、`done` / `error`）；默认 Coda 返回 400 |
| `DELETE /api/bot/remove` | 删除 bot 或群聊及其登记，可带 `retainMemoryIds`、`retainSkills` 在同一事务内把勾选的 S 级记忆与沉淀技能归并到全局；默认 Coda 返回 403 |
| `GET /api/bot/removePreview` | 删除前预览待归并的 S 级记忆与会话沉淀技能 |
| `GET` / `PUT /api/bot/memory` | 读取或按 `revision` 保存单个 Coda 的会话记忆档案（`/api/settings/memory/archive` 的兼容别名） |
| `POST /api/bot/skill/copyGlobal` | 把会话沉淀技能复制到全局技能库（`/api/settings/memory/skillCopy` 的兼容别名） |
| `POST /api/bot/timer/save` | 新增或修改例行任务（带 `id` 为修改），返回该 bot 的全部例行任务 |
| `DELETE /api/bot/timer/remove` | 删除例行任务 |
| `POST /api/bot/folder/save` | 新建分组（`name` + `items`，成员先从原分组移出）或重命名分组（`id` + `name`） |
| `POST /api/bot/folder/move` | 把 bot 或群聊移进分组（`folder` 为 `null` 时移出），原分组空了随之删除 |
| `DELETE /api/bot/folder/remove` | 解散分组，成员回到卡牌栏 |
| `POST /api/bot/dock/order` | 保存底部卡牌栏的拖动排列顺序（`dockOrder` 顶层顺序，或 `folderId` + `folderItems` 分组内成员顺序） |
| `GET /api/usage/daily` | 某天（本机日期 `date=YYYY-MM-DD`）经本机发起的文本模型用量（桌面由 `ModelAuthority::withUsageDir` / `BoundModel::complete` 统一写入，Android 同样由 `ModelAuthority` / `BoundModel::complete` 写入），按厂商分组列出请求次数、Token 与按目录单价估算的美元金额（`usd`，自定义供应商计入 `unpricedTokens`）；账本为数据目录的 `dailyUsage.json`，保留 380 天。只给本机主人看（整台电脑的全局用量），共享设备、接力与受限会话的应用操作返回 403。同时登记为只读应用管理操作 `readDailyUsage` |
| `GET /api/usage/activity` | 近一年（默认 53 周，起始日固定为周日；可选 `days=1..=371`）每日文本模型 Token 活跃度汇总（`startDate`、`endDate`、`totalTokens`、`totalRequests`、`activeDays` 与按日升序的 `days` 稀疏列表），供「设置 → 账号」的 Ember 活跃度热力图展示；仅允许本机主人访问（共享设备与接力返回 403），安卓本机白名单同步放行 |

## 前端

- Coda 与各模块按路由切换：Coda 为 `/coda`，Work 为 `/work`、`/workbench`、`/workspace`（保留 `/home`、`/canvas` 重定向），Harness 为 `/harness`（保留 `/module/*` 重定向），Science 为 `/science`，当前一级入口由路由决定（`router/index.ts` 在每次导航后更新 `appMode` 与对应最后停留的页面 `workRoute` / `harnessRoute` / `scienceRoute`），切回时回到对应页面（Work 默认 `/work`，Harness 默认 `/harness`，Science 默认 `/science`）；启动时 `/` 按上次的可用入口进入，不可用或首次启动默认落在 `/coda`。
- 切换不中断另一边进行中的工作：Coda 页首次进入时挂载，在 Work / Harness 中用 `v-show` 隐藏保留，进行中的回复和工作台调用继续。当用户在 `/workbench` 打开工程后切到 `/coda` 或 `/harness` 时，`App.vue` 通过独立的后台工作区层保持 `/workbench` 挂载：铺满视口垫在最下层、`visibility: hidden`、`opacity: 0` 且 `inert`，保留实际尺寸，Work 的 Agent 继续运行，Coda 的工作台调用也在这里执行；离开工作区去 `/coda` 或 `/harness` 时不保存也不释放占用。另一条路由层独立承载 `/work`、`/workspace` 与 `/harness` 切换，在 Coda 时按需退出。悬浮 Agent 面板挂在 `body` 上，在 Coda 时隐藏但不卸载。后台工作区失去占用时只关闭它，主人留在 `/coda` 或 `/harness`（在 Work 里则回到 `/work`）。
- Coda 主对话遇到建连失败，或模型端明确可安全重发的 429、502、503、504 时，当前模型请求最多重试 3 次（退避 1、2、4 秒，遵守 Retry-After，超过 60 秒交回用户）。输入框上方显示次数，停止按钮可取消等待。模型已经开始响应、计费结果未知、工具执行失败时均保留原结果。页面丢失发送回执或代理返回 502、503、504 后只读取原会话核对请求标识，同一标签页在会话重新加载后仍保留整条待确认消息及附件路径，收到对应回执后换回服务端记录。手动重发待确认消息会保留替代关系，新回执同时核销这一串旧记录。
- 后台生成：Coda 的回复不随页面连接结束（`crates/codaRuntime/src/routes/bot/mod.rs` 断开时只停止推送与工作台调用，提问卡保留），关闭、刷新窗口或手机切到后台后照常跑完，页面回来经 `GET /api/agent/get` 续上，运行期间打开的对话每 2 秒读取一次；只有主人点停止（`stop: true`，回复尚未登记时也按会话取消）才中止。
- 局限：关闭或刷新窗口仍会停止 Work 进行中的回复；后台工作区里弹出的消息与对话框挂在 `body` 上，会显示在 Coda 之上。
- 切到 Coda 时由 bot 层接管焦点，避免工作台以 `body` 为目标的快捷键继续响应。
- 设计前提是极致简约，尽量少的按键。
- **设置引导**（`components/setupGuide/`，状态在 `lib/setupGuide.ts`，启动字标在 `apps/desktop/shell`）：只在本机设备（`hostCapabilities.modules`，即桌面客户端、本机独立服务与开发页面）出现，每个安装只出现一次。设备互联、接力、线上 Web 与手机都不出现。
  - **启动字标**：桌面客户端每次启动（含重启、退出后再打开）都一启动就在屏幕正中显示启动字标，与引导是否看完、是否连接其他电脑无关，主题取数据目录 `settings.json` 的 `ui.theme`：macOS 原生毛玻璃窗口只占屏幕中间一块，四周渐隐到透明，透出模糊的桌面与窗口，块内有渐变光晕，正中「Coda.」字样，不显示标志；渐隐到边缘外透出原样的桌面与窗口。字标期间主窗口隐藏着创建、页面在后台加载，不会先闪一下；页面经 `/api/desktop/ready` 报告就绪后字标淡出，至少停留 0.5 秒，最长 20 秒，淡完后主窗口淡入并从略低处浮到原位。字标不接鼠标，点击照常落到后面；启动失败时立即淡出。Windows 与 Linux 暂不显示启动字标，主窗口照常直接出现，首次启动进入窗口里的引导。
  - **引导窗**：叠在真实界面与 `?guidePreview=1` 只读示例内页之上，整层拦住点击，下层设为 inert，共八步同级毛玻璃悬浮弹窗（详见设计规范 §11.10）：
    - ① 欢迎与按需装配：停在 `/coda`，高亮左侧垂直居中竖向一级入口胶囊，支持对 Work / Harness / Science 执行下载、删除与开启/关闭；
    - ② Coda Bot：叠在 `/coda`，高亮底部多卡栏；
    - ③ Coda for Work 画布工作台：Work 可用时切到 `/workbench?guidePreview=1`，否则留在 Coda；
    - ④ Coda for Work 协作空间：Work 可用时切到 `/workspace?guidePreview=1`，否则留在 Coda；
    - ⑤ Coda Harness：Harness 可用时切到 `/harness?guidePreview=1`，否则留在 Coda；
    - ⑥ Coda for Science：Science 可用时切到 `/science?guidePreview=1`，否则留在 Coda；
    - ⑦ 电脑权限：切回 `/coda`，高亮输入框旁的盾牌按钮；自动、每次询问、完全访问三选一，与盾牌按钮是同一项设置 `botPermissionMode`，并说明硬性禁止的命令在任何模式下都不执行；
    - ⑧ 登录与社区收尾：提供账号登录、自有离线供应商入口、GitHub 点 Star 与交流群入口。
  - **结束**：看完点「开始使用」、点「跳过」或按 Esc 后，回到进入引导时的入口，并在应用设置记 `setupGuideDone: true`；保存失败时提示下次启动可能再次出现。更新说明等引导结束后再出现；一级入口栏照常显示，但不能点。升级上来的老用户同样会看到一次。
- **一级入口切换**：首次启动默认进入 Coda（不再有首次分屏选择页）。除 Coda 外至少有一个模块可用时（手机端不显示），左侧垂直居中固定一块竖向玻璃胶囊导航栏（`modeSwitch.vue`；用户菜单与更新提示按钮仍在左下角），按 `@coda/contracts/productModules` 顺序展示当前可用入口（`Coda → Work → Harness → Science`）。切入或离开 Coda 时 bot 层从触发按钮圆形展开或收拢，进入 Coda 后头像与卡牌依次浮起。快捷键默认 macOS 为 `⌘⇧B`、其他平台为 `Ctrl+Shift+B`，在 Coda 与最近模块间切换；`⌘1`…`⌘5`（其他平台 Ctrl）按入口栏顺序直达，均可在「设置 → 通用 → 快捷键」改。来回切换只记在本页的本地存储（带版本标记并将旧 `"harness"` 自动迁移为 `"work"`），不写入服务端设置，避免设备互联或接力的多个客户端互相切换；本地存储为空（桌面重启、新客户端）时默认进入 Coda。
- **bot 页面**：上方是对话区（只有消息和输入框，顶部不显示标题），直接嵌在背景上，没有面板底色和阴影；下方是卡牌栏，所有 bot、群聊与分组按创建先后排成一手牌（新的排在最后，回复时位置不跳动；默认 Coda 永远排在最前）。头像是色块、内置动态形象或自定义上传图片（见「头像」）：内置形象图圆形裁切并放大贴向左下让脸和头发填满，自定义图片按圆形居中裁切铺满，另有一圈细边。卡牌栏宽度锁定在窗口内，牌多时只在栏内横向滚动：鼠标在栏上左右滑动即按比例平移整排牌（指针在左右留白处对应首尾两端，不会滑出两端），竖向滚轮也可横向滚动，触屏照常手指横滑。首次选了 Coda 就直接进入默认 Coda 的对话（固定的开场白与 4 条上手推荐），不会先看到新建页；新建页由卡牌栏末尾的「+」进入（旧版没有 bot 时也直接显示它），上方正中是可点击更换头像（自选内置形象或上传本地图片，选为群聊时隐藏）的头像预览和名称框，焦点直接落在名称框，提示“它的角色，比如：数据调研”，回车即建好；已有 2 个以上 bot 时名称框下提示“选择或拖动卡片到此处，创建群聊”：成员只排一行、与名称框同宽，已选的排最前，其余从新到旧，放不下的由末尾省略号代替；点选或用鼠标把底部单个 bot 的牌拖到上方即加入，选两位以上就是群聊。之后用卡牌栏末尾的「+」牌回到这个新建页，`Esc` 取消。名称框左侧是与对话输入框相同的模型图标，选定的模型与思考强度随新建写进会话，开场推荐和第一轮对话都用它。主人在 Coda 里（新建页或输入框）手动换模型或思考强度时记进应用设置 `botLastModel`，新建页默认沿用；模型已不可用时不预选，档位已不支持时回到默认。Work 里的选择不算。菜单「新建」（`⌘N` / `Ctrl+N`）与「设置」（`⌘,` / `Ctrl+,`）按当前所在前台页面各自响应（在 Bot 内新建 Coda，在 Harness/Work/Science 内分别触发各自的新建动作），不跨页跳回 Bot。
- **输入框**：bot 的输入框默认是一横条（单行 48px），高度随内容增长，最高 `50vh`，不能拖动调高。从左到右是模型图标、输入区、思考滑块触发胶囊（`thinkingSlider.vue`，Bot、Work、Harness 与 Science 四端共用：点击无额外底板并默认居中对齐按键弹出紧凑横向胶囊滑块，打开后固定位置不随按钮宽度变化或滑块拖动移动，去掉「默认」项、思考程度内嵌在滑块内且拖动带每档机械卡扣吸附、紧绷微拉蓄力与过界清脆脱扣回弹手感；滑至模型最高档思考档位时整条胶囊展示 4×4 有序 Bayer 像素矩阵虹彩扫光与边缘微光动画）、上下文用量、权限模式、发送。模型图标在指向或聚焦时向右展开显示当前模型，点击打开选择弹层并可直接输入关键词搜索及联想模型（`lib/modelSearch.ts`：支持按模型名称、模型 ID、厂商分类、常见中英文别名、能力词与首字母缩写实时联想排序并高亮匹配片段，按 `Tab` 补全词根、回车直接选中；移动端半屏选择面板顶部同样提供搜索栏）；展开时盖在输入区上，不挤动文字。指向弹层里的模型时，旁边的详情卡（`modelPopover.vue`）在原有的能力、分组与价格之外（长上下文另计价时不单列一组，而是在对应价格后加“长 2x”这样的倍数胶囊，`buildModelPricingRows(pricing, { mergeLongContext: true, hideGroupRatio: true })`；模型所属分组的倍率显示在下拉列表每行右侧，详情卡里不再列出），还可直接调：思考强度（档位依次取：手动声明 → 上游模型列表的声明 → 官方目录 → 通用档位 低 / 中 / 高。手动声明是模型目录 specs 或自定义供应商配置里的 `reasoningLevels`；上游声明是自定义供应商 `/v1/models` 条目里的 `reasoning_levels`、`supported_reasoning_levels` 等，由 `@coda/providers/compat` 的 `parseUpstreamReasoningLevels()` 解析，桌面端按供应商在内存缓存 10 分钟；官方目录是内置官方供应商模型表按模型 ID 精确匹配。另有“默认”即不带推理参数；只有“关闭”时显示不支持调节；`ultra` 显示为“极致”，原样发给上游，交给内核时按 `max` 处理）、上下文与最大输出两个滑动条（按 1K 步进，最高为模型上限，拖到上限即为未设置；上下文上限依次取：模型目录 specs 或自定义供应商配置里的 `contextWindow` → 官方目录里该模型的 `contextWindow` → 通用默认 256K；最大输出依次取：自定义供应商配置里的 `maxOutputTokens` → 官方目录里该模型的 `maxTokens` → 模型目录声明的默认输出 `defaultMaxTokens`（自定义供应商为通用默认 32K）。网关仍把账号模型的 `max_tokens` 截在 `defaultMaxTokens × 4` 以内）。在非当前模型的卡上调整会先换成该模型。三项随每轮请求交给服务端，服务端按模型声明校验档位、把两个上限截在模型上限内，并写进会话的 `codaReasoning` 记录，重开对话时还原；已有 Coda 卡片的手动修改另经上文「卡片模型即时保存」立即落盘，发送消息不再是保存的前提。上下文上限决定自动压缩的阈值与用量分母，最大输出即请求的 `max_tokens`。没有附件按钮，附件仍可粘贴或拖入。Work 的输入框保留模型选择、附件按钮、拖动调高与右侧共享思考滑块；Harness 采用底部居中可收起辉光浮岛（默认折叠胶囊，点击、敲空格或有草稿展开为单行底栏：左侧 `+` 弹层收纳附件/`@`/`/` 紧邻窄宽自动图标化的模型选择框，右侧依次为共享思考滑块、上下文用量、权限模式盾牌、语音与发送钮，高度随内容自动伸缩并封顶内部滚动）。
- **模型详情定位**：桌面侧边配置卡以当前模型行作为 `el-popover` 的虚拟锚点，挂载到当前选择器唯一的 `.el-popper` 外层容器内；由 Popper 处理左右翻转、视口边缘避让、滚动与尺寸变化，不再手工换算弹层相对坐标。卡内点选思考强度、拖动滑条仍属于模型下拉框内部操作。
- **模型选择的记忆**：重装和更新都不动数据目录与工作区，选择不会丢。每个会话用自己最后一条 `model_change` 记录的模型（回复里记的是发给上游的模型名，自定义供应商的模型对不上可选列表，不作依据）；主人亲手选的模型与思考强度同时存到应用设置 `botLastModel`，所有 Coda 共用，新建 Coda、还没选过模型的会话（如默认 Coda）和会话模型已不可用时沿用，再不可用才取第一个可用模型。Coda Bot 在 Magpie 中连接期间，Magpie Agents 页为它选的模型优先作为这个默认；主人在输入框选的 `custom:magpie:*` 模型只记进会话、不写入 `botLastModel`，断开后默认回到 `botLastModel`，规则见 [`mediaCompatibilityLayer.md`](./mediaCompatibilityLayer.md) 的 Magpie 桥接段落。替换只改输入框，发送后才写进会话；模型列表暂时不全时（网关未就绪、登录未恢复）被换掉的模型回到列表就换回，主人亲手选过则不再换回。
- **输入历史**：Coda 输入框为空时按上方向键回填本会话主人上一条亲自发送的文字消息（不含其他 bot、主持或例行任务转来的消息，相邻重复只算一条），继续按上下键前后翻看，翻过最新一条回到空白；回填内容被改动后方向键恢复为移动光标。有文字、提及、输入法组合中、按着修饰键、正在编辑重发或输入框锁定时不触发。回填多行消息时上下键用于翻看，要在其中换行移动光标需先改动内容。Work 的输入框不提供。
- **回复中追加**：bot 回复进行中输入框仍可输入；有文字时发送键变为「追加消息」（回车同样追加），清空后恢复为停止。追加的文字以同一 `/api/bot` 接口带 `append: true` 发出（不重复构建工具与身份配置，也不重新解析模型：追加不用页面选的模型，Magpie 模型暂时不可用时也不会被拒），`run()` 把它排进正在进行的回复（含启动准备与上下文压缩阶段）并只回 `accepted`，正等主人答卡或不是主人发起时拒绝（不另起一轮），页面把文字退回输入框，在当前步骤（工具调用或这段输出）结束后送达模型；回复已结束时服务端回错误码 `ENDED`（上一轮还在收尾时先等它彻底结束），页面不报错，把这条追加改作新消息发出，等新一轮在服务端登记后再处理排在后面的追加，后面的就排进这条新回复（单独传话另起的是独立回合、不能追加，等它整轮结束再处理后面的）；改发前要等本页正在接收的回复结束（最多 10 秒），等待或改发途中主人点停止就不再发出，新一轮在服务端登记前失败或被停止时文字与发送对象照常退回输入框；发送或追加失败、没写进会话的主人消息标着失败留在列表末尾，页面刷新不刷掉；主人的新消息遇到上一轮正在收尾时同样等它结束再开新一轮，不再报“正在准备或结束回复”。还没送到模型的追加暂存在宿主插话队列（`crates/codaRuntime/src/steering.rs`，含准备阶段的本地队列），送达后才写进会话；送达时经原回复流的 `userMessage` 插在当前回复之后，接着开始新的回复气泡。已接收的追加消息立即记入本轮主人原话，之后的授权复核据此判断。限制：只能追加文字（附件、提及与重发要等回复结束）；等主人回答提问或授权卡时先答卡，不能追加（授权后工具仍在执行时可以追加）；同一步内连续追加多条时在当前步骤结束后一并送达模型，不同步骤追加的各接一段回复；停止回复时尚未送达的追加消息照常保存在会话里。工作区内置 Agent 的主会话仍须等回复完成（子会话原本就可追加）。
- **昨日用量**（`components/bot/dailyUsage.vue`）：每天零点或当天首次打开 Coda、且昨天有用量时，右上角出现「昨日用量」胶囊（关闭只对当天生效，记在本设备）。点开后卡牌栏沉下换成打印口，伴着合成的走纸声吐出一张白色小票（`usageReceipt.vue`，内容来自 `receiptView.ts`）：按厂商列出各模型的请求次数与 Token，金额以美元显示，最后用小字写合多少积分（按 1 积分 = 1 美元）。出完纸可点一下或向上拖动撕下，1 秒无操作自动撕下；撕下的小票飞到屏幕正中，落定后底下出现「分享」，把小票画成带背景的图片（`receiptImage.ts`：Coda 线稿字符画背景、推特头图同款圆形 LOGO 与 Coda Bot 字样）经 `saveFile` 保存。在任意 Coda 对话里发送「打印我今天的用量小票」（允许前后空格与句末标点）也走同一套效果，打印今天到目前为止的用量：口令经对话作用域的 `command`（`components/agent/scope.ts`，Coda 页传给 `dailyUsage` 的 `runCommand`）在页面里处理，不发给模型、不进会话记录；编辑消息、单独传话、带附件或提及时照常发送；小票正在打印或展示时只提示不重复打印。撕下居中后，分享按钮下方用小字说明这句口令。只统计经本机发起的文本模型调用，不含媒体生成与功能上线前的用量。安卓 `mobileStage` 挂载同一个 `dailyUsage` 组件并在作用域里提供同一个 `command`：胶囊放在顶栏下方右侧，打开设置或详情弹层时 `covered`（正在打印或展示的小票一并收起），打印期间收起底部卡牌带、打印口占满宽度；系统返回键先收起小票再处理弹层；安卓单 Rust 宿主（`crates/codaRuntime/src/mobile/`）的接口白名单精确放行 `/api/usage/daily`；触屏输入时 Enter 是换行，口令要点发送按钮发出。手机连接电脑（接力或设备互联）时按共享设备规则读不到电脑的用量，胶囊不出现，口令只提示拒绝原因。
- **用户按钮**：Coda 页与 Work 首页左下角、一级入口栏正上方（没有可用模块时贴底），显示账号 ID 名称（username）的首字（账号资料没有头像字段；未登录或读不到账号时显示人形图标）。点击打开弹层，从上到下：积分（左侧为账号 ID 名称，不显示分组；右侧为实时剩余额度，截断保留一位小数，窗口宽度放得下三位整数加一位小数，更长时在窗口内来回滑动，完整数值与单位在悬停提示里；`quota` 为空时显示“站点未提供”，点击前往充值）、互联（本机与安卓打开设备互联，线上 Web 打开接力）、支持（指向即在右侧展开：群聊（再向右展开 QQ 群二维码）、文档、关于；触屏点击展开）、反馈（打开反馈弹窗，见下条）、设置、切换用户（未登录时为“登录”，打开与 Work 首页相同的账号登录弹窗）、退出登录。用户按钮与一级入口栏同样是无色玻璃底。线上 Web 没有积分、切换用户与退出登录，改为“账号”；接力页面没有互联、切换用户与退出登录，改为“断开接力”。有新版本时用户按钮上方出现云端下载更新按钮、设置关于分类显示圆点，点击左下角更新按钮直接打开与「设置 → 关于」共用的版本更新弹窗（`desktopUpdateDialog.vue`）。
- **问题反馈**（`lib/feedback.ts`，收集端见 `apps/feedback/readme.md`）：页面运行中把错误、警告、`/api` 失败请求、错误提示和页面切换脱敏后记在本机内存（最多 200 条，关闭页面即丢弃），只在主人点「提交反馈」时随反馈发出，不带账号信息。未捕获的异常、未处理的 Promise 拒绝、Vue 组件错误和本机 `/api` 的 5xx（502/503/504 除外）在右上角弹出「Oops！Coda 遇到了些问题」通知，点「报告给开发者」打开附带这次错误的反馈弹窗；4xx、普通错误提示、取消与中止只记日志。同一错误一个会话只弹一次，通知或弹窗已打开时不再弹，关掉 3 次后本会话不再弹；12 秒后自动收起。用户菜单的「反馈」打开不带错误的同一弹窗。反馈支持添加最多 4 张图片（支持点击添加、拖入图片、在弹窗内直接按快捷键从剪贴板粘贴图片或点击「粘贴图片」按钮读取剪贴板，客户端自动压缩至单张 ≤ 512 KB）。弹窗里可取消「附带运行日志」，可展开查看实际发送的完整内容（图片以尺寸与大小摘要展示），并明确说明描述、步骤与报错摘要脱敏后将由专用反馈账号公开同步至 GitHub Issue，截图与运行日志仅留存私有后台排查。提交成功后若已关联 GitHub Issue（200 `{ issueNumber, issueUrl }`，校验 `https://github.com/<owner>/<repo>/issues/<n>`），弹出可点击通知一键在浏览器打开对应 Issue（超时或限流返回 204 时提示已送达并转后台补同步）。本机客户端页面（桌面与 Android 本机模式）另把这些条目批量写进诊断日志 `/api/diagnostics/logs`；本机 `/api` 的 5xx 带响应头 `x-coda-request-id`，前端记录时附上「请求编号」，与后端日志对上；打开反馈弹窗时取一次 `/api/diagnostics/recent`（后端最近的 error / warn，主目录已换成 `~`），勾选「附带运行日志」时与前端条目按时间合并，消息前缀写来源（如 `[rust coda_runtime::memory::vector]`、`[worker:docExtract stderr]`）。上次没有正常退出（崩溃、强杀或断电）时启动后弹一次「Coda 上次没有正常退出」通知，同样可直接报告。诊断日志的保留、导出、清空与详细日志在设置「隐私 → 诊断日志」，设计见 `docs/diagnosticLogDesign.md`。限制：只观察宿主自身 `toast.error`（`reportError !== false`），节点插件里各自打包的提示不计入；脱敏按常见写法匹配，含空格的路径只截到空格前。
- **多选卡牌**：按住 Shift 点牌逐张选中或取消，不改变当前对话。拖动一张已选中的牌时，选中的牌一起移动（拖影显示张数），可以合成分组、加入或移出分组，或拖到新建页作为群聊成员（群聊只收单个 Coda）。在选中的牌上右键打开批量菜单：移到分组、新建分组、移出分组、删除；删除时正在回复的会被拒绝，其余照常删除并提示未删除的数量。不按 Shift 点牌、点到牌以外或按 `Esc` 取消选择。分组本身不能多选，展开后可选其中的成员。
- **切换对话**：点一张牌直接切到它的对话，没有展开或加载动画。当前对话的牌浮在牌堆之上，下方有指示条；再点当前对话的牌，或在任意牌上右键、安卓长按打开菜单（右键不切换当前对话）：详情、重命名、绑定/更换/解绑工作区（单个 Coda）、移动到分组（悬停右侧子菜单选择目标分组）、新建分组、移出分组、删除（更换头像与例行任务管理收口到「详情」内）。重命名不弹窗，直接在牌的名称处输入，回车或点到别处保存，`Esc` 放弃。上次对话的 bot 记在本页的本地存储，下次进入直接打开；没有记录（例如桌面重启后）时打开最近活跃的那个。正在运行回复、待回答授权/问题卡或输入框留有未发送草稿的对话保留到页面关闭，其余空闲对话按最近使用保留热实例（桌面最多 6 个、安卓最多 4 个，不重排已挂载 DOM 以保留原滚动位置）；开场白（`/api/bot/intro`）仅在当前激活可见的空会话中单路串行生成（30 秒超时），切离或发消息时立即中止释放连接。
- **分组与拖动排列**：分组是一叠圆角牌（牌背与卡面同样圆角），点开后成员从它后面依次滑出，正在对话的 bot 所在分组自动展开。鼠标或触控笔把一张牌拖到另一张牌中间即合成新分组，拖到分组或分组成员中间即加入，拖到牌两侧或牌间空隙即调整排列顺序（整叠分组以及展开分组内的成员同样可拖动排列，顺序保存在 `bots.json`），从展开的分组拖到外面即移出；拖到卡牌栏两端会继续滚动，`Esc` 取消拖动。触屏不做拖动（与横向滑动冲突），改用长按菜单。分组的右键菜单可重命名（同样在牌上就地输入）或解散。
- **思考进度**：bot 的思考不进消息流，也不能展开，也不在输入框上方展示思考链正文。回复进行中，桌面端在输入框上方左侧（左右分别与输入框行内最靠边控件对齐，移动端保留在模型栏右侧并与行内右端控件对齐）显示一行状态进度（`botProgress.vue` + `pixelStatusIcon.vue`）：左侧为 5 组 5×5 像素矩阵动画图标（按阶段自动切换为紫晶形变 `thinking`、天蓝雷达扫描 `searching`、暖金打字稿 `writing`、青绿外圈彗星 `running`、粉红逐笔问号 `asking`，浅/深色双模式配色），紧接简洁状态文案（如「正在思考…」「正在搜索网页…」「正在回复…」「正在运行命令…」「等你授权…」），回合结束后淡出。当回合达到长任务阈值（累计工具调用满 3 步或耗时满 15 秒，之后每满 6 步或每过 30 秒）时，`createProgressTracker()` 仍按运行时规则生成进度提醒（若执行满 5 步或 45 秒仍未建立 `todoPlan`，一次性提示补建规划列表），并以 `codaToolProgressNote` 记录在当前会话分支中。进度行右侧在长任务或存在 `todoPlan` 时显示 `规划 X/Y · 第 N 步 · 已耗时`。这一行的高度常驻，出现或消失时版面不跳动；进行中有一道明暗高光从左向右扫过文字，减弱动效时展示静态像素关键帧并停止扫光。harness 仍是可展开的思考块和工具行。
- **工具调用、任务规划卡片与居中提醒折叠**：bot 的工具调用都进消息流。有自己界面的工具保留界面（授权卡、打开 Work 的卡片、提问表单、模型选择卡、目标 Coda 选择卡、超长/难任务的 TODO 规划卡 `botTodoCard.vue`——同一轮多次调用 `todoPlan` 只在首次出现位置原位更新同一张规划卡片，展示完成计数、`scaleX` 进度条与各项状态并支持点击折叠/展开），其余与协作工具、`codaNotice` 提示条一样显示为居中的一行状态（`botToolLine.vue`，如“查看了其他 Coda”“运行了命令 ls”），文案由 `botToolLabels.ts` 按工具拼出（`generateMusic` 按 `input.op` 显示对应音乐操作名称），行尾带路径、命令、搜索词或网址；`bash` 运行中实时附带终端最新一行输出并可点开查看实时输出（完成后自动收起），`messageBot` 运行中实时同步对方 Coda 的阶段摘要与当前工具状态，单个工具持续运行满 5 秒后在行尾显示已耗时（完成后隐去）；失败的行可展开看错误。没登记的工具显示“调用了 工具名”。当对话内连续出现超过 3 条居中提醒（含同轮连续居中工具行或相邻连续的纯居中提醒消息）时，默认折叠为一个居中胶囊按钮（显示条数与最新状态摘要），点击后展开全部提醒并可再次点击收起。
- **消息动画与滚动**（`conversation/messageMotion.ts`）：动效曲线为弹簧（`--uiEaseSpring`，带初速度、回弹约 5%，`--uiDurationSpring` 560ms）与指数减速（`--uiEaseOutExpo`），减弱动效时时长归零。
  - 本页发出的消息（含回复中追加的）无论停在哪都滚到底，气泡从输入框弹出、缩放飞到自己的位置。
  - 停在底部时内容变高（新消息、流式输出），本帧内直接贴底，再让整块消息以位移动画从原位置平滑顶上去；连续增长时从当前位置接着走。动画作用在行外的轨道 `messageTrack` 上，外层 `overflow: clip`，否则位移会计入滚动高度、滚动追着位移走。往上滚哪怕一点（在底部附近也算）即停止跟随，触控板慢慢上滑时不会被流式增长一次次拽回；往下滚回底部附近或点“回到最新消息”恢复，跳到底部途中向下的滚动不算离开。Coda Harness 的内置内核会话共用这套逻辑。
  - 其他新到的消息（转达、例行任务、上报）弹入，时间分隔淡入，操作按钮稍后淡入；回复进行中每段内容（工具行、分段气泡、卡片）各自弹入，流式输出到达新段落时自动弹出下一个独立会话气泡（批量到达时按间隔错峰弹出），工具行状态变化时图标弹一下、失败时整行一晃，运行中的动作文案有明暗扫过；展开的错误详情、开场的招呼与推荐（逐条错开）、“回到最新消息”按钮也都有入场与按压反馈。输入框上方的进度每换一句，旧的上移淡出、新的从下方弹入。
  - 是否算新消息按显示条数增长判断，打开对话、滚动重新挂载、回复结束换成服务端消息都不播放。滚到底部两种对话都生效，动效只在 Coda 播放。
  - 首次打开旧会话时，消息轨道保留布局但暂不显示，在实际视口内同步测量末尾虚拟行并直接定位；末行已挂载、行高与缓存一致且滚动确已到底后才显示内容并启用动效，不用一次 `nextTick` 判定完成。初始化期间切换会话会取消旧定位回调，再次进入继续定位；已经打开过的会话保留原滚动位置。
- **输入区盖住内容**：Coda 的进度行与输入框是一块不透明的输入区（`conversation.vue` 的 `composerDock`），消息流延伸到它下面，内容滚到这里由它的顶边直接盖住，不另加渐变遮罩；消息流末尾留出输入区的实际高度（多行输入时随之变化），最新消息仍停在输入区上方，“回到最新消息”按钮也随之上移。
- **只显示最终回复与超 2 分钟低频阶段回复**：常规（2 分钟内完成的）一轮回复里，最后一次工具调用之前的正文都算干活过程（有的模型在关闭思考时会把推理写进正文），不进消息流，复制也只复制最终回复，会话文件里仍完整保存（`messageList.vue` 的 `finalTexts()`）；回复结束时最后一次工具调用后没有正文，就显示最后一段正文。当 Coda 单聊、应用内群聊（含群主持、成员交接与单独 `@` 传话）或 QQ 连接器对话/群聊中一轮回复耗时超过 2 分钟（120 秒）仍未完整完成时，运行时按至少 2 分钟（120 秒）的最小冷却间隔将除思考链（`thinking` 块与 `<think>` 标签）以外的最新单条简短状态回复（`codaStatusReply` / `statusReply` 事件）发送到对话中，且仅在满足发送冷却窗口时引导模型写一句简短状态进展，避免每步刷屏；若首次满 2 分钟时模型尚未产出任何非思考链文本（如长耗时工具执行中），则先发一条基于当前客观动作的简短状态回复。系统提示词同时要求推理不写进正文、最终回复先给结论再分段（`packages/bot` 的“回复只写结论”）。同一段正文里混着推理和结论时前端无法拆分，只能靠提示词约束；服务端只兜底一种可识别的情况：上游反代没拆 `thinking` 块、把思考拼在 `text` 块开头（前置 `<think>` / `<thinking>` / `<thought>` 标签、孤立闭合标签或 Gemini Antigravity 的 `vet_context:` 草稿前缀）时，按 `@coda/bot` 的 `splitThinkingChain()` 同一规则拆成独立的思考块：Rust 宿主在单次生成（`crates/codaRuntime/src/routes/ai/generate.rs`）与 Science 模型桥（`crates/codaRuntime/src/science/modelBridge.rs`）中拆分，QQ 出站（`plugins/background/qqOfficial.rs`）另去掉 `<think>` 块。QQ 后台回合跟随 Coda 会话模型时沿用会话的思考档位；没有显式档位且模型声明支持推理或属于已知自带思考的系列时，自动用最低档位（`minimal` / `low`），上游因推理参数返回 4xx 时去掉档位重试一次。
- **定位条音乐律动**：Tauri 桌面暂未接入系统混音抓取，`GET /api/desktop/musicPulse` 返回 409 不可用；前端 `hostCapabilities.musicPulse` 暂设为 `false` 以隐藏开关并跳过订阅。
- 对话中 bot 的回复按自然段拆分为多条独立会话气泡依次弹出（`botReplyBubbles.ts`：识别空行分段与分隔线，保持标题与正文、冒号引导句与后续列表/代码块/表格、松散列表、围栏代码与公式块的完整性，并共享引用式链接/图片定义；流式回复时前序已完成气泡锁定静态态，仅当前末尾气泡流式展开，裸语法前缀未产生可见文字前不弹空气泡；底层会话记录、复制与删除仍归属同一轮回复，群聊成员回复同样按段分泡且首泡带成员署名）；相隔超过 10 分钟的消息之间显示时间；转达与例行任务的消息标明来源，不能编辑；单聊中的协作工具只显示一行状态（`messageBot` 仅提取显式阶段标题与工具动作，可展开看发出与回复的内容），群聊里成员调用运行期间及无回复正文完成时不在底部占位显示对话气泡（实时状态由输入框上方的 `botProgress.vue` 展示），待产出回复正文或报错/中断时再以成员消息展示。
- 页面停在 Coda 且可见时每 4 秒轮询 `/api/bot/list`；发现某个 bot 有后台进展（例行任务、其他 bot 转达）且本页不在发送、编辑或删除时，重新读取该会话；本页一轮对话结束后也重新读取一次，只有成功换上服务端内容后才记为已看到，新建例行任务的默认模型随之跟随会话最近使用的模型。
- **链接打开与生成文件右键菜单**：对话回复里的外部链接（`http:`、`https:`、`mailto:`）渲染为真实链接并可直接点击用系统默认应用打开；指向工作区或本机路径的非媒体文件链接渲染为可点击的本地文件链接（桌面端与本机开发页面经 `POST /api/workspaces/files/open` 调用系统默认应用直接打开，只放行白名单内的文档与媒体扩展名，目标必须是普通文件并拒绝符号链接与带 POSIX 可执行位的文件，`.exe`/`.sh`/`.py`/`.app` 等可执行与脚本后缀一律拦截；移动端或远程环境回退为下载），指向图片、视频、音频的相对或工作区路径链接渲染为 `workspaceMedia.vue` 预览或播放器。对话内生成与引用的文件（回复中的本地文件链接、内嵌图片与音视频预览、文件类工具状态行 `botToolLine.vue`、聊天附件及详情面板「资料库」）统一支持右键菜单「复制绝对路径」与「在文件夹中打开」（经 `POST /api/workspaces/files/reveal` 在系统文件管理器中定位选中）。详情页的资料库除附件和文件工具读写过的文件外，也列出媒体生成、图片下载及回复文件链接指向的产物，媒体文件点开即预览；音乐任务的产物不列入。图片与视频先在页面外解码或读出画面尺寸，再按最终比例一次放进对话（宽不超过容器与原始宽、高不超过 360px），不再“读取中 → 0 高 → 实际高度”连跳几次触发贴底与顶起动画；首次出现时只用透明度与缩放淡入。读过的尺寸按目录与路径记在页面内存里（最近 300 条），虚拟列表滚出再滚回重新挂载时先按原尺寸占位，行高不变。回复中每段内容的入场动画只动透明度与位移，不用 `filter` 模糊（大图和视频逐帧重画会掉帧）。
- 共享的 Agent 对话组件通过 `components/agent/scope.ts` 区分作用域：bot 作用域不提供节点提及、技能选择、媒体生成控制和关闭按钮，也不登记最近项目。
- 主动停止使用独立的 `cancelled` 状态，保留已经输出的内容，以普通状态文字「已停止生成」显示，不作为红色错误。历史读取根据内核写入历史的 `metadata.kernel.stopReason: "aborted"` 恢复该状态，不回显底层英文异常；真实错误继续显示错误提示。首段正文前停止的回复也保留状态行。
- Work 未选择工作台时仍可对话，请求省略 `canvas`；选中工作台后的下一轮再携带有效 ID 与工具上下文，服务端继续拒绝空 ID。
- Coda 页不提供 `canvas`，工作台调用另走 `workbenchCall`。打开 Work 的卡片：bot 本轮刚打开时直接跳转，历史记录中点「在 Work 中打开」。后台留着工作区时先回到它；打开时当前在其他工程的工作区则先离开（由离开守卫保存并释放占用），再按首页同样的规则打开工程（含单端占用确认，取消时不回到原工作区编辑），最后由该工程的 Agent 面板重新读取并打开对应会话。

图片与媒体预览的监听按目录、路径、流式状态和实际工作区身份逐项比较；Coda 列表每 4 秒换入相同内容的对象时，不清空预览或释放其 Blob 地址，也不重新读取文件。只有这些实际值变化或组件卸载时才清理旧预览。流式输出引用式图片定义时，末尾尚未换行的定义保持加载状态，不在目录前缀阶段提前请求读取；流式期间若图片读取报错，流式结束时自动复核重读，底层 `<img>` 解码失败也会转为明确错误提示而非持续转圈。本地路径解析统一将 `~/.coda/...` 映射到实际 Coda 顶层目录（兼容 Windows 安装盘 `data\coda`），规范化大小写顶层目录名、Windows 盘符前缀、UNC 路径与绝对路径相对段，并在绑定工作区与顶层目录存在同名目录冲突（HTTP 400 `ENOTFILE`）时尝试备用目录；当同一条助手消息内前置生图/存图工具仅产出一张图片，而模型误将图片地址写成该图片所在的目录时，自动定位到该生成图片。工作区文件接口的 Blob / ArrayBuffer 错误体在不超过 64 KiB 时尝试解析 JSON，保留原 Axios 错误、HTTP 状态与业务错误码；无法解析时显示 HTTP 状态或连接失败，不再只显示笼统的图片保存失败。反馈日志在本机内存中记录同源 `/api` 的 fetch / XHR 连接失败与超时，主动取消不记为连接故障，不自动上报。

Coda 回复里的 Markdown 图片使用 `components/bot/chatImage.vue` 原生 `<dialog>` 预览（经 `<teleport to="body">` 挂载到顶层以脱离局部合成隔离）：复用已加载的 Blob 地址，不执行第三方预览的图片复制、强制布局和两阶段缩放。预览大图不加圆角；桌面端首次打开按原比例完整适配（宽不超过 88vw、高不超过 80dvh 扣除控制条且不超原图尺寸），手机与窄屏初始宽度自适应手机屏幕宽度（旋转 90° 后按旋转后的可见水平宽度自适应）；独立背景层使用 `--uiScrimStrong` 叠加高斯模糊 `blur(12px)`（`prefers-reduced-transparency: reduce` 时禁用模糊）。打开与关闭均播放 `Slow + OutExpo` 遮罩渐隐渐显与图片缩放展开/收起动画，关闭动画期间继续消费安卓返回键防止穿透关闭底层页面；非手势跟手状态下缩放、回中、旋转与翻转均带 `Slow + OutExpo` 阻尼过渡。所有缩放入口共用最小倍数限制 `1`（100% 适配尺寸），按钮、比例选择、滚轮及双指收拢缩小时偏移按比例自动向中心收敛，到达最小倍数时完全归零居中且禁止拖动平移；仅在放大（`zoom > 1`）后可在窗口内自由拖动。滚轮无需 Ctrl/Command，按鼠标所在位置为中心缩放，兼容像素、行与页三种滚轮单位；完整保留下载、水平/垂直翻转、左右旋转、放大/缩小与比例选择，控制条固定在窗口底部，关闭后重置变换。Work 的图片查看器保持原实现。

`components/workspaceMedia.vue` 的图片（含会话资料库与对话本地图片链接）同样复用 `chatImage.vue` 原生对话框放大查看，预览关闭按钮与底部控制条避开沉浸式安全区，双指捏合开始与结束时同步停止单指拖拽以防画面跳变。安卓系统返回键优先关闭已打开的原生图片预览，再处理模型面板、设置/详情弹层；关闭图片时不切换底层会话，预览变换沿用组件的关闭复位逻辑。

安卓端现已采用一屏卡牌舞台（`mobileStage.vue` + 底部横向吸附 `cardRail.vue`）取代旧列表/聊天页面栈与「创作」页，具体交互与原生语音桥见 [`mobileCodaDesign.md`](./mobileCodaDesign.md)。

移动端图片关闭时，图片向右退出，遮罩与控制条淡出；原生模态状态保留到退场结束。图片层直接拦截 Esc 的默认行为与冒泡，避免 Element Plus 在文档级处理同一次按键并关闭底层资料库等弹窗。生成授权卡结束等待时，无论是本端选择、另一端完成还是任务停止，都会清理模型下拉的定位监听和待执行动画帧。图片尺寸变化不做宽度过渡，交互动画仅使用 transform 与 opacity。

## 后续阶段

- 陪伴与主动性：推送通道与系统通知（例行任务结果目前只写进会话）、服务端推送替代页面轮询、每日分享。
- 连接器插件：继续完善真实平台兼容性与账号接入验证，平台长连接、配置界面和专属提示词留在所属工具插件内；群聊档位判定与群友印象在核心实现。
- 云端宿主：bot 常驻云端，经接力中继操作在线设备上的 harness。
