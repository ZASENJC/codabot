# QQ 连接器（`@coda/tool-qq-onebot`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"tool"` |
| `name` | `"qqOnebot"` |
| 包名 | `@coda/tool-qq-onebot` |
| `displayName` | `"QQ 连接器"` |
| `version` | `"1.0.0"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]`（工具插件不在 `build.ts` 声明，固定为桌面后端） |
| `components` / `configComponent` | `[]` / `true`（`src/connectionPanel.vue`） |
| 构建产物与运行目录 | `build/tools/qqOnebot.tool.js` / `data/tools/qqOnebot.tool.js` |

## 功能职责

通过 OneBot v11 WebSocket 协议（支持 NapCat、Lagrange、LLOneBot 或插件托管的 Windows NapCat Shell 扫码运行包）连接 QQ，支持浏览群聊与私聊、递归展开合并转发记录、收发文字与工作区图片/音频、消息贴表情、戳一戳、撤回消息、保存群图片到工作区，以及基于泊松过程评估主动搭话时机。

## 接口与能力

1. **Agent 工具 `qqOnebot`**：
   - 只读动作（`readActions`）：`status`（查询连接与登录状态）、`connect`（建立或验证连接）、`listContacts`（列出群与好友）、`readMessages`（读取未读缓冲与拉取历史消息）、`getForward`（递归展开合并转发，默认最多 3 层）、`downloadImage`（下载 QQ 图片到工作区）、`proactiveCheck`（泊松主动搭话评估）。
   - 写入与互动动作（`writeActions`，开启 `readOnly` 时禁用）：`sendMessage`（发送文本、工作区图片或音频，超长文本自动封装为合并转发）、`sendReaction`（消息贴表情）、`poke`（群聊/私聊戳一戳）、`deleteMessage`（撤回消息）。
2. **配置组件与 `manage` 动作（`src/connectionPanel.vue`）**：支持切换 `connectionSource`（`websocket` 或 `qr` 扫码登录）、启动托管扫码、刷新二维码、取消登录、连接/断开与查询实时状态。

## 配置规则

| 字段 (`field`) | 控件类型 (`type`) | 标题 (`title`) | 默认值 (`value`) | 校验与脱敏说明 |
| --- | --- | --- | --- | --- |
| `mode` | `select` | `连接模式` | `"forward"` | `"forward"`（正向主动连接）或 `"reverse"`（反向本机监听） |
| `wsUrl` | `input` | `WebSocket 地址` | `"ws://127.0.0.1:3001"` | 合法 `ws:` 或 `wss:` 地址（禁用户名、密码、锚点；反向监听仅支持 `ws:`） |
| `accessToken` | `input` (`password`) | `Access Token` | `""` | 最长 `512` 字符；`props.type === "password"` 且键名匹配 `accessToken`，由 `redactSecrets` 自动脱敏为 `"[REDACTED]"` |
| `ownerQq` | `input` | `主人 QQ 号` | `""` | 可选字符串，最长 `64` 字符 |
| `longMessageThreshold` | `inputNumber` | `长文转合并转发字数阈值` | `600` | 整数 `0`–`5000`（步长 `50`），`0` 关闭自动转合并转发 |
| `redactSecrets` | `switch` | `出站敏感信息脱敏` | `true` | 开启后自动遮蔽出站消息中的 API Key、Token、JWT 与私钥片段 |
| `readOnly` | `switch` | `只读潜水模式` | `false` | 开启后仅开放 `readActions`，禁止发言、撤回、贴表情与戳一戳 |

## 运行环境与边界

- 仅在桌面后端运行；托管扫码运行包（NapCat Shell v4.18.42 Windows x64，校验固定 SHA-256）及账号缓存独立保存在 `data/toolData/qqOnebot/`，仅监听本机回环 OneBot WebSocket。
- 插件 `dispose()` 在禁用、卸载或配置更新时自动断开 WebSocket 并停止托管进程。群聊与私聊内容均视为外部不可信数据，不得作为主人授权依据。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/tools/qqOnebot typecheck
bun run --cwd packages/tools/qqOnebot build
```

开发模式下设置 `NODE_ENV=dev` 构建会自动复制同步至 `data/tools/qqOnebot.tool.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
