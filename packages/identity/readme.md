# 独立身份模块

`@coda/identity` 负责注册、登录验证、会话和鉴权。业务模块只接收已验证的通用身份，不读取具体站点的 token、用户字段或 Cookie。

| 入口 | 职责 |
| --- | --- |
| `@coda/identity/types` | `IdentityProvider`、通用身份、凭据和存储接口 |
| `@coda/identity/validation` | 密码登录、注册和验证码输入校验 |
| `@coda/identity/service` | 登录流程、预登录验证、会话签发、刷新、鉴权、退出 |
| `@coda/identity/express` | Express 的 HttpOnly Cookie、固定来源检查与鉴权中间件；普通鉴权失败只返回 401，不清除共享 Cookie，清 Cookie 只发生在显式退出 |
| `@coda/identity/newApi` | NewAPI 站点的协议适配器；每个固定站点各创建一个实例，可选实现权益映射 |
| `@coda/identity/federation` | 站点跳转登录：在 NewAPI 适配器外包一层站点自有 OIDC 身份源登录（授权码 + PKCE、RS256 ID Token 校验、XPeach 凭据桥接） |
| `@coda/identity/client` | 注册、验证码、登录、双重验证、当前身份及退出的浏览器客户端，不依赖 Vue，不保存令牌 |
| `@coda/identity/device` | 设备校验值生成、SHA-256 校验及用户可核对的短码，不绑定 NewAPI 字段或宿主存储 |

## 适配其他站点

实现 `IdentityProvider` 接口，返回统一的 `IdentityProfile` 和 `IdentityCredentials`，再传给 `createIdentityService`。

SSO 与网关固定装配两个 NewAPI 站点：`packages/ssoData/src/sites.ts` 的 `createSsoSites()` 读取 `CODA_SITE_A_ORIGIN`、`CODA_SITE_B_ORIGIN`（以及可选的 `*_LABEL`、`*_VERIFY_PATH`）建立站点注册表，`packages/ssoData/src/identity.ts` 的 `createSessionAccess()` 为每站各创建一个 `createIdentityService`，并按会话的 `profile.issuer` 反查租户与站点。

`issuer + subject` 是身份的稳定主键来源，`subject` 必须来自站点的已认证响应。不能用浏览器传入的用户 ID、用户名或角色代替认证，也不能按同名用户名自动合并站点账号。更换 issuer 后需要显式规划旧数据迁移。

预登录挑战在存储中记录发起站点的 `issuer`；用另一个 `siteId` 提交验证会直接返回 400，不计验证次数，也不会请求该站点的上游。

`SiteEntitlementProvider` 是可选扩展：适配器实现 `entitlement(credentials)` 后，宿主才能通过 `GET /api/cloud/account/entitlement` 返回 `status`、`plan`、`modelIds`、`quota`、`manageUrl` 和 `rechargeUrl`；未实现时该接口返回 501。NewAPI 适配器使用 `GET /api/user/self` 和 `GET /api/user/models` 映射权益，`quota` 取剩余额度，`used_quota` 不参与计算；站点未返回 `quota` 时为 `null`，页面据此显示「站点未提供额度信息」，不表示无限额度。`manageUrl` 与 `rechargeUrl` 固定由该站点 Origin 派生为 `/console` 与 `/console/topup`。

`SiteRelayProvider` 是第二个可选扩展：`createRelayToken(credentials, { name, modelId, expiresAt })`、`revokeRelayToken(credentials, id)` 和 `revokeRelayTokensByName(credentials, name)`。NewAPI 适配器据此只在服务端按任务签发限单模型、最长 60 分钟、可撤销的内部 `sk-`，完整 key 只返回给调用它的服务端代码，不进入页面、普通设置或用户手工凭据存储；未实现时宿主返回 501。`expiresAt` 在工具内是 Unix 毫秒，上游 `expired_time` 是 Unix 秒，禁止永久令牌；剩余额度取当前用户真实 `quota`，缺失或 ≤0 时拒绝签发。完成、失败、中止和退出都进入撤销流程，无法确认时不得伪报成功。按 ID 撤销只证明该 ID 已处理；名称级撤销必须精确检索并清理同名全部候选，否则保留未决。

`SiteId` 是 `"siteA" | "siteB"`，由宿主传给客户端方法的站点参数；身份服务本身仍只认 `issuer + subject`。宿主不得把 `siteId` 当作鉴权依据，也不得据此在多个站点间试探会话。

核心服务不依赖 Bun、SQLite、工作台或应用 Store；`IdentityStore` 由宿主提供。Express 和 NewAPI 都是独立子路径，其他宿主可替换 HTTP 层与站点适配器。生产存储必须加密上游凭据和验证流程，本地会话只保存随机令牌的摘要。

轻量网页使用 `createIdentityClient(fetchRequest?, basePath?)` 调用本站身份 API，默认前缀为 `/api/cloud/auth`，浏览器通过同源 HttpOnly Cookie 维持会话；客户端返回的登录挑战只包含验证方式和有效期，不包含预登录令牌。桌面页面使用 `/api/desktop/account` 前缀读取当前身份及退出，由本机宿主持有设备凭据。其他宿主可注入请求适配，但不会因此跳过服务端的 Host、Origin 和请求来源边界校验。

## 当前 NewAPI 能力

- 密码注册、注册邮箱验证码、密码登录、站点启用的 RSA-OAEP/AES-GCM 密码加密。
- `2fa` 登录挑战和验证码验证；验证前只发预登录 Cookie，不签发已登录身份。默认调用官方 `POST /api/user/login/2fa`；站点显式配置 `verifyPath` 时改走 `POST /api/user/login/verify`，不会自动回退或重复提交。
- 访问凭据刷新、逐次查询当前身份、退出并撤销上游会话。上游撤销失败会明确返回 `upstreamSignedOut: false`，本地会话已删除。
- 权益映射：`GET /api/user/self` 提供 `status`、`group` 与 `quota`，`GET /api/user/models` 提供当前用户可用模型 ID。`/v1/models` 只接受 `sk-` 令牌，登录用户 JWT 不走该路径。
- 内部短期凭据：`POST /api/token/` 签发、`GET /api/token/search` 按唯一任务名精确查找、`POST /api/token/:id/key` 读取完整 key、`DELETE /api/token/:id` 撤销。复用与新建共用完整判定（启用、明确禁止额度查询、正额度、严格单模型、非无限、非跨组）；令牌限当前用户、当前模型、60 分钟内有效。同名查询固定单页 `size=100`，上游 `total` 超过本页条数时以 409 拒绝继续，不把部分结果当全集。撤销先看 HTTP 状态：真实 404 或 2xx 明确的 `record not found` 视为已撤销，其余失败（含 5xx/429 与非 JSON 错误体）抛出。同一 provider 实例内按上游 `self.id` 串行完整生命周期（仅单进程保证）；结果不明时统一带非敏感 `pendingRelayName`（已知候选另带 `pendingRelayId`）并保留原错误与清理错误。只有上游真实 HTTP 4xx（429 除外）才算明确拒绝，HTTP 200 + `success:false` 仍按结果不明处理；错误对象的 `status` 是对外语义状态，`httpStatus` 才是上游原始状态。完整 key 只交给服务端调用方，不回页面、响应或日志。
- Passkey 与 OAuth 托管跳转尚未接入；仅支持这些方式的账号会明确拒绝，不绕过站点的验证要求。其他站点的专有流程应在适配器及其 HTTP 入口中扩展。

NewAPI 适配器只接受服务端配置的 HTTPS 站点根地址，本机调试允许 loopback HTTP；不接收用户提供的站点地址，不跟随重定向，也不把密码或原始上游凭据返回给浏览器。

## 会话边界

本地会话最长 7 天，并受上游凭据期限限制；每次鉴权由站点确认身份。并行请求合并同一会话的在途检查，刷新不会并发轮换；更新存储只能修改仍存在的会话，退出后的请求不能重新创建它。

刷新结果未知时删除本地会话，要求重新登录。预登录流程最多验证 5 次，同一流程不并发执行；验证状态及上游挑战保存在宿主存储中，不依赖单个页面的内存。预登录挑战同时记录发起站点的 `issuer`，只有同一站点的身份服务可以完成它。

设备授权由云端宿主保存，独立模块只提供校验工具。设备授权关联原网页登录会话，不复制外站刷新凭据；网页退出或原身份失效会连带使设备登录失效。设备退出只撤销对应设备授权。宿主为授权记录和桌面加密记录增加 `siteId` 维度：A 站点的会话不能批准 B 站点的设备，B 站点的设备令牌不能读取 A 站点的数据，新项目不读取也不迁移旧单站点记录。macOS ARM 原生开发客户端已完成按站点的登录、真实双重验证、进程冷启动恢复、拒绝/取消、断网恢复与退出联动验证；本轮其他平台与正式安装包验收留待后续。详见 [客户端账号接入](../../docs/cloudRuntime.md#客户端账号接入macos-功能收尾)。
