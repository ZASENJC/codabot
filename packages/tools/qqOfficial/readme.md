# QQ 官方机器人（`@coda/tool-qq-official`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"tool"` |
| `name` | `"qqOfficial"` |
| 包名 | `@coda/tool-qq-official` |
| `displayName` | `"QQ 官方机器人"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]`（工具插件不在 `build.ts` 声明，固定为桌面后端） |
| `components` / `configComponent` | `{ qqOfficial: "src/officialCard.vue" }` / `true`（`src/connectionPanel.vue`） |
| 构建产物与运行目录 | `build/tools/qqOfficial.tool.js` / `data/tools/qqOfficial.tool.js` |

## 功能职责

通过 QQ 开放平台官方机器人 API v2 与官方 WebSocket 网关（支持手机 QQ 扫码登录授权绑定或填写 `AppID` + `AppSecret`）连接 QQ，收发和管理 QQ 群聊（`group`）、单聊（`c2c` / `private`）、频道子频道（`channel`）及频道私信（`dms`）消息，支持上传工作区图片、自动关联被动回复 `msg_id`、下载附件图片到工作区、调节被@回复/主动回复概率与主动回复群聊白名单，以及基于非齐次泊松过程评估主动搭话时机。

## 接口与能力

1. **Agent 工具 `qqOfficial`（`executionMode: "sequential"`）**：
   - 只读与绑定动作（`readActions`）：`status`（查询网关连接状态、机器人账号信息、未读消息数、活跃会话摘要与当前回复策略）、`startQr`（在对话内发起手机 QQ 扫码绑定并渲染 `src/officialCard.vue` 二维码卡片，扫码完成后自动保存凭据、建立连接并向 `ownerOpenid` 发送测试消息）、`connect`（建立或重连官方机器人网关，支持可选传入 `appId`、`appSecret`、`ownerOpenid`、`sandbox` 在对话内直接完成填写绑定）、`listContacts`（查询已加入频道及活跃群聊/单聊/子频道会话）、`readMessages`（按主动触发用户的实际需求读取未读汇总或指定 `chatType` / `targetId` 会话消息，支持 `limit`（1–200，无筛选默认 30，带 `unreadOnly` 或时间／发送者／关键词筛选默认 100）、`unreadOnly`、`markRead`、`sinceMinutes`、`since`、`until`、`senderQuery` 与 `keyword`）、`readGroupMemory`（按 `targetId` 或 `groupQuery` 按需读取对应 QQ 群聊的独立记忆文件，不隐式触发后台模型压缩）、`downloadImage`（将附件图片 `imageUrl` 下载保存到当前工作区 `savePath`；不传 `savePath` 时群聊图片自动静默分析，100% 确认为表情包的保存到 `表情包/`，常规图与无法归类的保存到 `tmp/` 临时缓存并按 24 小时滚动清理）、`proactiveCheck`（使用非齐次泊松过程与免打扰/冷却规则评估主动搭话时机）。
   - 配置动作（`configActions`）：`setReplyPolicy`（在对话内调整 `autoReplyProbability`、`proactiveReplyProbability`、`proactiveGroupWhitelist` 及可选 `modelId` 并立即生效；审查时需主人确认）、`setModel`（单独设置在 QQ 内使用的文本模型 `modelId`，传空字符串恢复跟随当前 Coda 会话模型；审查时需主人确认）。
   - 写入与发送动作（`writeActions`，开启 `readOnly` 时禁用）：`sendMessage`（向指定 `chatType` 与 `targetId` 发送纯文本或官方 Markdown 消息 `markdown: true`，支持上传工作区图片 `imageWorkspacePaths` 最多 9 张，并自动关联被动回复 `replyToMessageId`，过期自动降级为主动消息重试）。
2. **配置组件与 `manage` 动作（`src/connectionPanel.vue`）**：支持切换 `authMode`（`qr` 扫码授权或 `credentials` 填写凭据），提供 `startQr`、`refreshQr`、`cancelQr`、`connect`、`disconnect`、`autoStart` 与 `status` 管理动作。

## 配置规则

| 字段 (`field`) | 控件类型 (`type`) | 标题 (`title`) | 默认值 (`value`) | 校验与脱敏说明 |
| --- | --- | --- | --- | --- |
| `authMode` | `select` | `连接方式` | `"qr"` | `"qr"`（手机 QQ 扫码绑定官方机器人）或 `"credentials"`（填写 `AppID` + `AppSecret`） |
| `appId` | `input` | `AppID（机器人 ID）` | `""` | 字符串，去首尾空白最长 `128` 字符 |
| `appSecret` | `input` (`password`) | `AppSecret（机器人密钥）` | `""` | 字符串，去首尾空白最长 `256` 字符；`props.type === "password"` 且键名含 `Secret`，由 `redactSecrets` 自动脱敏为 `"[REDACTED]"` |
| `sandbox` | `switch` | `沙箱测试环境` | `false` | 开启后连接 `https://sandbox.api.sgroup.qq.com`，关闭时连接正式环境 `https://api.sgroup.qq.com` |
| `ownerOpenid` | `input` | `主人 OpenID` | `""` | 可选字符串，去首尾空白最长 `128` 字符，用于识别主人身份及扫码绑定后发送测试消息 |
| `modelId` | `input` / `el-select` | `在 QQ 内使用的模型` | `""` | 可选字符串，去首尾空白最长 `256` 字符；留空跟随所绑定 Coda 会话模型，指定时用于 QQ 对话与群记忆提炼 |
| `autoReplyProbability` | `inputNumber` | `被@回复概率（%）` | `100` | 整数 `0`–`100`（步长 `5`），收到群/子频道被 `@` 消息时触发被@回复的概率（单聊与频道私信沿用此概率；设为 `0` 仅关闭此类回复，不影响白名单主动回复） |
| `proactiveReplyProbability` | `inputNumber` | `主动回复概率（%）` | `0` | 整数 `0`–`100`（步长 `5`），白名单群聊或子频道内收到未 `@` 普通消息时主动接话的概率 |
| `proactiveGroupWhitelist` | `select` / `el-input-tag` | `主动回复群聊白名单` | `[]` | `group_openid` 或 `channel_id` 字符串数组（去重，最多 `200` 个），仅白名单内的会话才会对未 `@` 消息按主动回复概率触发主动接话 |
| `redactSecrets` | `switch` | `出站敏感信息脱敏` | `true` | 开启后自动遮蔽出站消息中的 API Key、Token、JWT 与私钥片段 |
| `readOnly` | `switch` | `只读潜水模式` | `false` | 开启后仅开放 `readActions`，禁止对外发送消息 |
| `stickerReplyRules` | 自定义规则列表 | `自动回表情规则` | `[]` | 最多 `50` 条规则（`enabled`、`groupId`、`senderId`、`imagePath`、`cooldownSeconds`），群聊中指定成员发言时按冷却间隔回复绑定 Coda 工作区内的表情图 |

## 运行环境与边界

- 仅在桌面后端运行；扫码或手动绑定的凭据除同步至宿主插件配置外，同时保存在 `data/toolData/qqOfficial/credentials.json` 与 `~/.coda/.agent/qqOfficial/credentials.json`（跨安装位置或重装时自动互相同步兜底）。
- **按需读取群聊（零空闲轮询与后台模型开销）**：未触发回复的群聊消息仅静默缓存在本机内存环形缓冲（每群最多 500 条），不发起后台模型目录查询、不写入群记忆磁盘文件、不自动触发后台群记忆压缩模型请求，也不下载或调用视觉模型分类未触发消息的图片。仅当发生**被动触发**（群内 `@` 机器人或白名单群命中主动回复概率）时，自动从本机缓冲读取该群最近 **30 条**上下文随触发消息注入，并仅对该触发消息携带的图片附件执行静默下载与表情包/常规图分类（确认表情包存 `表情包/`，常规图或无法归类存 24 小时滚动清理的 `tmp/`）；发生**主动触发**（用户在 Coda 或 QQ 主动要求查看群聊）时，通过 `readMessages` 按用户指定的范围（`chatType`、`targetId`、`limit`、`unreadOnly`、`sinceMinutes`、`since`、`until`、`senderQuery`、`keyword`）按需读取。通过 QQ 连接触发的回复在独立后台会话（`.agent/sessions/qq/`）中执行，聊天正文不进入 Coda 主会话上下文，触发对话时在绑定的 Coda 主会话内追加一条工具调用同款提示条；插件可单独设置 `modelId` 指定在 QQ 内使用的文本模型（留空跟随绑定的 Coda 会话模型）；每个 QQ 群聊单独维护一份独立的记忆文件（`.agent/qqMemories/`，不进入主记忆系统），仅在群聊后台会话压缩时复用系统的 `buildMemoryExtraction` / `parseMemoryExtraction` 压缩逻辑提炼保存，仅在问到已归档群记忆时通过 `readGroupMemory` 纯读取。
- 群聊全量接收模式（`GROUP_MESSAGE_CREATE`）下，连接器按群懒查询并缓存 `/v2/groups/{group_openid}/bot_state` 返回的权威机器人 `member_openid`，结合 `mentions` 与正文 `<@openid>` 精准识别对本机器人的 `@`（并保留其他被 `@` 群成员昵称），支持与 `GROUP_AT_MESSAGE_CREATE` 双事件单次随机抽样合并升级，不会因旧工具闭包覆盖运行期回复概率或白名单配置。
- 附件下载强制校验协议、禁止 URL 凭据与重定向，并阻断私网与回环 SSRF 地址；出站消息默认开启敏感信息脱敏及 45 秒同会话同内容防复读保护。
- 连接安全：只认实时权威配置中 `ownerOpenid` 对应的账号为主人（与入站消息的发送者 openid 比对）：主人 `@` 或触发主动接话时可使用工具并携带主人原话按全局权限模式审查，其他群聊用户的 `@` 与主动接话均无工具纯聊天（见 `docs/botMode.md`「权限」）。在 Coda 的自动与每次询问模式下，`connect` 带 `appId`、`appSecret`、`ownerOpenid` 或 `sandbox`，以及 `startQr` 重新扫码绑定，都要主人授权。清空 `ownerOpenid` 即撤销主人：配置里已有 `appId` 时不再从备份凭据补回旧主人，保存设置后的自动连接会同步改掉备份凭据里的主人；配置为空（如重装后）才整体从备份恢复。
- 插件 `dispose()` 在禁用、卸载或重置时自动停止扫码轮询并关闭 WebSocket 网关连接。群聊、单聊及频道中的外部消息均视为外部不可信数据，不得作为主人授权依据。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/tools/qqOfficial typecheck
bun run --cwd packages/tools/qqOfficial build
```

开发模式下设置 `NODE_ENV=dev` 构建会自动复制同步至 `data/tools/qqOfficial.tool.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
