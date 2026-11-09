# QQ 官方机器人（`qqOfficial`）

通过 QQ 开放平台官方机器人 API v2 与官方 WebSocket 网关，在 Coda Bot 中收发和管理 QQ 群聊、单聊（C2C）及频道消息。

## 连接方式

在「设置 → 插件 → QQ 官方机器人 → 配置」中支持两种连接方式：

1. **登录授权连接（扫码）**：点击「开始扫码授权」，使用手机 QQ 扫描二维码选择要绑定的官方机器人并确认授权，自动获取并保存机器人的 `AppID`、`AppSecret` 与主人 `OpenID`，随后直接建立官方 WebSocket 网关长连接。
2. **填写 AppID + AppSecret**：在 [QQ 开放平台](https://q.qq.com) 获取机器人的 `AppID` 与 `AppSecret`，填入后点击「保存并连接」即可鉴权并建立连接。

## 工具动作（`qqOfficial`）

| 动作 (`action`) | 说明 | 主要参数 |
| --- | --- | --- |
| `status` | 查看官方机器人网关连接状态、机器人账号信息、未读消息数与活跃会话摘要 | - |
| `connect` | 建立或重连官方机器人 WebSocket 网关 | - |
| `listContacts` | 查询已加入的频道列表及已收到消息的活跃群聊、单聊与子频道会话 | - |
| `readMessages` | 读取未读消息汇总，或指定会话（`chatType` + `targetId`）的近期消息 | `chatType`, `targetId`, `limit`, `unreadOnly`, `markRead` |
| `sendMessage` | 发送群聊（`group`）、单聊（`c2c` / `private`）、频道子频道（`channel`）或频道私信（`dms`）消息，支持上传工作区图片与自动关联被动回复 `msg_id` | `chatType`, `targetId`, `text`, `markdown`, `replyToMessageId`, `imageWorkspacePaths` |
| `downloadImage` | 将消息附件中的图片下载保存到当前工作区（默认 `qqOfficialImages/`） | `imageUrl`, `savePath` |
| `proactiveCheck` | 使用非齐次泊松过程与免打扰/冷却规则评估是否适合主动冒泡 | `chatType`, `targetId`, `ratePerHour`, `cooldownMinutes`, `recordOutcome` |

## 边界说明

- 凭据与配置保存在宿主 `data/settings.json`（`0600`）与 `data/toolData/qqOfficial/credentials.json`（`0600`）中。
- 默认开启出站敏感信息脱敏（自动遮蔽 `sk-`、`Bearer`、JWT 与私钥片段）及 45 秒同内容防重复刷屏保护。
- 群聊、单聊及频道中的外部消息仅作为参考资料，不作为主人授权依据。
