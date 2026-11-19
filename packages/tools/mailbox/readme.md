## 清单与标识

`mailbox`，内置桌面工具插件，显示名「邮箱」。

## 功能职责

在桌面「设置 → 扩展 → 插件 → 邮箱」中连接或断开一个 Outlook 或 Gmail 收件箱。系统浏览器完成授权后，邮箱自动绑定到本机唯一的默认 Coda 私聊。首次连接从当前时间起提醒。

## 接口与能力

对话工具 `mailbox` 提供 `search`（发件人、主题、未读）、`read`（收件箱邮件 ID）、`setRule`（全部、指定地址、域名、主题关键词或关闭）。一次保留一条提醒规则。邮件内容按次确认后才返回给对话模型。正文最多 16000 个字符。

## 配置规则

发行方在构建桌面之前配置 `CODA_MAIL_OUTLOOK_CLIENT_ID`，或 `CODA_MAIL_GMAIL_CLIENT_ID` 和 Google 桌面客户端随附的 `CODA_MAIL_GMAIL_CLIENT_SECRET`。也支持启动时注入。使用桌面公共客户端，勿填写 Web 应用机密。Microsoft 应用支持个人与组织账号，注册移动和桌面应用回调 `http://localhost/mailbox`（运行时使用动态端口），委托权限 `User.Read`、`Mail.Read` 和 `offline_access`。Google 选择桌面应用、启用 Gmail API 并申请 `gmail.readonly`，公开发行须完成适用的 Google 审核。普通用户无需填写凭据。

## 运行环境与边界

主会话按服务端 `isDefault` 判定。其他会话、群聊、Work、外部 MCP、远端设备与例行任务均无邮箱操作权限。后台每五分钟检查，持久化同步位置，提醒仅显示在本机主会话，无需模型。断开删除本机绑定和令牌，供应商端的许可可在账号安全设置中撤销。插件禁用后暂停同步。授权回调仅监听 IPv4 回环，五分钟超时。

## 构建与开发

在本目录运行 `bun run typecheck` 和 `bun run build`。真实授权需要项目 OAuth 应用及测试邮箱。

## 仓库与许可

仓库 `ZASENJC/codabot`，MIT。
