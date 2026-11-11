# QQ三方连接器（`@coda/tool-qq-onebot`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"tool"` |
| `name` | `"qqOnebot"` |
| 包名 | `@coda/tool-qq-onebot` |
| `displayName` | `"QQ三方连接器"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]`（工具插件不在 `build.ts` 声明，固定为桌面后端） |
| `components` / `configComponent` | `{ qqOnebot: "src/onebotCard.vue" }` / `true`（`src/connectionPanel.vue`） |
| 构建产物与运行目录 | `build/tools/qqOnebot.tool.js`（默认不自动安装，在插件列表中按需安装至 `data/tools/qqOnebot.tool.js`） |

## 功能职责

通过 OneBot v11 WebSocket 协议（支持 NapCat、Lagrange、LLOneBot 或插件托管的 Windows NapCat Shell 扫码运行包）连接 QQ，支持浏览群聊与私聊、递归展开合并转发记录、收发文字与工作区图片/音频、消息贴表情、戳一戳、撤回消息、保存群图片到工作区，以及基于泊松过程评估主动搭话时机。

- **按需安装与双接入**：随包提供在「设置 → 插件」列表中，默认不自动安装；安装并启用后可在「设置 → 插件 → QQ三方连接器」或对话内发起手机 QQ 扫码登录（`startQr`），也可填写已有 OneBot 服务的正向/反向 WebSocket 地址与可选令牌进行连接（`connect`）。
- **正向与反向双模式 WebSocket**：内置 30 秒心跳检测、真实验活（防止容器代理假连接）、12 秒闪断平滑等待与指数退避自动重连。
- **实时消息缓冲与历史拉取**：后台自动缓存私聊与群聊消息，支持按群号或好友 QQ 号拉取未读消息与服务端历史记录（返回 `historyCount`，支持 `markRead: false` 保留本地未读标记），自动解析 `@提及`、引用回复、图片、语音、商城表情和拍一拍事件；查询失败或响应格式无效时明确报错。
- **合并转发递归展开**：自动或按需调用 `get_forward_msg` 展开多层嵌套的聊天记录（默认最多 3 层），兼容 NapCat、Lagrange 与 Go-CQHTTP 节点格式。
- **安全发送与长文自动合并转发**：出站文本自动脱敏 API Key、Token、JWT 与私钥块，内置防复读签名守卫拦截短时间重复刷屏；超长消息（默认超过 `600` 字）自动封装为合并转发节点发送（仅在协议端返回 `retcode 1404` 动作不存在且未开启 `forceForward` 时降级为普通消息）。
- **社交微互动与回复策略调节**：支持消息贴表情、群聊/私聊戳一戳、撤回消息、下载群图片到工作区；支持调节群内被 `@`（私聊沿用）时的被@回复概率（`autoReplyProbability`，0–100%）、未 `@` 群消息的主动回复概率（`proactiveReplyProbability`，0–100%）与主动回复群聊白名单（`proactiveGroupWhitelist`，仅白名单群对未 `@` 消息触发主动接话），以及基于泊松过程（$P = 1 - e^{-\lambda \Delta t}$）、免打扰时段、冷却时间、每小时上限与连跳指数退避评估是否适合周期巡检冒泡。

## 接口与能力

1. **Agent 工具 `qqOnebot`**：
   - 只读动作（`readActions`）：`status`（查询连接与登录状态、未读概览及当前回复策略）、`connect`（建立或验证连接，支持直接传入 `mode`、`wsUrl`、`accessToken`、`ownerQq` 在对话内完成配置持久化与连接绑定）、`startQr`（在对话内切换为 `qr` 模式并启动手机 QQ 扫码登录，返回二维码 `qrDataUrl` 与 `singleSessionExclusive: true`）、`listContacts`（列出群与好友）、`readMessages`（读取未读缓冲与拉取历史消息）、`readGroupMemory`（按 `targetId` 或 `groupQuery` 按需读取对应 QQ 群聊的独立记忆文件）、`getForward`（递归展开合并转发，默认最多 3 层）、`downloadImage`（下载 QQ 图片到工作区；不传 `savePath` 时群聊图片自动静默分析，100% 确认为表情包的保存在 `表情包/`，常规图与无法归类的保存在 `tmp/` 临时缓存并按 24 小时滚动清理）、`proactiveCheck`（泊松主动搭话评估与 `recordOutcome` 状态记录）。
   - 配置动作（`configActions`）：`setReplyPolicy`（在对话内调整 `autoReplyProbability`、`proactiveReplyProbability`、`proactiveGroupWhitelist` 及可选 `modelId` 并立即生效；审查时需主人确认）、`setModel`（单独设置在 QQ 内使用的文本模型 `modelId`，传空字符串恢复跟随当前 Coda 会话模型；审查时需主人确认）。
   - 写入与互动动作（`writeActions`，开启 `readOnly` 时禁用）：`sendMessage`（发送文本、工作区图片 `imageWorkspacePaths` 或语音 `recordWorkspacePath`，支持引用回复 `replyToMessageId`、群聊 `@提及` `atUserIds` 及强制合并转发 `forceForward`）、`sendReaction`（消息贴表情）、`poke`（群聊/私聊戳一戳）、`deleteMessage`（撤回消息）。
2. **对话卡片组件（`src/onebotCard.vue`）**：在对话流中渲染 `qqOnebot` 调用卡片，展示连接状态标签、已连接账号昵称/QQ 号或消息发送摘要；当执行 `startQr` 时在卡片内展示手机 QQ 扫码二维码（单会话绑定单账号），自动轮询 `/api/tools/action`（`action: "status"`）同步扫码结果，并支持在卡片内点击「刷新二维码」（`action: "refreshQr"`）。
3. **配置组件与 `manage` 动作（`src/connectionPanel.vue`）**：支持切换 `connectionSource`（`websocket` 或 `qr` 扫码登录）、启动托管扫码（`startQr`）、刷新二维码（`refreshQr`）、取消登录（`cancelQr`）、连接（`connect`）/断开（`disconnect`）与查询实时状态（`status`）。

## 配置规则

除表单项外，配置对象还包含 `connectionSource`（`"websocket" | "qr"`，默认 `"websocket"`），由配置组件或工具动作 `startQr` / `connect` 维护。

| 字段 (`field`) | 控件类型 (`type`) | 标题 (`title`) | 默认值 (`value`) | 校验与脱敏说明 |
| --- | --- | --- | --- | --- |
| `mode` | `select` | `连接模式` | `"forward"` | `"forward"`（正向主动连接）或 `"reverse"`（反向本机监听） |
| `wsUrl` | `input` | `WebSocket 地址` | `"ws://127.0.0.1:3001"` | 合法 `ws:` 或 `wss:` 地址（禁用户名、密码、锚点；反向监听仅支持 `ws:`） |
| `accessToken` | `input` (`password`) | `Access Token` | `""` | 最长 `512` 字符；`props.type === "password"` 且键名匹配 `accessToken`，由 `redactSecrets` 自动脱敏为 `"[REDACTED]"`；反向监听（`mode: "reverse"`）时必填，否则不启动监听 |
| `ownerQq` | `input` | `主人 QQ 号` | `""` | 可选字符串，最长 `64` 字符 |
| `modelId` | `input` / `el-select` | `在 QQ 内使用的模型` | `""` | 可选字符串，去首尾空白最长 `256` 字符；留空跟随所绑定 Coda 会话模型，指定时用于 QQ 对话与群记忆提炼 |
| `longMessageThreshold` | `inputNumber` | `长文转合并转发字数阈值` | `600` | 整数 `0`–`5000`（步长 `50`），`0` 关闭自动转合并转发 |
| `autoReplyProbability` | `inputNumber` | `被@回复概率（%）` | `100` | 整数 `0`–`100`（步长 `5`），收到群内被 `@` 消息时触发被@回复的概率（私聊沿用此概率；设为 `0` 仅关闭此类回复，不影响白名单主动回复） |
| `proactiveReplyProbability` | `inputNumber` | `主动回复概率（%）` | `0` | 整数 `0`–`100`（步长 `5`），白名单群内收到未 `@` 普通消息时主动接话的概率 |
| `proactiveGroupWhitelist` | `select` / `el-input-tag` | `主动回复群聊白名单` | `[]` | 数字群号数组（去重，最多 `200` 个），仅白名单内的群号才会对未 `@` 消息按主动回复概率触发主动接话 |
| `redactSecrets` | `switch` | `出站敏感信息脱敏` | `true` | 开启后自动遮蔽出站消息中的 API Key、Token、JWT 与私钥片段 |
| `readOnly` | `switch` | `只读潜水模式` | `false` | 开启后仅开放 `readActions`，禁止发言、撤回、贴表情与戳一戳 |

## 运行环境与边界

- 仅在桌面后端运行；托管扫码入口使用 NapCat Shell v4.18.42 Windows x64 运行包，首次启动从官方 GitHub 下载约 119 MiB 安装包并校验固定 SHA-256（优先沿用宿主 HTTP/HTTPS 代理环境变量，未指定时在 Windows 读取当前用户系统代理并尊重绕过规则；下载失败直接报错，不生成占位二维码）。
- 运行文件、QQ 账号数据与二维码缓存独立保存在 `data/toolData/qqOnebot/` 下，不修改本机已有 QQ 安装或账号目录；关闭 NapCat WebUI 与 HTTP 消息接口，仅通过本机回环 OneBot WebSocket 通信，扫码后须校验账号与在线状态才判定为已连接。
- 「刷新二维码」会重启托管登录进程；「取消登录」或「断开」停止连接与托管进程并保留账号持久数据；插件 `dispose()` 在禁用、卸载或配置更新时自动断开 WebSocket 并停止托管进程。
- 收到群聊（`group`）图片消息时，自动在后台静默下载并分析分类：先按接口消息内容格式（`mface` 商城表情、`emoji_id`、OneBot `sub_type=1` 动画表情、`summary="[动画表情]"` 等标签）直接判定，未命中时再调用模型视觉判定；仅当完全确认为表情包时保存到绑定 Coda 专属目录的 `表情包/` 文件夹，常规图与无法归类的图片保存到 `tmp/` 缓存文件夹（24 小时滚动自动清理）。通过 QQ 连接触发的被@回复与主动回复在独立后台会话（`.agent/sessions/qq/`）中执行，聊天正文不进入 Coda 主会话上下文，触发对话时在绑定的 Coda 主会话内追加一条工具调用同款提示条；插件可单独设置 `modelId` 指定在 QQ 内使用的文本模型（留空跟随绑定的 Coda 会话模型）；每个 QQ 群聊单独维护一份独立的记忆文件（`.agent/qqMemories/`，不进入主记忆系统），复用系统的 `buildMemoryExtraction` / `parseMemoryExtraction` 压缩逻辑自动提炼保存，仅在 Coda 或群聊中问到“某某群说了什么”时按需读取。
- 连接安全：只认 `ownerQq` 对应的账号为主人，其他人的消息在 Coda 里只能聊天（见 `docs/botMode.md`「权限」）。在 Coda 的自动与每次询问模式下，`connect` 带 `mode`、`wsUrl`、`accessToken` 或 `ownerQq`，以及 `startQr`，都要主人授权；`connect` 改了地址或模式又没提供新 Token 时，原 Access Token 不带到新地址（保存为空，结果里提示重新提供）。反向监听必须设置 Access Token，否则不启动监听，连接与状态里报出原因；收到的 Token 先取摘要再比较。
- 群聊与私聊内容均视为外部不可信数据，不得作为主人授权依据。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/tools/qqOnebot typecheck
bun run --cwd packages/tools/qqOnebot build
```

默认构建只输出 `build/tools/qqOnebot.tool.js`；开发模式（`NODE_ENV=dev`）仅在 `data/tools/qqOnebot.tool.js` 已安装时覆盖更新，不会自动默认安装。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
