# 多用户后端

> 身份、模型调用、计费、音乐伙伴、设备授权及其验证记录已由 [Cloud SSO 规则](./cloudSso.md) 取代；本文其他涉及旧双站点直连的内容仅作历史记录，不能作为当前部署指引。素材对象存储、工程和工作区相关规则继续适用。

`apps/lite/server` 提供线上 Web 所需的登录会话、Coda Cloud 轻量对话与持久媒体任务、R2 生成产物存储、用户设置以及跨端接力浏览器入口，作为服务端 OIDC 机密客户端（BFF）接入三租户 SSO，前端由 `apps/desktop/web` 的 Web 模式（`build/webWorkbench`，仅保留 Coda Cloud 与接力入口，不打包工作台与 Harness；旧 `apps/lite/web` 已移除）提供；身份、积分、充值、音乐伙伴和模型网关由 `apps/sso/server` 与 `apps/gateway` 承担。所有新模型生成经 SSO `/v1`，不向浏览器或桌面暴露上游凭据。

## 启动与配置

先使用根目录 `package.json` 指定的 Bun 版本安装依赖，执行 `bun run build:webWorkbench` 与 `bun run build:liteServer`。路由变更后先在 `apps/lite/server` 执行 `bun run routes`；构建不会隐式生成路由。Linux 按 `apps/lite/Dockerfile`（编排见 `apps/lite/compose.yaml`）构建，容器镜像的运行时版本由各 Dockerfile 独立固定。Compose 显式使用项目名 `coda`；已有部署曾用 `-p` 指定项目名的，迁移后继续传原项目名，以挂载原有 `codaData` 卷。

| 环境变量 | 用途 |
| --- | --- |
| `CODA_SERVER_PORT` | 监听端口，默认 3000 |
| `CODA_SERVER_HOST` | 可选监听地址；本地验证可设为 `127.0.0.1` |
| `CODA_DATA_DIR` | 独立的数据目录；云端数据保存在其中的 `cloud/` |
| `CODA_CLOUD_ORIGIN` | 实际网页访问 Origin，必须精确匹配协议、域名和端口；生产使用 HTTPS（线上为 `https://web.codabot.app`） |
| `CODA_SSO_ORIGIN` | 必填。SSO 对外 Origin；生产必须 HTTPS，本机验收允许 loopback HTTP |
| `CODA_GATEWAY_ORIGIN` | 可选。网关 `/v1` 对外 Origin（线上为 `https://gateway.codabot.app`），未设置时与 SSO 同源 |
| `CODA_WORKBENCH_CLIENT_SECRET` | 必填。SSO 中 `codaWorkbench` 机密客户端的密钥，仅供工作台服务端使用 |
| `CODA_CLOUD_SECRET` | 必填，与对象存储无关。固定的 64 位十六进制随机密钥（32 字节），用于加密私有记录；可用 `openssl rand -hex 32` 生成一次并安全保管，不要复用 R2 密钥或写入仓库、镜像、日志 |
| `CODA_CLOUD_QUOTA_BYTES` | 每用户素材配额，默认 1 GiB；预留中及待清理文件仍占用配额 |
| `CODA_CLOUD_GENERATION_ENABLED=1` | 显式启用媒体生成，默认关闭；启用时必须配置下载来源，不再读取旧供应商列表或用户手工凭据 |
| `CODA_CLOUD_DOWNLOAD_ORIGINS` | 生成素材可下载的精确 HTTPS 来源，以逗号分隔；启用生成时必填，不跟随重定向 |
| `CODA_CLOUD_TEXT_ENABLED=1` | 启用文本对话与 Agent 推理（默认 `1` 启用，设为 `0` 可关闭）；模型目录由 SSO 返回 |
| `CODA_S3_ENDPOINT` | 必填。S3 兼容服务根地址；必须是 HTTPS 根路径，本机允许 loopback HTTP；不得包含凭据、查询参数或子路径。Cloudflare R2 使用 `https://<ACCOUNT_ID>.r2.cloudflarestorage.com`，辖区域 Bucket 使用 `https://<ACCOUNT_ID>.<jurisdiction>.r2.cloudflarestorage.com`（`eu`、`fedramp`、`us`） |
| `CODA_S3_BUCKET` | 必填。私有 Bucket 名称，不对公网开放 |
| `CODA_S3_ACCESS_KEY_ID` | 必填。仅服务端持有，不进入浏览器、日志或响应；R2 填 API Token 的 Access Key ID |
| `CODA_S3_SECRET_ACCESS_KEY` | 必填。仅服务端持有，不进入浏览器、日志或响应；R2 填对应 API Token 的 Secret Access Key |
| `CODA_S3_REGION` | 可选。签名区域，未设置时使用客户端默认值；R2 应显式设为 `auto`（官方说明空值与 `us-east-1` 也会 alias 到 `auto`），AWS 等要求显式区域的服务应显式配置 |
| `CODA_S3_SESSION_TOKEN` | 可选。临时凭据的会话令牌；与 access key 成对使用。设置后请求签名会附带 `X-Amz-Security-Token`，临时凭据失效后上传、预览和下载会一起失败，需重启并换用有效凭据。R2 临时凭据使用同一字段，但该集成仍未验证 |
| `CODA_S3_VIRTUAL_HOSTED_STYLE=1` | 可选。使用虚拟主机风格地址；默认 path-style。需与 Bucket 的 DNS 和证书匹配；R2 默认 path-style，虚拟主机风格仍未验证 |

站点 Origin、模型声明和音乐伙伴凭据仅由 SSO 配置，不由工作台读取；详见 [Cloud SSO 部署配置](./cloudSso.md#172-环境变量清单)。cloud 模式缺少任一必填 `CODA_S3_*` 配置时，服务在监听前直接退出，不会回退到服务器本地素材目录。切换 Bucket、Endpoint 或密钥前先按下方「素材迁移与备份」处理已有对象。

### 音乐伙伴部署

音乐伙伴授权、站点客户端凭据和回调由 SSO 管理，配置方式见 [Cloud SSO 音乐伙伴规则](./cloudSso.md#71-合作站点协议转发分组条目与三租户路由策略)。工作台只以当前已认证的 SSO 会话调用 SSO，不配置站点伙伴密钥或旧工作台回调。历史伙伴任务只查不重发；新任务的伙伴专用来源上传和作品引用暂不开放。

此前双站点直连环境对伙伴连接和来源上传的验收不构成 SSO 迁移后的联调结论。当前验证与未验证范围见 [Cloud SSO 验证边界](./cloudSso.md#18-已验证范围与未验证边界)。

### Cloudflare R2（主要目标）

R2 是当前首选对象存储。配置步骤：

1. 在 R2 中创建 Bucket，保持默认不公开。
2. 创建限定该 Bucket 的 **Object Read & Write** API Token（不要用 Admin 权限）；按 Cloudflare 官方权限描述，该权限应覆盖本服务的上传、预览、下载、删除、迁移与存在性检查；**真实 R2 上未验证**，这是官方能力说明而非本环境实测。
3. 设置 `CODA_S3_ENDPOINT=https://<ACCOUNT_ID>.r2.cloudflarestorage.com`、`CODA_S3_REGION=auto`，填入 Token 的 Access Key ID / Secret Access Key，保持默认 path-style（不要设置 `CODA_S3_VIRTUAL_HOSTED_STYLE=1`）。
4. 设置 `CODA_CLOUD_SECRET`。它**独立于 R2，也必须配置**：用于加密云端私有记录，缺失时服务同样在监听前退出。取值必须是固定的 64 位十六进制密钥（32 字节），可用 `openssl rand -hex 32` 生成；不要复用 R2 密钥，也不要写进仓库、镜像或日志，需自行安全保管，丢失后已有加密记录无法解密。

```sh
# 首次部署生成一次，安全保存到密钥管理系统；后续每次启动复用同一个值。
# 不要反复执行下面这条命令，重新生成会让已有加密记录无法解密。
openssl rand -hex 32

bun run build:webWorkbench
bun run build:liteServer

CODA_CLOUD_ORIGIN="<工作台 Origin，例如 https://web.codabot.app>" \
CODA_SSO_ORIGIN="<SSO Origin，例如 https://auth.codabot.app>" \
CODA_GATEWAY_ORIGIN="<网关 Origin，例如 https://gateway.codabot.app>" \
CODA_WORKBENCH_CLIENT_SECRET="<SSO 中 codaWorkbench 客户端的密钥>" \
CODA_CLOUD_SECRET="<上一步生成并保存的 64 位十六进制密钥>" \
CODA_S3_ENDPOINT=https://<ACCOUNT_ID>.r2.cloudflarestorage.com \
CODA_S3_BUCKET="<bucket>" \
CODA_S3_ACCESS_KEY_ID=<token-access-key-id> \
CODA_S3_SECRET_ACCESS_KEY=<token-secret-access-key> \
CODA_S3_REGION=auto \
bun run --cwd apps/lite/server start
```

上面是 Web 工作台 + R2 的启动变量示例：`CODA_CLOUD_ORIGIN`、`CODA_SSO_ORIGIN`、`CODA_WORKBENCH_CLIENT_SECRET`、`CODA_CLOUD_SECRET` 和四个必填 `CODA_S3_*` 缺一不可；`CODA_GATEWAY_ORIGIN` 未设置时与 SSO 同源。`CODA_SITE_A_ORIGIN` 与 `CODA_SITE_B_ORIGIN` 只在 SSO / 网关配置，不再传给工作台。这里不读取已废弃的 `CODA_ACCOUNT_ORIGIN`，也不使用 `CODA_SERVER_MODE` 或已移除的 `start:server`。

`CODA_CLOUD_ORIGIN` 的取值随入口变化：**开发模式**使用 `dev:webWorkbench` 的 Vite 实际地址（默认 `http://localhost:5173`，端口占用时以输出为准）；**构建后由 Lite Server 提供 Web 工作台**时使用其对外 Origin，本机默认可以是 `http://127.0.0.1:3000`。Origin 必须与实际访问地址完全一致。

- **不要为 R2 照抄 AWS Bucket Policy**。R2 的授权由 API Token 作用域决定，不需要 Bucket Policy，也没有 Block Public Access 开关要配置；下方 AWS 段落只适用于 AWS S3 或其他要求 Bucket Policy 的兼容服务。
- R2 Bucket 默认不公开，**不要启用 Public Development URL（`r2.dev`）或公开自定义域名**。私有性由默认私有和限定 Bucket 的 Token 共同保证。
- R2 不实现对象 ACL（`x-amz-acl` 在官方兼容表中为未实现）。代码已不传 ACL；依靠默认私有与 scoped Token，而不是对象 ACL。
- R2 的预览同样是浏览器直接 GET 签名地址，因此 **`https://<ACCOUNT_ID>.r2.cloudflarestorage.com` 必须对终端浏览器可达**；浏览器无法访问该域名时应改用 `download=1`。
- R2 支持 `AbortMultipartUpload`、`ListParts` 与对象 Range；这些是 Bun 在分片上传路径上可能调用的动作，按 Cloudflare 官方兼容表与权限描述，`Object Read & Write` Token 应已覆盖、无需再单独授权（**真实 R2 未验证**）。这与下方 AWS 最小权限示例是两套不同模型，不要把 R2 的覆盖范围当成 AWS Policy 的授权清单：AWS 示例**已包含**写入中止必需的 `s3:AbortMultipartUpload`，刻意不加入的是 `ListMultipartUploads`、`ListParts`、`GetBucketLocation` 等当前代码不使用的权限。中断上传由服务端 `writer.end(error)` 主动中止。
- R2 对未完成分片上传默认有 7 天过期规则（官方 lifecycle 文档）。建议按需收紧到约 1 天：在 Bucket 的 Object Lifecycle Rules 中加入 `AbortIncompleteMultipartUpload`（例如 `DaysAfterInitiation: 1`），并可用 `Filter.Prefix: users/` 限定到本应用的键前缀。规则对存量对象可能延迟生效，不能当成即时清理保证；这里的目标是约 1 天，文档不声称已为本环境配置。这是兜底，不替代服务端主动中止。

官方依据：[R2 API tokens](https://developers.cloudflare.com/r2/api/tokens/)、[S3 API compatibility](https://developers.cloudflare.com/r2/api/s3/api/)、[Public buckets](https://developers.cloudflare.com/r2/buckets/public-buckets/)、[Temporary credentials](https://developers.cloudflare.com/r2/api/s3/temporary-credentials/)、[Object lifecycles](https://developers.cloudflare.com/r2/buckets/object-lifecycles/)。

### AWS S3 与其他兼容服务（可选参考）

以下 Bucket Policy 只适用于 AWS S3 或同样要求 Bucket Policy 的兼容服务，R2 不需要：

- 代码不设置对象级 ACL，读、写、签名和删除都不会携带 `X-Amz-Acl`。素材私有性完全由 Bucket 保证：开启 Block Public Access，Bucket Policy 不授予匿名 `s3:GetObject`，只允许该服务使用的访问密钥读写限定前缀 `users/*`。Bucket 若未配置为私有，代码不会替它兜底。
- Bucket Policy 还必须允许限定 `users/` 前缀的 `s3:ListBucket`。对象级动作（`GetObject`/`PutObject`/`DeleteObject`/`AbortMultipartUpload`）的资源是 `arn:aws:s3:::<bucket>/users/*`；`ListBucket` 的资源是 Bucket 本身 `arn:aws:s3:::<bucket>`，并用条件 `s3:prefix` 限定到 `users/*`。缺少 `ListBucket` 时，AWS 对不存在的键会返回 403 而不是 404，首次迁移和删除后的存在性检查都会失败。服务密钥因此可以在该前缀列举对象键，但仍不能读取其他前缀或公开对象内容。示例（只列出本服务需要的动作）：

```json
{
  "Version": "2012-10-17",
  "Statement": [
    {
      "Effect": "Allow",
      "Principal": { "AWS": "arn:aws:iam::<account-id>:user/<service-user>" },
      "Action": ["s3:GetObject", "s3:PutObject", "s3:DeleteObject", "s3:AbortMultipartUpload"],
      "Resource": "arn:aws:s3:::<bucket>/users/*"
    },
    {
      "Effect": "Allow",
      "Principal": { "AWS": "arn:aws:iam::<account-id>:user/<service-user>" },
      "Action": "s3:ListBucket",
      "Resource": "arn:aws:s3:::<bucket>",
      "Condition": { "StringLike": { "s3:prefix": "users/*" } }
    }
  ]
}
```

- `s3:AbortMultipartUpload` 是写入链路的一部分：multipart 中断时需要服务端主动中止分片，不能只靠生命周期规则兜底。示例刻意不加入 `ListMultipartUploads`、`ListParts`、`GetBucketLocation` 等当前代码不使用的权限。
- `s3:prefix` 条件下的 403/404 行为按 AWS 文档说明编写，**未在真实 AWS 账号验证**；文档不据此宣称已验证。R2 文档不依赖该 AWS 条件。
- 代码只有明确收到 404 才把对象判定为不存在；403、5xx 和无法确定大小的响应都按存储故障处理，不会当成“对象不存在”。
- 新 AWS Bucket 默认启用 BucketOwnerEnforced，会直接拒绝 PutObject ACL；这也是不再依赖对象 ACL 的原因之一。
- 上传只经工具服务端，浏览器不直传 S3，因此**无需为上传开放 CORS**。预览 `302` 是浏览器直接 GET 签名地址，只需该地址对终端网络可达，不需要 CORS 配置。
- 建议为 Bucket 配置约 1 天的 `AbortIncompleteMultipartUpload` 生命周期规则，兜底清理异常中断的残留分片。S3 写入按对象大小选择传输方式：小对象走单次 PUT，达到客户端阈值的对象由 Bun 自动分片，因此中断可能留下未完成的分片上传，需由该规则清理。正常失败路径仍由服务端删除对象，该规则属于 Bucket 侧保险，不是应用逻辑。

配置完成后按上方命令启动 `apps/lite/server`。该进程始终初始化多用户工作台，不再使用 `CODA_SERVER_MODE=cloud` 或 `dev:server`；`dev:server` 是本地 Tauri 桌面开发的别名。系统配置由服务端持有，用户设置不允许修改站点地址、供应商代码、磁盘路径或服务端密钥。

### 反向代理要求

- 反向代理必须保留原始 Host 与请求体语义，应用现有的 Host/Origin 校验不变。
- 转发上传时必须保留 `Content-Length`：缺少或改写长度会让上传直接返回 411；请勿把 `Transfer-Encoding: chunked` 转成未知长度的请求。
- 请求体上限至少 200 MB，且不要先把完整请求体缓存到磁盘再转发；服务端按声明的 `Content-Length` 边接收边写 S3，前置缓存只会额外增加延迟与磁盘占用。
- 上传响应统一带 `Connection: close`。代理若自行复用上游连接，需保证该响应头生效，避免未消费的请求体字节被当作同一连接的下一个请求。

`build:webWorkbench` 输出 `build/webWorkbench`，`build:liteServer` 输出 `build/liteServer`；Lite Server 只在 `/` 提供该 Web 工作台及其哈希资源。开发时分别启动 `dev:liteServer` 与 `dev:webWorkbench`，将 `CODA_CLOUD_ORIGIN` 配置为 Vite 实际地址（默认 `http://localhost:5173`）；自定义 `CODA_SERVER_PORT` 时两个进程要使用相同值。Vite 保留原 Host 代理 `/api`，不放宽来源校验。

Web 工作台首页只对已知的 `build/webWorkbench/index.html` 放开 dotfiles，`/assets/*` 静态目录仍为 `deny`。因此仓库检出位于 `.worktrees/...` 这类含点号目录段的路径时，`GET /` 仍能返回工作台页面，无需复制 `build/`；其他点号路径不会被静态服务暴露。

## 身份与数据

身份、积分与模型权益全部由三租户 SSO 负责（见 [Cloud SSO 规则](./cloudSso.md)）。工作台服务端作为 OIDC 机密客户端经 `apps/lite/server/src/utils/cloud/identity.ts` 登录，浏览器只持有工作台自己的 HttpOnly Cookie，不接触 SSO 令牌；项目、素材、任务查询都限定已认证用户，素材以不透明 ID 访问，不返回服务器绝对路径。旧双站点直连的登录、站点列表、设备授权与验证记录已移到[归档](./archive/legacyRecords.md#多用户后端)。

### 网页跨标签页会话与预期身份

浏览器的 Cookie 由同一 Origin 的所有标签页共享，而页面内的身份与请求代数只存在于各自标签页。规则只有一条不变量：**每一页在转换完成后都从实际 Cookie 恢复，不让旧的异步结果决定身份。**

- **跨标签页串行**：登录、双重验证和退出都在浏览器原生 Web Locks 的同一把锁（`coda.cloud.cookie`）内提交，锁是 Origin 级的。锁请求带 45 秒 `AbortSignal`，只限制“等待获取锁”的时长；取得锁之后的请求受客户端 30 秒超时约束，两者不是同一层保护。浏览器缺少 Web Locks、BroadcastChannel 或可用的 `localStorage` 时转换直接报错，不做静默降级。注册不建立或改写 Cookie，不进入该锁。
- **通知只带一个排序用的修订号**：`transition`/`changed` 各携带在锁内分配的单调 `revision`。它只用于丢弃迟到消息与判断是否需要重载，不含身份、结果、时间戳或凭据；Promise 的成败不能证明共享 Cookie 的实际状态，因此不据此推断，也不采信另一页发来的用户。
- **`localStorage` 里的数字只代表“已完成”的转换**：锁内开始时只分配（不写），请求结束后先在锁内 `writeRevision` 提交、更新本页水位，再广播 `changed`。开始前会写一次相同的已完成值以确认存储可写；写失败则不执行 Cookie 请求。因此新打开或重载的页面不会把“已分配”当成“已应用”。
- **启动身份读取与 Cookie 写锁协调**：`boot` 的 `/auth/me` 在同一把 `coda.cloud.cookie` 锁内执行（有界等待），不分配 revision、不广播；若另一页正在改写 Cookie，先等它提交完成再读。身份结果与其完成水位必须在**同一个锁回调内**成对取得并成对应用；锁外再次读取水位会把下一次转换的水位配给旧身份，导致后续 `changed` 被当成旧消息忽略。锁外只应用这组配对值，本地收尾时只有存在更新的 `pending` 才重载。主题等业务请求在锁外执行，避免被“账号正在切换”的保护拒绝。
- **其他标签页只暂时只读，结束后整页重载**：收到 `transition` 时旧界面设为只读但保留，**不递增 epoch、不清表单、不丢弃已成功返回的结果**；比本页已应用修订号更旧的 `transition`/`changed`/计时器一律忽略。收到更新的 `changed` 后 `location.reload()`，由真实的 Cookie + `/auth/me` 恢复身份与用户主题。
- **失联计时器复用同一路径**：45 秒计时器携带其 `transition` 的修订号并调用同一个 `changed` 处理函数；本页已持有或已应用更新修订号时旧计时器失效，本页正在等待锁或执行请求时只记录为待处理，不打断请求。
- **本地完成后的重载判断**：本地成功结果（含 2FA challenge）保留；只有 `pendingRevision` 确实大于本页已应用的修订号（说明存在更新的远端结果）时才在本地结束后重载。
- **当前页的成功与失败**：登录/2FA 成功仍由本页 `accept`/`authenticated` 处理（2FA 的 challenge 只在当前页显示，不重载）。退出成功由本页清空界面。**进入锁回调后**失败（网络错误、超时、响应解析失败、其他页先改 Cookie）时，把非敏感错误文本写入 `sessionStorage` 后整页重载；`boot` **读取但不删除**该提示，所以启动读取失败后必要的补偿重载不会让它丢失，身份与主题加载完成后**继续显示**；主题读取失败以「主题读取失败：…」**追加**到当前提示，恢复流程本身失败则以「恢复失败：…」追加，三者都不会互相覆盖。提示只在用户点击「关闭提示」（同时清 `error` 与 `sessionStorage`）或主动登录成功时清除。网络失败、409、超时都不会被伪造成“已退出”或“已登录”；还没拿到锁的超时只提示“账号正在其他标签页操作”，由后续真实 `changed` 协调。
- **普通 401 不改写共享 Cookie**：`packages/identity/src/express.ts` 的 `authenticate` 失败路径只返回 401，不再清除 session/flow Cookie。失效 Cookie 留在浏览器里直到过期、被登录覆盖或被显式退出清理，期间任何请求仍持续返回 401；界面失效由前端处理，与 Cookie 生命周期分开。显式 `POST /auth/logout` 仍清 session+flow 两个 Cookie。
- **公开入口的 401 不当作会话失效**：`login`/`verify`/`register`/`sendCode`/`options`/`device/start`/`device/poll` 返回 401 表示“这次操作失败”（例如密码错误），`sessionFetch` 不会据此触发全局登出；只有已认证业务请求的 401 才会让当前页重载并弹出登录框。
- **未登录也可进入**：线上 Web 未登录时照常进入 Coda（可选择连接电脑接力或进入 Coda Cloud），设置只存本浏览器 `coda.guestSettings`，登录后改用账号设置（`/api/settings/{get,save}`）；Coda Cloud、接力、账号等发起请求的入口经 `requireLogin()` 弹出登录框（`components/webLogin.vue`），未登录期间后台请求的 401 不触发重载。
- **退出期间不提前开放登录**：退出进行中即使收到业务 401 也不打开登录页，避免迟到的退出响应清掉新站点 Cookie。

服务端另加一层可核对的预期身份一致性条件，防止跨标签页通知之外的旧页面提交：

- 前端在已认证后从 `IdentityUser.id` 设置预期身份，统一由 `apps/desktop/web/src/lib/webSession.ts` 的 `sessionFetch` 以 `x-coda-user` 头发出；不逐组件拼接，也不写入 localStorage。
- 服务端在统一中间层认证完成后比较该头与 `session.userId`，不一致时返回 409 并附 `x-coda-identity: mismatch`，不执行项目、素材、任务、设置、设备批准等任何写操作；前端收到后立即作废旧界面。写请求（非 GET/HEAD/OPTIONS）**必须**带该头，缺少标记的旧页面写请求同样 409。
- `GET /auth/me` 是身份探测端点（首屏与手动确认用），不受该头校验限制；其余读请求带错该头同样 409，避免旧身份读到新站数据。
- 退出接口额外核对 Cookie 会话记录的本地 `userId`：旧标签页的迟到退出（预期身份是 A、Cookie 已是 B）返回 409 且不清 Cookie、不删 B 的会话。
- 该头只是拒绝条件，不能用来登录或授权：Bearer 设备路径继续只由设备令牌鉴权，不读取该头；登录、注册、验证码、`options`、`sites/list`、`status` 等公开路径不受影响。读请求缺少该头仍按 Cookie 会话返回（向后兼容刷新后的首屏），带错该头则同样 409，避免旧身份读到新站数据。

## API 入口

所有路径以 `/api/cloud` 开头（用户设置沿用 `/api/settings/{get,save}`），沿用 `{ code, data, message }` 响应格式。写操作需要与 `CODA_CLOUD_ORIGIN` 完全一致的 Origin。Work 退出线上 Web 后，旧工作台节点（`/api/nodes/*`）、扩展（`/api/ext/*`）、工作台生成兼容代理（`/api/ai/*`、`/api/cloud/ai/*`）、本地文件夹工程登记（`/api/cloud/projects/*`）、浏览器素材上传（`/api/cloud/assets/upload`、`list`、`remove`）及未使用的云端偏好/音乐子路由已移除；桌面端音乐伙伴连接与 B 站音频提取接口仍按 Rust 宿主实际调用保留。

| 分类 | 接口 |
| --- | --- |
| 公共状态 | `GET /status` |
| 登录（OIDC BFF） | `GET /auth/login`、`GET /auth/callback`、`POST /auth/commit`、`GET /auth/me`、`POST /auth/logout` |
| 权益 | `GET /account/entitlement`，返回 SSO 给出的当前租户权益 |
| 跨端接力 | `GET /relay/devices`、`GET /relay/open`、`POST /relay/renew`、`POST /relay/toggle`；断开接力的 `/api/cloud/relay/exit` 由中继服务 `apps/relay` 处理（详见[跨端接力](./crossDeviceHandoff.md)） |
| 用户设置 | `GET /api/settings/get`、`PUT /api/settings/save`（由 `apps/lite/server` 复用同源身份中间件提供） |
| 素材读取 | `GET /assets/read`（Coda Cloud 生成产物预览签名或转发下载） |
| 媒体目录 | `GET /media/models` |
| 任务 | `POST /tasks/generate`、`POST /tasks/status`、`POST /tasks/cancel`、`POST /tasks/recover`、`GET /tasks/list`、`GET /tasks/get` |
| Coda Cloud 会话 | `POST /lite/session`（按用户派生固定 UUID 幂等返回唯一的 `Coda 轻量版` 线上工程 `projectId`，仅限 Web 渠道） |
| 文本对话 | `GET /chat/models`、`POST /chat/send`、`GET /chat/list`、`GET /chat/status` |
| 音乐来源（桌面调用） | `POST /music/connection/{start,disconnect}`、`POST /music/bilibili/{resolve,extract}` |

素材上传路由 `/api/cloud/assets/upload` 与前端 `webRelay.ts` 已随 Work 退出线上 Web 一并移除，不提供浏览器或桌面直传对象存储的接口；R2 仅保存 Coda Cloud 异步生成产物（`kind:"generated"`，24 小时后由定时清理删除）与内部音乐提取写入（`bilibiliSources.ts`）。

### 工程来源与能力矩阵

`projects.origin` 在创建时确定且不可改：网页 Cookie 会话只能创建 `cloud`，设备 Bearer 会话只能创建 `desktop`，服务端不从请求体读取来源。`desktop` 来源工程在线只读——`read` 对网页和设备开放，`manage` 两端均拒绝，`produce`/`export` 仅设备开放；`cloud` 来源沿用个人工程规则。`POST /tasks/status` 是读语义（网页读取 `desktop` 工程的任务状态仍返回 200），不能按 HTTP 方法拦截。桌面客户端的 `POST /projects/create` 可携带客户端 UUID 做幂等补建：同用户同 ID/名称/来源返回原记录，冲突或其他用户记录返回 409/404，不泄露内容。

数据库 `user_version=4` 增加 `projects.origin`（默认 `cloud`）、`assets.kind`（默认 `input`，可选 `generated`/`export`）、`assets.clientRef` 以及部分唯一索引 `(userId, projectId, clientRef) WHERE clientRef IS NOT NULL`。`user_version=5` 增加独立的 `aiRequests` 表，保存流式文本与 Agent 请求的归属、摘要和密封会话/结果，不混入 `chatTurns` 历史。`user_version=6` 不可逆执行 `DROP TABLE IF EXISTS credentials`，不读取密封值；既有工程、素材、任务、对话和审计字段均保留。

### 桌面本机受限代理

`apps/desktop/server/src/utils/desktop/account.ts` 的设备凭据之外另有进程内 `cloudFetch`：动作名决定方法与云端路径，目前只开放线上工作台相关的项目 `list/get/create`、素材 `list/download/upload`、线上来源工程历史任务 `status/recover` 与音乐伙伴连接/来源上传，调用方不能传任意 URL。文本、媒体与音乐生成、模型目录和任务列表由桌面本机凭 SSO 站点会话经兼容层直连站点，不经此代理。设备 Bearer 只在本机进程内使用，不返回页面、不写 localStorage；下载固定走服务端转发，保留 `Content-Length`、`Content-Disposition` 与错误状态。指定本地 `directory`/`path` 时由本机服务流式落盘并 exclusive 创建，目标已存在返回 409 且不删除原文件。

本机 `assetDownload` 从成功取得上游 Response 起，把响应准备、流式转发准备、工作区锁获取和落盘纳入同一异常取消边界；这些阶段出错都会尝试 `upstream.body.cancel()`。正常流式转发、临时文件、硬链接发布、下载凭据和发布后回滚边界不变。

任务提交接收 `{ projectId, requestId, mediaType, modelId, input }`。projectId 和 requestId 均为 UUID；`modelId` 是纯模型 ID，`input` 复用独立媒体模块的参数，引用素材的 path 填素材 ID，不传 providerId、本机目录或 outputDirectory。浏览器可使用 `createMediaClient(createCloudMediaTransport())`，以项目 ID 作为 scope。

## 云端素材存储

元数据在 SQLite，字节在 S3 兼容私有 Bucket，二者由 `apps/lite/server/src/utils/cloud/assets.ts` 协调，S3 调用只经 `apps/lite/server/src/utils/cloud/objectStorage.ts`。

### 上传

1. 校验项目归属、内容类型白名单、文件名、声明大小、素材数量（每用户 10,000）和配额，写入 `reserved` 记录并预占配额。
2. 按 `Content-Length` 累计实际字节；流中断或不足声明长度返回 400，超过类型上限返回 413，缺少 `Content-Length` 返回 411。
3. 字节流式写入单一对象，`stat` 核对大小，并用前 64 字节识别真实媒体类型；无法识别、伪造 MIME 或 HTML/脚本返回 415。
4. 成功后转为 `ready`；任一步失败先中止写入再删除对象，清理失败时保留 `deleting` 记录和配额，重启后重试。
5. 每用户最多 3 个并发上传，进程内最多 3 个活动上传，两者同时生效；任一超限返回 429。第 4 个用户同时上传即使彼此不同账号也会被拒绝，释放后恢复。
6. 上传响应统一带 `Connection: close`，避免尾随字节被当成下一请求；该头由 cloud 上传路由前的中间件设置，成功、失败和鉴权错误都覆盖。

内容类型白名单在 `packages/media/src/assets.ts` 统一维护：`storage.read` 使用 `isSupportedMediaMime` 判断。常见别名（`image/jpg`、`audio/mp3`、`audio/x-wav`、`audio/x-flac` 等）先归一到标准 MIME 再比较，BMP 与 TIFF 按魔法字节识别；无法可靠嗅探的格式（如原始 PCM）仍会被拒绝，生成结果路径不因此改变。

| 限制 | 首版值 |
| --- | ---: |
| 每用户素材总量 | 1 GiB（`CODA_CLOUD_QUOTA_BYTES` 可覆盖） |
| 单张图片 | 20 MB |
| 单个音频、视频或作品 | 200 MB |
| 每用户素材记录 | 10,000 |
| 每用户同时上传 | 3 |
| 进程同时活动上传 | 3 |
| 预览和模型引用签名有效期 | 600 秒 |
| 未完成上传保留时间 | 24 小时 |

已完成素材不自动过期。`reserved`、清理失败和 `deleting` 都继续占用配额，只有对象删除成功且记录删除后才释放。单文件上限 200 MB；S3 写入由客户端按阈值选择单次 PUT 或分片上传，应用不自行实现分片协议，也不需要客户端拼接分片。

进程级 3 个活动上传是容量上限，不随用户数增长：按 200 MB 上传实测 RSS 增量 434–654 MB 估算，3 个并发上传约增加 1.3–2.0 GB 常驻内存。建议至少 4 GB 总内存，并为系统、FFmpeg、生成任务和其他服务预留余量；内存更小或还需要并行生成时应下调允许同时上传的客户端数量。第 4 个上传（包括另一个用户）返回 429，需等待已有上传结束或连接断开。

`save()` 与 `upload()` 的差异：生成结果由 `save()` 整块保存，字节已在生成任务内存中，占用生成任务的内存预算，不经 3 个上传槽，也不受全局并发限制影响；只有用户通过 HTTP 上传才走流式 `upload()` 和并发上限。两者的配额、类型白名单和大小上限一致。

### 预览与下载

- `GET /assets/read` 不带 `download` 时先按记录核对对象存在且大小一致，再 302 到 600 秒签名地址，`Cache-Control: no-store`；签名地址只绑定单个对象；私有性由 Bucket 与访问凭据保证（R2 为默认私有 + scoped Token，AWS 为 Bucket Policy + Block Public Access），不依赖对象 ACL。该 `Location` 必然包含 access key id（`X-Amz-Credential`）和 `X-Amz-Signature`，浏览器历史与 302 响应可见，这是签名预览的固有组成，不是 secret 泄露；`CODA_S3_SECRET_ACCESS_KEY` 不出现在响应、页面或日志中。
- 预览要求**终端浏览器**能直接访问 `CODA_S3_ENDPOINT`。仅服务端可达的私网 S3（例如只在服务器 VPC 内解析的 Endpoint）会让预览 302 后在浏览器侧失败，而 `download=1` 仍可能正常，因为下载由服务端转发。此阶段不把预览改成服务端代理；这类部署应让客户端改用 `download=1`，或为 Bucket 提供浏览器可达的 HTTPS 地址。
- `download=1` 同样先核对对象，再由服务端从 S3 转发：保留 `Content-Type`、`Content-Length`、`Content-Disposition`（原文件名）、`ETag`、`Accept-Ranges`，并原样转发 Range 与 206/416。上游 416 未带 `Content-Range` 时用记录大小补 `bytes */<size>`。
- 对象明确不存在或对象大小与记录不符时，预览与下载返回 409 和中文提示，不透传 S3 的 `NoSuchKey` XML。对象存储不可达、返回 403 或 5xx 时返回 503，并由统一错误处理记录一条 5xx 日志；不会把存储故障伪装成“素材不存在”，也不向客户端返回 S3 错误详情。
- 跨用户或越权项目一律返回 404，响应体和响应头都不含对象键或签名地址。

### 素材迁移与备份

- 启动时按 `ready` 记录顺序迁移旧本地 `assets/` 文件，逐条比较 SHA-256：
  - 目标对象已存在且哈希一致：只删本地文件，不重写对象。
  - 本地文件大小等于 `asset.size` 且远端对象大小不等于 `asset.size`：视为远端是未完成的中间产物，允许用本地覆盖并再次读取复核。远端大小来自 HEAD，必要时用单字节 Range（`bytes=0-0`）读取 `Content-Range`，服务忽略 Range 时接受 `200` + 有效 `content-length`。仍无法确定大小时**按存储故障阻止启动**并保留两端，不会当成 0 或允许覆盖。
  - 其他任何哈希冲突，**尤其两端大小都等于 `asset.size` 但内容不同**：阻止启动，本地文件与远端对象都保留，交由人工判定，不自动覆盖权威副本，也不删除本地。
  - 旧文件与 S3 对象同时缺失也阻止启动（内部错误带素材 ID，命令行仍只有固定文案）。
  - 首次迁移到空 Bucket 时，对象不存在由 404 判定；若 AWS Bucket Policy 缺少限定 `users/` 的 `s3:ListBucket`，AWS 可能返回 403，此时启动失败属于权限配置问题，不能当作对象不存在继续写入。R2 由 Token 的 `Object Read & Write` 覆盖读、写、列，不涉及该 AWS 条件。
- 启动时清理超过 24 小时的 `reserved` 记录，并重试所有 `deleting`。清理串行执行，运行期间每小时再扫描一次；活动上传不会被清理。
- 备份必须同时包含停写后的 cloud 目录（含 WAL/SHM 和服务端密钥）与 S3 对象。只备份数据库或只备份 Bucket 都不是完整备份；恢复时两者的用户、项目、素材 ID 必须一致。S3 侧使用其版本、快照或复制能力；更换密钥需专用重加密迁移，不能直接改 `CODA_CLOUD_SECRET`。

### 运行边界与已验证范围

> **限定**：下面列出的“已验证”结果全部来自隔离 MinIO 与本地 stub，**真实 Cloudflare R2 和真实 AWS 都没有执行**。它们只证明应用在 S3 兼容实现上的行为，不构成 R2/AWS 验收。

- 单进程运行；`runtime.close` 目前无调用方，正常退出依赖操作系统回收，进程信号不会主动停定时器或释放数据库句柄。若宿主需要优雅关闭，必须自行调用 `close()` 并等待在途任务，本阶段不提供 SIGTERM/SIGINT 编排。
- S3 挂起时活动上传槽会一直占用到客户端断开或进程退出，当前没有总时长或闲置超时；全局 3 个活动上传也会一起被占满，此时新上传（含其他用户）返回 429 直到槽位释放。此时成功响应也不会到达客户端。
- 实测 200 MB 上传时进程 RSS 增量在 434–654 MB 之间波动，超过一份文件大小。业务代码不整体缓存文件，但 Bun HTTP/S3 writer 的平台缓冲来源尚未定位，不能宣称流式上传等同低内存；并发容量须按实测评估，见上方全局 3 并发与 4 GB 内存建议。
- 启动失败（缺少 `CODA_S3_*`、旧素材校验失败、迁移冲突等）只打印固定文案 `云端服务启动失败`，不带具体原因、配置项或数据目录。这是有意的排障边界：不把路径、URL 或密钥带回日志，也不按错误消息白名单分类。定位需依赖退出码（`1`）、外部编排和人工检查数据目录与 Bucket。端口占用时由 Bun 打印 `EADDRINUSE` 堆栈，含 bundle 文件路径但不含数据目录、密钥或签名地址。`[服务启动成功]` 只在监听回调中打印，可用于确认初始化和监听均已完成。
- 已用真实 MinIO、隔离账号和真实浏览器验证：登录、项目、图片/音频/视频上传、预览、下载文件名、Range/206/416、删除、配额、S3 暂停与恢复、重启前后一致、跨用户 404、24 小时清理，以及迁移哈希一致和重启不重写对象；后续定向修复另验证了迁移冲突拒绝、空 Bucket 首次迁移、无对象 ACL、全局并发 429、别名与 BMP/TIFF 识别、缺失对象 409 与存储故障 503、点号路径下 Web 首页（当时为旧 cloudWeb）、上传 MIME 归一一致性和 local 启动隔离。MinIO 只作为 S3 兼容实现用于本机验证，不代表 Cloudflare R2：未验证真实 R2、真实 AWS、虚拟主机风格、临时会话令牌、HTTPS 生产 Endpoint 和真实付费生成。

## 持久任务与恢复

队列状态、原请求摘要、请求标识和结果存入 SQLite。相同用户的相同 requestId 与相同内容返回原记录；内容不同返回 409，不建立第二次调用。已结束的请求也不自动重提。

- `queued` 尚未越过付费调用边界，重启后可继续处理；在调用模型前以事务持久化 `running`。提交阶段尚未记录 `upstreamTaskId` 时，上游真实 HTTP 4xx（429 除外）标记为明确拒绝 `upstreamRejected`，任务记为 `failed`，并将脱敏后的拒绝原因摘要（前 200 字，剔除疑似令牌与 URL）写入密封任务 `result`，供客户端与桌面节点直接展示。
- 网络异常、超时、429、5xx、进程重启后残留的 `running` 和轮询阶段的临时失败保持 `unknown`，向客户端返回“生成结果待确认，请勿重复提交”，不假设未扣费、自动重发付费 POST 或伪造成功。启动恢复保留原请求和已报告的上游任务 ID；只有带 `upstreamTaskId` 的 NewAPI 视频任务会自动按原任务只查恢复，无上游 ID、旧供应商任务或用户取消而 `recoveryBlocked` 的任务不自动重发或恢复。`failed` 与 `unknown` 均进入内部短期令牌撤销流程。
- NewAPI 视频适配器在受理主生成任务后通过 `reportTask` 保存实际上游任务 ID，不用参考素材上传等辅助任务 ID 替代。恢复只查询原上游任务并复用结果保存，不重新读取参考素材发起新 POST。
- 取消 queued 可直接结束；取消已调用模型的任务保持待确认，不能承诺撤单或退款。服务关闭会等待活动任务结束及撤销尝试完成，再停止素材服务和关闭数据库。

后台任务执行前重新确认提交者会话、工程和实时权益；设备任务还核对原设备授权，旧设备记录缺关联时失败关闭。设备退出或会话退出会立即中止关联的文本、对话与媒体任务，不影响其他会话或设备。模型调用直接使用刷新后的登录会话 Access Token，不创建或销毁临时 `sk-` 令牌，不读取用户手工 Key，也不复用全局密钥。付费 POST 不自动重试。

## 文本会话与轻量网页

文本对话与 Agent 不再读取 `accountText` 或单独配置的文本 Origin/模型列表。每次调用都按当前 `IdentitySession.profile.issuer` 定位站点，刷新会话与真实权益，取部署声明和 `modelIds` 的交集，并直接使用登录会话 Access Token 请求站点模型接口。凭据不进入页面、响应、日志、localStorage 或普通设置；旧手工 `credentials` 表已由 `user_version=6` 删除。退出登录会先中止该会话的在途请求。

`POST /chat/send` 接收 `{ projectId, requestId, modelId, prompt }`，返回已持久化记录；`GET /chat/status` 按 projectId、requestId 查询。原请求、回复与 `sessionId` 使用服务端密钥加密，按用户和项目隔离。相同用户、requestId 和 requestHash 返回原记录，内容冲突返回 409；后台先验证提交者、工程归属和模型权益，再发送一次纯文本、非流式请求。跨过模型调用边界后的网络异常或进程中断保持 unknown，不自动重发，当前不会自动查询或找回未知文本结果。

`POST /ai/generate` 使用独立 `aiRequests` 记录承载 OpenAI Completions SSE，支持声明的文本 delta、工具调用和 usage；`aiContextSchema` 最多支持 128 个工具，工具名匹配 `^[a-zA-Z0-9_-]{1,64}$`。重复 requestId 一律返回 409/`duplicate_request`，不重放流、不重新计费，新请求必须由用户明确发起。付费 POST 不自动重试。上游在产生任何文本、推理或工具调用增量前返回真实 HTTP 4xx（429 除外）时，`aiRequests` 记为 `failed`，保存脱敏拒绝原因并通过 SSE `error` 事件返回客户端；网络异常、超时、429、5xx 或已产生流式增量后的中断仍记为 `unknown`。内部短期令牌在 `succeeded`、`failed`、`unknown` 和中止时均执行撤销。图片与视频参考素材在读取前先核验文本生成开关、工程能力与模型权益；参考素材按引用次数合计不超过 20 MiB（重复引用同样计入，超过返回 413），同一素材只读取一次并复用同一份 Base64，读取并发最多 3，客户端断开时取消读取。

桌面 `/api/ai/models` 与 `/api/ai/generate` 保留本机页面协议，内部只经设备 Bearer 的受限 `cloudFetch` 调 SaaS；`fetchDesktopAi` 在 4xx 时拼接服务端返回的最多前 3 条校验明细，并在流式 `error` 事件中透传具体拒绝原因。本地文件参考和 Agent 工具仍在桌面处理，不把绝对路径或本地工具执行能力发送到云端。

ACT：非流式对话每用户最多同时执行 1 条、保留 10000 条记录；上下文取当前项目最近 20 条成功记录，历史最多 64000 字符，输入最多 32000 字符，输出请求上限 4096 token。非流式 `chat/send` 仍不提供多模态、工具调用或流式分支，Agent SSE 能力以各文本模型的部署声明为准，未声明 `streaming`/`toolCalls` 时不从模型名反推，也不自动换模型。

网页在提交前把原请求标识及正文存入按用户、项目、类型区分的 localStorage；写入失败时停止提交，不保存 API Key 或身份令牌。断线或刷新后先查询原请求，用户也可明确选择「按原标识确认提交」，始终沿用同一 requestId 及正文。收到受理结果后清理本机记录。退出不删除尚待确认的记录，以便同一账号恢复；使用共享设备时应保留对浏览器本机数据的隐私意识。

账号切换会卸载旧页面、清空显示状态并拒绝旧账号在途结果。偏好保存继续使用修订号；主题不覆盖用户的其他偏好。素材按页读取；轻量生成表单先支持文本生成及视频首尾帧，首尾帧选择器读取当前项目最近 100 项素材中的图片。图片参考目前未开放，不提供选择入口；未覆盖完整客户端的全部参数或多模态引用能力。

## 当前容量与运维边界

ACT：本阶段单进程运行，最多同时处理 2 个生成任务，同一用户最多 1 个；每用户最多 20 个待处理任务、1000 个活动项目、10000 个素材和 10000 条任务记录。扩大规模时应替换调度与归档实现，同时保留幂等收据。

SQLite 使用 WAL、FULL 同步提交和独立运行锁数据库；相同数据目录的第二个进程启动会失败，进程退出后操作系统释放锁。未完成上传和待删除素材会在启动时重新清理，清理成功前不释放配额。

全部媒体读写路径仍按“私有 Bucket + 服务端授权”设计：不依赖对象 ACL，也不假设 Bucket 已配置为私有之外的其他状态。R2 部署前确认 Bucket 未开启 Public Development URL 或公开自定义域名，并只使用限定该 Bucket 的 Token；AWS 部署前检查 Block Public Access 与 Bucket Policy。应用不会在启动时探测或修改这些设置。

初始结构仍由原 user_version=1 的事务建立；版本 2 添加 chatTurns，版本 3 添加 deviceAuthorizations/deviceSessions，版本 4 添加工程来源与素材归属字段，版本 5 添加独立的 aiRequests 表，版本 6 不可逆删除旧手工 credentials 表。启动在验证密钥后按顺序执行事务迁移，当前版本为 6。清理不读取或打印密封值，既有用户、素材、任务、对话与审计字段均保留。旧版程序会拒绝更新后的数据库，回退时使用升级前的完整备份及旧密钥，或继续以前向修复版本恢复；不能直接下调版本号。回退程序时保留 cloud 目录，不把云端数据转换为旧单机配置。

备份时先停止该云端服务，再备份整个 cloud 目录，包括可能存在的 WAL/SHM 文件，并单独安全备份服务端密钥；S3 对象须同时备份，详见上方「素材迁移与备份」。不能只复制运行中的 state.sqlite。更换密钥前必须实现重加密迁移，直接改密钥会被启动校验拒绝。

当前文本与媒体只使用固定 NewAPI 协议和服务端按任务创建的内部短期令牌，不保留旧供应商适配器、用户手工 Key 或新旧模式开关。支付与充值只跳转当前站点的 `/console` 和 `/console/topup`，本工具不实现支付、订单或钱包。
