# 多用户后端

> 身份、模型调用、计费、音乐伙伴、设备授权及其验证记录已由 [Cloud SSO 规则](./cloudSso.md) 取代；本文其他涉及旧双站点直连的内容仅作历史记录，不能作为当前部署指引。素材对象存储、工程和工作区相关规则继续适用。

`apps/lite/server` 提供用户偏好、项目、私有素材、持久媒体任务与文本对话，作为服务端 OIDC 机密客户端（BFF）接入三租户 SSO，前端由 `apps/desktop/web` 的 Web 模式（`build/webWorkbench`）提供（旧 `apps/lite/web` 已移除）；身份、积分、充值、音乐伙伴和模型网关由 `apps/sso/server` 与 `apps/gateway` 承担。所有新模型生成经 SSO `/v1`，不向浏览器或桌面暴露上游凭据。

## 启动与配置

先使用根目录 `package.json` 指定的 Bun 版本安装依赖，执行 `bun run build:webWorkbench` 与 `bun run build:liteServer`。路由变更后先在 `apps/lite/server` 执行 `bun run routes`；构建不会隐式生成路由。完整部署还需要 `build/nodes` 与 `build/ext`，Linux 按根目录 `Dockerfile` 逐包构建，容器镜像的运行时版本由各 Dockerfile 独立固定。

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

站点 Origin、模型声明和音乐伙伴凭据仅由 SSO 配置，不由工作台读取；详见 [Cloud SSO 部署配置](./cloudSso.md#172-环境变量)。cloud 模式缺少任一必填 `CODA_S3_*` 配置时，服务在监听前直接退出，不会回退到服务器本地素材目录。切换 Bucket、Endpoint 或密钥前先按下方「素材迁移与备份」处理已有对象。

### 音乐伙伴部署

音乐伙伴授权、站点客户端凭据和回调由 SSO 管理，配置方式见 [Cloud SSO 音乐伙伴规则](./cloudSso.md#71-音乐伙伴授权)。工作台只以当前已认证的 SSO 会话调用 SSO，不配置站点伙伴密钥或旧工作台回调。历史伙伴任务只查不重发；新任务的伙伴专用来源上传和作品引用暂不开放。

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

上面是 Web 工作台 + R2 的启动变量示例：`CODA_CLOUD_ORIGIN`、`CODA_SSO_ORIGIN`、`CODA_WORKBENCH_CLIENT_SECRET`、`CODA_CLOUD_SECRET` 和四个必填 `CODA_S3_*` 缺一不可；`CODA_GATEWAY_ORIGIN` 未设置时与 SSO 同源。`CODA_SITE_A_ORIGIN` 与 `CODA_SITE_B_ORIGIN` 只在 SSO / 网关配置，不再传给工作台。这里不读取已废弃的 `CODA_ACCOUNT_ORIGIN`，也不使用 `CODA_SERVER_MODE` 或单机 Server 的 `start:server`。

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

配置完成后按上方命令启动 `apps/lite/server`。该进程始终初始化多用户工作台，不再使用 `CODA_SERVER_MODE=cloud` 或 `dev:server` / `start:server`；单机桌面 Server 不是云端部署入口。系统配置由服务端持有，用户设置不允许修改站点地址、供应商代码、磁盘路径或服务端密钥。

### 反向代理要求

- 反向代理必须保留原始 Host 与请求体语义，应用现有的 Host/Origin 校验不变。
- 转发上传时必须保留 `Content-Length`：缺少或改写长度会让上传直接返回 411；请勿把 `Transfer-Encoding: chunked` 转成未知长度的请求。
- 请求体上限至少 200 MB，且不要先把完整请求体缓存到磁盘再转发；服务端按声明的 `Content-Length` 边接收边写 S3，前置缓存只会额外增加延迟与磁盘占用。
- 上传响应统一带 `Connection: close`。代理若自行复用上游连接，需保证该响应头生效，避免未消费的请求体字节被当作同一连接的下一个请求。

`build:webWorkbench` 输出 `build/webWorkbench`，`build:liteServer` 输出 `build/liteServer`；Lite Server 只在 `/` 提供该 Web 工作台及其哈希资源。开发时分别启动 `dev:liteServer` 与 `dev:webWorkbench`，将 `CODA_CLOUD_ORIGIN` 配置为 Vite 实际地址（默认 `http://localhost:5173`）；自定义 `CODA_SERVER_PORT` 时两个进程要使用相同值。Vite 保留原 Host 代理 `/api`，不放宽来源校验。

Web 工作台首页只对已知的 `build/webWorkbench/index.html` 放开 dotfiles，`/assets/*` 静态目录仍为 `deny`。因此仓库检出位于 `.worktrees/...` 这类含点号目录段的路径时，`GET /` 仍能返回工作台页面，无需复制 `build/`；其他点号路径不会被静态服务暴露。

旧 `cloudWeb` 已移除。以下两段仅保留其历史 Service Worker 行为与离线验证记录，不是当前部署或操作指引；当前服务端通过 `/cloudServiceWorker.js` 注销旧 Service Worker。

历史记录：旧生产 cloudWeb 的 Service Worker 在联网安装时缓存首页和构建生成的静态资源，用于之后断网启动；不缓存 API、认证响应、素材或签名地址。首页导航优先请求网络，网络失败才使用缓存；只有同源、无查询参数的构建资源走静态缓存。本机音乐作品的音频和元数据另存于浏览器 IndexedDB，同一浏览器配置中的使用者可以从只读入口选择本机用户/工程分区读取，退出账号不等于删除这些副本。分区标识不是在线身份或授权证明，共享设备应考虑本机数据隐私；在线请求仍以服务端会话鉴权。

历史记录：旧离线专项用生产 cloudWeb 的 Vite preview（54323 端口）在内置浏览器完成缓存准备，停服并确认 curl 连接拒绝后关闭页面重新打开，进入了本机音乐作品只读入口。该浏览器分区没有作品，未实证作品保存或播放；该专项未验证真实 cloud 登录，后续音乐伙伴连接验证见上文。

## 身份与数据

注册、登录和鉴权都经过 `@coda/identity`。cloud 模式固定使用两个 NewAPI 站点（`siteA`、`siteB`），每站各有一个 `createIdentityService`，由 `apps/lite/server/src/utils/cloud/identity.ts` 按 `siteId` 路由登录、注册、验证码和双重验证；会话只按 `profile.issuer` 反查站点，不接受请求里的站点地址。服务端不再提供 `createApp({ identityProvider })` 单站点注入口。本地用户 ID 取自已验证的 issuer 和 subject，不接受请求中的 userId 或角色作为权限依据。

- 未配置 `CODA_SITE_A_ORIGIN` / `CODA_SITE_B_ORIGIN`、两个 Origin 相同或不是 HTTPS 根地址（本机验收允许 loopback HTTP）时，cloud 进程在监听前退出。
- 登录、注册、验证码和双重验证请求都必须带 `siteId`，缺省或未知值返回 400；该参数只用于选择站点，不参与后续鉴权。
- 双重验证默认调用官方 `POST /api/user/login/2fa`；只有站点显式设置 `CODA_SITE_A_VERIFY_PATH` / `CODA_SITE_B_VERIFY_PATH=/api/user/login/verify` 时才改走 `/verify`，不在一次登录中自动尝试两条路径。
- 预登录挑战绑定发起站点，用另一个 `siteId` 提交直接返回 400，不消耗验证次数，也不请求该站点的上游。
- 密码仅用于当前账号站点请求，不落盘；上游访问/刷新凭据与验证码流程使用 AES-256-GCM 加密，密文绑定记录类型和 ID。
- 浏览器只持有本站的随机 HttpOnly、SameSite=Strict Cookie；HTTPS 使用 Secure 和 `__Host-` 前缀，不返回上游 token。
- 退出只撤销会话所属站点；上游撤销失败返回 `upstreamSignedOut: false`，本地会话已删除。会话记录的 issuer 不在已配置站点中时，本地会话同样先删除并按未撤销上报。
- 用户偏好全量保存携带 `expectedRevision`，过期修订返回 409。旧手工 `credentials` 表由 `user_version=6` 不可逆删除，不再提供读取或保存用户 Key 的接口。
- 项目、素材、任务查询同时限定已认证用户。素材以不透明 ID 访问，接口不返回服务器绝对路径。
- 原单机设置、工作区、桌面和插件接口只在 local 模式注册。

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
- **公开入口的 401 不当作会话失效**：`login`/`verify`/`register`/`sendCode`/`options`/`device/start`/`device/poll` 返回 401 表示“这次操作失败”（例如密码错误），`sessionFetch` 不会据此触发全局登出；只有已认证业务请求的 401 才会让当前页回到登录页。
- **退出期间不提前开放登录**：退出进行中即使收到业务 401 也不打开登录页，避免迟到的退出响应清掉新站点 Cookie。

服务端另加一层可核对的预期身份一致性条件，防止跨标签页通知之外的旧页面提交：

- 前端在已认证后从 `IdentityUser.id` 设置预期身份，统一由 `apps/desktop/web/src/lib/webSession.ts` 的 `sessionFetch` 以 `x-coda-user` 头发出；不逐组件拼接，也不写入 localStorage。
- 服务端在统一中间层认证完成后比较该头与 `session.userId`，不一致时返回 409 并附 `x-coda-identity: mismatch`，不执行项目、素材、任务、设置、设备批准等任何写操作；前端收到后立即作废旧界面。写请求（非 GET/HEAD/OPTIONS）**必须**带该头，缺少标记的旧页面写请求同样 409。
- `GET /auth/me` 是身份探测端点（首屏与手动确认用），不受该头校验限制；其余读请求带错该头同样 409，避免旧身份读到新站数据。
- 退出接口额外核对 Cookie 会话记录的本地 `userId`：旧标签页的迟到退出（预期身份是 A、Cookie 已是 B）返回 409 且不清 Cookie、不删 B 的会话。
- 该头只是拒绝条件，不能用来登录或授权：Bearer 设备路径继续只由设备令牌鉴权，不读取该头；登录、注册、验证码、`options`、`sites/list`、`status` 等公开路径不受影响。读请求缺少该头仍按 Cookie 会话返回（向后兼容刷新后的首屏），带错该头则同样 409，避免旧身份读到新站数据。

### 站点列表与可用性

`GET /api/cloud/sites/list` 始终返回两个固定站点，字段为 `id`、`label`、`available` 和 `options`，不返回 Origin、密钥或管理配置：

- `available` 表示该站点本次 `GET /api/status` 查询是否成功，只用于当前展示和禁用交互，不代表站点被隐藏或删除。
- 查询失败的站点返回 `available: false` 与 `options: null`；另一站点独立返回自己的结果。单站故障不会让整个列表失败，也不会把两站都标成不可用。
- 登录与注册页面按 `available` 禁用对应站点并提示「暂时不可用」；故障恢复后重新读取即可恢复。`/sites/list` 自身不缓存故障状态（桌面账号状态会回退到最近一次成功的站点列表，但不改动本地凭据）。
- 登录页顶部始终提供「刷新站点列表」按钮，即使当前站点已有 `options` 也不隐藏。它复用同一把敏感操作锁与代数保护，手动触发、不轮询；站点恢复后无需整页刷新即可重新选择。
- **可观测性边界**：`apps/desktop/server/src/routes/cloud/sites/list.ts` 在路由内捕获单站异常并转换成 `available: false`，整个请求仍返回 200，因此不会进入 `app.ts` 的统一 5xx 日志（`云端请求失败 …`）。运维不能靠统一错误日志判断某站的 `options` 查询失败，只能观察 `sites/list` 响应或该站点自身的可用性。本阶段不为此新增日志。

### 权益映射与管理/充值链接

`GET /api/cloud/account/entitlement` 只使用当前会话所属站点的用户凭据，返回统一结构，不把上游原始字段透给页面：

| 字段 | 来源与实际语义 |
| --- | --- |
| `status` | `GET /api/user/self` 的 `status === 1` → `active`，其他 → `disabled`；额度为 0 不推断为 `expired` |
| `plan` | `group` 原值作为 `code` 与默认 `name` |
| `modelIds` | `GET /api/user/models` 返回的字符串数组去重保序；空数组表示无可用模型，不表示全部开放。`/v1/models` 只接受 `sk-` 令牌，登录用户 JWT 不走该路径 |
| `quota` | `String(quota)`，即剩余额度；`used_quota` 不参与。`quota: null` 表示站点未提供展示值，不是无限额度 |
| `manageUrl` | 当前站点 `${origin}/console` |
| `rechargeUrl` | 当前站点 `${origin}/console/topup` |

- 两个链接都来自服务端注册表中该站点的 Origin，页面只做外链跳转（`target="_blank"` + `rel="noopener noreferrer"`），不实现支付、充值或钱包表单，也不接受客户端提交的站点地址。
- 权益接口 401 表示当前工具会话失效，只用当前站点处理，不跨站点重试；上游不可达或返回 5xx 时返回 503，上游响应结构无法解析时返回 502；权益适配缺失返回 501，均不伪造 `active` 或额度。5xx 对外文案统一为「服务暂时不可用，请稍后再试」（由 `apps/desktop/server/src/app.ts` 的统一错误处理改写），上面 503/502 的内部分类只用于日志与排障，客户端不区分二者。
- 页面展示读取失败时如实提示失败原因，不显示缓存的旧站点权益，也不把缺失字段补成 0 或「无限」。

### 跨站点与资源错误语义

- 会话失效（Cookie 或设备令牌无效、会话记录缺失）统一返回 401，只清理当前用户的本地会话，不删除项目、素材或任务。
- 跨站点访问返回 403 或 404：用 A 的会话批准 B 的设备返回 403；用 A 的 `siteId` 轮询 B 的设备码返回 403；用 A 的会话读取 B 的项目、素材或任务时按资源不存在返回 404，响应不包含对象键、签名地址或另一站点的任何标识。
- 409 只用于真实状态冲突：设备请求已处理或授权记录已失效、请求标识内容冲突、偏好修订过期、项目仍有未结束任务、页面预期身份与当前会话不一致等。
- 429 用于登录、注册、验证码和设备轮询限流，按站点提示或 `Retry-After` 处理，不自动重试。
- 单站上游故障只影响该站点：`sites/list` 中该站 `available: false`、`options: null`，另一站仍可登录；已登录会话的权益请求返回 503，不把整体双站点描述为不可用。

## API 入口

所有路径以 `/api/cloud` 开头，沿用 `{ code, data, message }` 响应格式。写操作需要与 `CODA_CLOUD_ORIGIN` 完全一致的 Origin。

| 分类 | 接口 |
| --- | --- |
| 公共状态 | `GET /status`、`GET /sites/list`、`GET /auth/options?siteId=` |
| 注册与登录 | `POST /auth/register`、`POST /auth/sendCode`、`POST /auth/login`、`POST /auth/verify`（均需 `siteId`） |
| 权益 | `GET /account/entitlement`，返回当前会话所属站点的套餐、剩余额度、模型范围和充值/管理链接 |
| 已登录身份 | `GET /auth/me`、`POST /auth/logout` |
| 客户端设备授权 | `POST /auth/device/start`、`POST /auth/device/poll`；登录网页使用 `GET /auth/device/info`、`POST /auth/device/approve` |
| 用户偏好 | `GET /settings/get`、`PUT /settings/save`；旧 `credentials` 接口与存储已删除 |
| 项目 | `GET /projects/list`、`GET /projects/get`、`POST /projects/create`、`PUT /projects/rename`、`DELETE /projects/remove` |
| 素材 | `GET /assets/list`、`PUT /assets/upload`、`GET /assets/read`、`DELETE /assets/remove` |
| 媒体目录 | `GET /media/models` |
| 任务 | `POST /tasks/generate`、`POST /tasks/status`、`POST /tasks/cancel`、`GET /tasks/list`、`GET /tasks/get` |
| 文本对话 | `GET /chat/models`、`POST /chat/send`、`GET /chat/list`、`GET /chat/status` |
| 文本与 Agent 推理 | `GET /ai/models`、`POST /ai/generate`（SSE）；重复流式 requestId 返回 409/`duplicate_request` |

素材上传使用 `application/octet-stream` 原始二进制，查询参数为 projectId、name、mimeType，必须带正整数 `Content-Length`；可选 `clientRef`（UUID）和 `kind`（`input` 或 `export`）。同一用户、同一工程、同一 `clientRef` 且名称、声明大小、MIME 完全一致时返回原记录，不重复写 S3、不重复占配额；名称/大小/MIME 不匹配或记录仍在 `reserved`/`deleting` 返回 409。这是唯一上传入口：服务端边接收边写入 S3，不提供浏览器或桌面直传对象存储的接口。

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
- 已用真实 MinIO、隔离账号和真实浏览器验证：登录、项目、图片/音频/视频上传、预览、下载文件名、Range/206/416、删除、配额、S3 暂停与恢复、重启前后一致、跨用户 404、24 小时清理，以及迁移哈希一致和重启不重写对象；后续定向修复另验证了迁移冲突拒绝、空 Bucket 首次迁移、无对象 ACL、全局并发 429、别名与 BMP/TIFF 识别、缺失对象 409 与存储故障 503、点号路径下 cloudWeb 首页、上传 MIME 归一一致性和 local 启动隔离。MinIO 只作为 S3 兼容实现用于本机验证，不代表 Cloudflare R2：未验证真实 R2、真实 AWS、虚拟主机风格、临时会话令牌、HTTPS 生产 Endpoint 和真实付费生成。

### 工程来源、桌面接手与线上只读（Task 2 范围）

> 2026-11-03 起线上工程、桌面接手与显式上传已下线，工程只保存在本地设备，R2 只作 24 小时生成中继；以下为下线前的历史记录，现行规则见 [crossDeviceHandoff.md](./crossDeviceHandoff.md)。


- 云端只保存工程元数据和素材字节；完整工作台始终只在桌面，接手时由桌面重新生成空工作台。
- 桌面 `POST /api/desktop/cloud/projects/create`（本机）幂等补建：本地清单 UUID 作为 `id`，服务端按设备渠道写入 `origin:"desktop"`。网页 `POST /api/cloud/projects/create` 带 `origin` 字段会被严格校验拒绝（400），网页无法创建桌面工程。该补建只在桌面工程首次实际联网生成或显式导出时发生，普通新建/打开不创建云端记录。
- 桌面本机代理只开放固定动作：项目 `list/get/create`、素材 `list/download/upload`、文本 `models/generate` 与媒体 `models/generate/status/cancel`，没有通用 URL 透传或任意上游地址。`assets/read` 在本机下载路由中另有 `verify=1`/`discard=1` 两种凭据核对与清理模式，不新增 URL 或方法。
- 接手先写 `.coda.json` 与 `工作台1.json`；每个素材先检查目标路径没有未知同名文件，再登记 `state:"pending"`（`complete` 缺省 false）并原子写入清单；`assets` 父目录缺失时先确认并创建（mkdir 的“已存在”可接受，其他错误不吞）。开始一次新下载会清除清单中的旧下载实例，避免补下载响应丢失后误用上一轮实例。`kind:"generated"` 的本地路径固定为 `assets/generated/<assetId>.<ext>`，`input`/`export` 使用既定 `assets/<assetId>.<ext>`。
- 本机代理先把素材写入同目录 `.download-<transferId>.tmp` 临时文件，完整关闭并核对声明的 `Content-Length`（如有）后，通过同目录硬链接原子无覆盖发布最终目标，再在目标旁以 **exclusive** 原子写下载凭据（`formatVersion:2`、`projectId`、`assetId`、`transferId`、`size`、`sha256`），把同一下载实例 ID 随本机响应返回。目标或凭据已有同名文件都返回冲突，不覆盖也不删除；发布前失败只清理本次临时文件，发布后不按最终路径回滚。若目标已发布而凭据随后冲突，返回冲突并保留完整目标与既有凭据，不删除任何一方。
- 清单提交前客户端用 `verify=1` 和响应中的 `transferId` 核对：目标与凭据存在、工程/素材/实例一致、大小一致、实算 `sha256` 与凭据一致。核对通过才写带该实例的 `state:"pending", complete:true`，再写 `state:"ready", complete:true`。若下载响应或完成标记丢失，恢复核对可不带实例读取当前凭据并取回实例，再按同一提交流程补登记，不重新下载；`complete !== true` 的 pending 不能仅凭大小升级为 ready。
- `discard=1` 不是按后缀删除：它在目标、凭据和 `.coda.json` 的同一工作区业务锁内，用与前端相同的 `@coda/contracts/projectManifest` 严格解析真实清单，先核对已提交 `ready`、工程/站点/素材/路径/大小与下载实例。严格校验后凭据不存在时返回 `discarded:false`，这是幂等 no-op，不删除文件，也不再核对当前设备用户。实际存在凭据并可能删除时，才调用本机账号已认证 `me()` 核对 `manifest.userId`，并继续核对请求/凭据/清单三方 `transferId`；该用户核对仅保护本机清理，不替代云端授权。清单或凭据损坏、半绑定、非法路径、未知字段、pending、错实例以及确实需要删除时的错用户均返回 409 并保留文件；锁冲突同样不删除。旧 `formatVersion:1` 凭据没有实例 ID，只兼容同样无实例的旧清单，须先验证 JSON 结构、工程/素材归属、当前用户和 ready，目标仍存在时再核对实际大小与哈希；无法确认时保留。
- 凭据清理失败不再静默吞掉：错误交给本次接手调用方，已写入的 ready 不回滚，凭据保留；以后每次显式刷新遇到 ready 或 `pending+complete:true` 且大小一致的记录都会重试清理。若删除已成功、仅响应丢失，下一次看到凭据不存在会按 `discarded:false` 的幂等 no-op 处理。ready 素材缺失时可先按上述 ready + 实例规则清理残留凭据，再 exclusive 补下载；pending 不能借 discard 清理或绕过未完成状态，不得把任何失败都写成可恢复。
- 缺省 `state` 与 `complete` 按 `ready`/已完成兼容旧清单。清单命中时仍实读本地文件大小：`ready` 或 `pending+complete:true` 且大小一致才登记 ready 并跳过；文件存在但大小不符时停止并保留原文件。未知同名素材或凭据一律停止且不认领，`exclusive` 409 也不会建立归属。
- 凭据是本机可信文件系统内的**未签名恢复证明**，不是授权、签名或防篡改机制；能同时改写素材和凭据的本机用户可以伪造它。ready 普通刷新只核对文件大小并重试凭据清理，不重新计算哈希，因此凭据删除后的同尺寸替换不会被发现。未完成 pending 若凭据缺失、损坏或哈希不符则停止并保留原文件，不会仅凭大小认领。
- 首次接手只允许空目录或同 `projectId`、同 `origin`、同绑定的未完成清单。同一已绑定工程的显式刷新复用同一入口：补下载云端新增素材、补齐本地缺失的素材；不做自动轮询或通用双向同步。
- 清单一旦创建成功就保留：失败、取消或 `mkdir assets` 之后中断都靠清单、`pending` 记录和下载凭据恢复，不会删除清单来制造“空目录”。素材临时文件下载中断、写满或关闭失败时，最终目标尚未发布，只清理本次临时文件，不登记完成；最终目标或凭据发布后不按路径回滚，不递归删除目录或用户文件。
- 清单的 `siteId`/`userId` 必须同时为空（仅离线桌面工程）或同时为有效绑定；半绑定视为损坏。首次绑定后写死，换站或换用户只提示，不另建工程。清单不是授权依据，云端仍按会话与 `userId + projectId` 重新校验。
- Fix round 4 已用隔离 Garage/NewAPI、真实 cloud 与桌面 `createApp` 本机 HTTP、真实 Chrome 执行客户端模块验证：同名目标/凭据冲突不覆盖，下载前/中失败不删既有凭据，错误工程/素材/实例与 pending 的 discard 均 409，后续下载的新凭据不被迟到清理，损坏 JSON 不修改文件，完成标记窗口可恢复，ready 残留清理失败后重试成功，ready 缺失素材可补，未知同尺寸文件仍拒绝，旧 v1 凭据按兼容路径核对。另用真实 20 MiB 下载确认持锁期间 discard 返回 `409/EBUSY`，完成后迟到清理仍保留新凭据。未制造磁盘写满或真实进程崩溃；未验证真实 R2、Windows/Intel、正式安装包或付费生成。
- Fix round 5 复用了同类隔离环境：先在旧实现实测半绑定清单被错误清理、同名替换文件在失败后误删；修复后实测下载中外部同名目标与凭据在冲突后原字节保留，目标发布后凭据冲突保留完整目标与既有凭据。半绑定、非法路径、未知字段、MIME 派生路径不符、错用户、pending、损坏 JSON、迟到实例均为 409 且凭据不变；正确 ready + 实例 + 当前用户与 v1 兼容路径可清理。真实 20 MiB 下载再次验证 `409/EBUSY` 和迟到实例保护；真实 Chrome 验证完成响应丢失后 `promoted:1` 且不重下、缺失 ready 素材 `repaired:1`。未制造真实磁盘写满或进程崩溃；未验证真实 R2/AWS、Windows/Intel、正式安装包或付费生成。

### 集中接力验证（2026-10-26）

本次改用全新 SeaweedFS S3 与两个全新 NewAPI volume，完成真实 PNG 上传、桌面下载 SHA-256 核对、两个 H.264 export 上传及幂等配额。匿名 Bucket 读取为 403；实际 S3 对象树只有 `users/<userId>/projects/<projectId>/assets/<assetId>` 形式的 3 个媒体对象，没有画布或清单。并发首次上传出现 201 与 reserved 409 后，同 `clientRef` 重试返回同一素材，未重复占用用户配额。SeaweedFS 结果不扩展为真实 R2/AWS 验收。

真实工作区锁冲突返回 409 时，观测到一次原始上游 `ReadableStream.cancel()` 透传调用，未发布文件。退出桌面后，严格清单校验后的无凭据 discard 返回 `discarded:false` 且文件哈希不变，实际证明该路径不再要求当前设备用户。接手/上传恢复使用 `files.list()` 返回的规范化目录，避免 macOS `/tmp` 与 `/private/tmp` 不一致。

本次只停止容器并保留卷，未执行卷恢复、真实旧素材迁移或备份恢复演练；这些仍属未验证范围。完整主链路与未验证项见[跨端工程交接](crossDeviceHandoff.md#2026-10-26-集中验收)。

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

`POST /ai/generate` 使用独立 `aiRequests` 记录承载 OpenAI Completions SSE，支持声明的文本 delta、工具调用和 usage；`aiContextSchema` 最多支持 128 个工具，工具名匹配 `^[a-zA-Z0-9_-]{1,64}$`。重复 requestId 一律返回 409/`duplicate_request`，不重放流、不重新计费，新请求必须由用户明确发起。付费 POST 不自动重试。上游在产生任何文本、推理或工具调用增量前返回真实 HTTP 4xx（429 除外）时，`aiRequests` 记为 `failed`，保存脱敏拒绝原因并通过 SSE `error` 事件返回客户端；网络异常、超时、429、5xx 或已产生流式增量后的中断仍记为 `unknown`。内部短期令牌在 `succeeded`、`failed`、`unknown` 和中止时均执行撤销。

桌面 `/api/ai/models` 与 `/api/ai/generate` 保留本机页面协议，内部只经设备 Bearer 的受限 `cloudFetch` 调 SaaS；`fetchDesktopAi` 在 4xx 时拼接服务端返回的最多前 3 条校验明细，并在流式 `error` 事件中透传具体拒绝原因。本地文件参考和 Agent 工具仍在桌面处理，不把绝对路径或本地工具执行能力发送到云端。

ACT：非流式对话每用户最多同时执行 1 条、保留 10000 条记录；上下文取当前项目最近 20 条成功记录，历史最多 64000 字符，输入最多 32000 字符，输出请求上限 4096 token。非流式 `chat/send` 仍不提供多模态、工具调用或流式分支，Agent SSE 能力以各文本模型的部署声明为准，未声明 `streaming`/`toolCalls` 时不从模型名反推，也不自动换模型。

网页在提交前把原请求标识及正文存入按用户、项目、类型区分的 localStorage；写入失败时停止提交，不保存 API Key 或身份令牌。断线或刷新后先查询原请求，用户也可明确选择「按原标识确认提交」，始终沿用同一 requestId 及正文。收到受理结果后清理本机记录。退出不删除尚待确认的记录，以便同一账号恢复；使用共享设备时应保留对浏览器本机数据的隐私意识。

账号切换会卸载旧页面、清空显示状态并拒绝旧账号在途结果。偏好保存继续使用修订号；主题不覆盖用户的其他偏好。素材按页读取；轻量生成表单先支持文本生成及视频首尾帧，首尾帧选择器读取当前项目最近 100 项素材中的图片。图片参考目前未开放，不提供选择入口；未覆盖完整客户端的全部参数或多模态引用能力。

## 客户端账号接入（macOS 功能收尾）

完整客户端在「设置 → 账号」发起登录，打开 cloud 网页。用户按原有站点流程登录，核对两端短码后确认设备；确认成功后网页直接通过 `coda://login?siteId=<siteId>&id=<id>` 唤起本地客户端并立即拉取授权结果自动完成登录（协议链接不含令牌或校验值，未注册协议或拦截时仍由客户端约每 2 秒轮询与窗口切回前台兜底完成登录并激活窗口）。密码、验证码和外站刷新凭据仍由云端身份模块处理，不经本机登录表单传递。

客户端的 `CODA_DESKTOP_ACCOUNT_ORIGIN` 指向自有 cloud 服务根地址，生产必须使用 HTTPS，本机验证可用 loopback HTTP。通过项目桌面构建、打包及发布脚本构建 ARM/Windows 或 Intel 兼容版本时必须显式设置该变量，避免重新打包时静默丢失账号服务；确实不需要账号服务时显式设置为空字符串。直接调用主 Electrobun CLI 不经过该校验，须自行设置该变量。运行环境同名变量优先。桌面开发默认数据目录仍为仓库 `data/`，显式 `CODA_DATA_DIR` 会被保留。

本机仅在真实桌面宿主提供 `/api/desktop/account/{status,start,poll,me,logout}`。所有请求检查本机连接、同源信息及 `x-coda-desktop`、`x-coda-workspace`；远程设备连接模式不提供这些本机账号能力。接口不允许指定任意外站地址，也不把设备凭据返回给页面。

授权请求包含 SHA-256 challenge 和由本机宿主持有的 verifier，十分钟失效。`start` 与 `poll` 都必须带 `siteId`，授权记录在加密密文中保存该站点；用另一站点会话批准返回 403，用另一 `siteId` 轮询返回 403。匿名 start/poll 有限流，网页 info/approve 需要已验证身份；设备令牌不能用来确认另一设备。重复领取尚未确认的授权返回同一凭据，首次持该凭据认证后清理领取副本（授权记录只保留 `siteId`，不再保留令牌密文）。未确认领取的凭据最多存续十分钟，确认后受原网页会话期限约束。当前原网页登录最长通常为七天，受外站期限进一步限制。

授权记录的生命周期分两段，不能按挑战期限一把清掉：

- `start` 只清理**没有被有效 `deviceSessions` 引用**的过期授权记录（`expiresAt <= now AND NOT EXISTS (SELECT 1 FROM deviceSessions WHERE requestId = deviceAuthorizations.id)`）。已确认的长期设备仍要读该记录的密封 `siteId` 做 issuer 校验，所以任一站点（甚至另一站）发起新的 `device/start` 都不能让它失效。
- 1000 条短期挑战容量只统计 `state='pending' AND expiresAt > now`。长期 `consumed`/`approved` 记录不占挑战配额，不能通过反复登录把正常授权请求挤成 429。
- 设备会话到期或被撤销（`deviceSessions` 删除）后，对应授权记录在下一次 `device/start` 时随过期清理删除；授权与设备都不会跨站点复用。

缺少站点信息的历史授权记录（早期版本，或密文不含 `siteId`）按登录失效处理并返回 401，使客户端按约定清理本机凭据，而不是反复重试。

设备会话关联原网页会话，继续走外站身份检查与共享刷新流程，不复制刷新凭据。网页退出会级联撤销关联设备；`Authorization: Bearer <设备凭据>` 的退出只撤销该设备，并可在外站临时不可用时执行。设备请求不接受同时混入 Cookie。

本机数据目录下的 `account/` 保存 `0600` 密钥文件和按 cloud Origin + `siteId` 区分的加密记录；目录为 `0700`，文件名与 AES-256-GCM 的 AAD 都绑定站点，保存使用原子覆盖。该实现使用私有文件而非系统钥匙串，依赖本机用户与文件权限边界。密钥损坏或缺失不清空已有记录，恢复时需保留原密钥与加密记录。当前同样只支持单进程使用同一数据目录，进程内账号操作顺序执行。新项目不读取旧单站点记录 `state<hash(origin)>.json`，也不迁移或删除它们。

本机退出先清理本机记录，再尝试撤销云端设备授权；云端暂未确认撤销时明确反馈。普通设置、localStorage 不保存账号凭据。工程与模型调用经受限设备代理使用当前站点，不提供用户手工 API Key；支付与充值只跳转当前站点页面，不在本机实现。

本机账号请求统一设置二十秒超时；连接失败返回 HTTP 503 和中文提示，保留已有凭据。服务恢复后可直接刷新身份；仅在身份接口明确返回 HTTP 401 时清理失效的本机登录。

已验证 macOS ARM 原生开发客户端的密码加密登录、真实 TOTP 双重验证、设备确认、拒绝、取消后迟到确认不登录、断网保留与恢复、客户端退出不影响浏览器、网页退出使关联设备失效。结束原客户端进程后以同一数据目录启动新进程和新监听端口，账号恢复无需重新授权；未将开发宿主的系统菜单退出行为计为通过。另已验证错误 verifier、匿名确认、重复领取、设备身份及本机请求头边界等实际 HTTP 行为。

本轮按确认范围完成 macOS 收尾，Windows/Intel 留待后续实机验收；正式安装包签名/公证、外网 HTTPS 和站点图形验证码未计为通过，不据此宣称跨平台或正式发布就绪。验证使用隔离的真实本机 NewAPI 与临时账号，未配置付费模型密钥，未修改线上服务或已有 Docker 容器。

### 双站点身份、权益与设备验证范围

以下按“真实页面/HTTP 实测”“仅代码分支确认”“未验证”分别记录，后两类不计入通过范围。

**真实页面或真实 HTTP 实测通过**（两个互相隔离的真实 NewAPI 实例、各自独立数据库、真实 HTTP、真实浏览器、macOS ARM 开发客户端）：

- 同一用户名在两站分别注册/登录，得到不同 `userId`；A 的项目在 B 不可见，A 的会话读取 B 的项目、任务或素材返回 404，不泄露内容。
- 登录、刷新、退出按站点独立；退出 A 不影响 B 的网页会话与 B 的设备凭据。
- 网页换站：必须先在 B 登录页重新登录；A 退出后 `/auth/me` 401 且清 Cookie，切到 B 后表单为空，B 登录后只看到 B 的项目，刷新后仍是 B。该实测覆盖“先退出再登录”和“普通刷新不串站”。
- 桌面分别完成 A/B 按 `siteId` 的设备授权与冷启动恢复；A 的会话批准 B 的设备返回 403，B 的设备令牌不能访问 A。桌面一次只显示并使用当前选中站点的凭据，另一站凭据是可恢复的持久化状态，不是网页的同 Cookie 双活动会话。
- 两站「账号设置」分别显示真实 `status`、`plan`、模型数量、剩余额度和该站点的 `/console`、`/console/topup` 链接；刷新和重新登录后不串站。模型为空时显示「当前没有可用模型」。
- 刷新锁：在真实浏览器里用当次会话的一次性 `fetch` 拦截让 `settings/get` 失败、并把 `account/entitlement` 延迟 4 秒（未写入仓库），观察到「重新读取」在权益请求结束前保持禁用、连续点击 3 次只产生 1 次权益请求，权益请求本身仍打到真实服务端并正常渲染。该拦截只存在于这一次浏览器会话，不是 mock 上游接口。
- 默认官方 `/api/user/login/2fa` 完成验证；显式配置 `/verify` 的站点只走 `/verify`，没有自动回退，未配置的另一站仍走 `/2fa`。
- 单站停机时 `sites/list` 中该站 `available: false`、`options: null`，另一站仍可正常登录；该站权益请求返回 503。
- 设备授权生命周期（终审修复轮，隔离数据目录 + 两个真实 NewAPI）：设备确认并领取令牌后，只把该授权记录的 `expiresAt` 在隔离库中改为过去（人工只调整挑战期限，未 mock 接口），再由另一站点发起真实 `device/start`；原设备 `GET /auth/me` 与 `projects/list` 仍 200，授权记录保持 `consumed`。把该 `deviceSessions.expiresAt` 改为过去后设备 401 且会话被清，下一次 `device/start` 时授权记录被清。容量 SQL 改为只统计 `state='pending' AND expiresAt>now` 已由复审代码确认；**没有**执行“1000 个有效 pending 触发 429”的规模压测，不能据此声称已验证该上限。
- 慢退出（终审修复轮，真实页面 + `docker pause` 隔离 NewAPI）：暂停上游后点击退出，期间不出现登录页；恢复后退出完成并如实提示「本站已退出，账号站点暂未确认退出」。本轮只验证到“退出完成后回到登录页、再登录 B 成功”，**没有**在同一时序里观测“B 登录之后 A 的迟到退出响应到达”这一跨步后果。锁覆盖请求与结果（`runCookieChange` 内），`clearUser()`/`accept()` 在锁返回后执行，界面更新不属于锁区间。另以真实 HTTP 验证：Cookie 已是 B 而预期身份仍是 A 时 `POST /auth/logout` 返回 409、不下发清 Cookie 头、B 会话仍 200。
- 多标签页共享 Cookie（终审修复轮，同一浏览器上下文两个标签页）：两页都在 A 时，在标签页 1 退出并登录 B，标签页 2 同步为 B，不再展示 A 的界面；用带 A 预期身份的旧请求写 B 会被 409 拒绝（`x-coda-identity: mismatch`），B 不产生错位项目；正常 B 写请求 201。
- 普通 401 无 Cookie 副作用（复审修复轮，真实 HTTP）：无 session 的 `GET /auth/me` 与伪造 session Cookie 的请求返回 401，响应**不含** `Set-Cookie`；密码错误的公开 `POST /auth/login` 同样 401 且不含 `Set-Cookie`，之后的 `GET /auth/me` 仍按现有会话返回 200。持有真实 flow Cookie 时该 401 之后仍可用同一 flow 完成 `POST /auth/verify` 得到 200。显式 `POST /auth/logout` 仍下发两条清 Cookie 头且会话随后 401。
- 普通双标签页 2FA（复审修复轮，真实浏览器 + 真实 NewAPI，隔离库手工写入 TOTP secret）：页 1 用密码登录拿到 `challenge`，页 1 用真实 TOTP 完成 `POST /api/user/login/2fa` 登录成功。页 1 提交的流量确认 flow Cookie 未被另一页的 401 清掉（响应 `cleared:false`）。
- **更正**：该轮记录的“页 2 收到 `unchanged`/`identity(B)` 事件”与当时的代码不一致（challenge 与退出当时实际广播 `signedOut`），且只覆盖了单次顺序转换，没有覆盖两页同时提交与晚到旧通知。这些结论不再作为证据，见下方第三轮。
- 失败/注册/站点恢复不串状态（复审修复轮）：错误密码登录返回 401 后，其他标签页的既有会话仍 200；注册（公开路径）返回 201 且既有会话不变；站点恢复后登录页手动刷新即可重新选择。

简化架构轮（第三轮，隔离数据目录 + 两个真实 NewAPI，另起 5193 端口）：

- 退出无响应：停止 SaaS 后点击退出（请求未到达服务端），发起页整页重载后按真实 Cookie 恢复为已登录用户，其他标签页同样按真实 Cookie 恢复；没有出现“一页工作台、一页登录页”的分裂，也没有伪报退出成功。恢复 SaaS 后两页一致。
- 并发转换：页 1 用正确密码登录、响应已返回 200 但延迟 5 秒交付，期间同上下文广播 `transition`；页 1 的登录结果未被丢弃，最终按真实 Cookie 显示该用户（同一场景在旧构建上会停在登录页而 Cookie 已属于该用户）。
- 普通双标签页 2FA：页 1 拿到 challenge，页 2 收到 `changed` 后重载、flow Cookie 未被清除；页 1 用真实 TOTP 完成登录，页 2 重载后为同一身份。
- 边界：错误预期身份写 409、正常写 201、B 读 A 素材/任务 404；普通 401 与密码错误登录均无 `Set-Cookie`；显式退出下发两条清 Cookie 头；身份不符的退出 409 且会话仍 200；保存 `dark` 主题后重载，页面主题为 `dark`。
- 写请求缺少 `x-coda-user` 返回 409；身份一致时写请求 201、读请求 200；读请求带错身份 409。Bearer 设备路径不受该头影响。桌面设备全链路（本机客户端）本轮未重跑，只验证了服务端设备令牌的 `me`/`projects` 行为。
- 登录页「刷新站点列表」在站点停机→恢复后，同一页面手动刷新即恢复可选，无需整页刷新。
- 注册流程「发送注册验证码」：在隔离 NewAPI 容器临时打开邮件验证后，失败响应后密码输入仍保留（修复前同场景密码被清空）；`emailVerification` 默认关闭，其他站点未启用该功能。

恢复顺序修复轮（第四轮，隔离数据目录 + 控制方提供的真实 NewAPI `3121/3122`，自起 5195 端口）：

- 排队丢表单（N8）：前一页先持锁且其登录响应延迟交付，后一页在其锁内提交 2FA 账号并排队。旧构建下后一页被补偿重载、challenge 表单丢失（数据库遗留 1 条未使用的 `loginFlows`，页面显示前一页用户）；修复后同场景保留 challenge，并用真实 TOTP 完成 `POST /api/user/login/2fa` 登录，前一页重载后为同一身份。
- 失联计时器（N9）：一页用真实原生锁执行真实请求并保持 50 秒，另一页在该页取得锁后广播 `transition` 后不再发 `changed`。45 秒到期时持锁页没有被 reload（页面内变量仍在），锁在 50 秒后正常释放；该观察的局限见下方「仅代码分支确认」。
- 恢复提示（N7）：写入恢复提示后整页重载，`/auth/me` 200（身份有效）时 `[role=alert]` 仍显示该提示（旧构建的 `authenticated()` 会清空它）；未登录时同样保留。恢复本身失败时的合并文案只有代码确认。
- 回归：普通双页 2FA 可用且 flow Cookie 未被另一页清除；错误预期身份写 409、正常写 201、B 读 A 素材/任务 404；普通 401 无 `Set-Cookie`、显式退出仍清两条、身份不符的退出 409 且会话仍 200。

启动身份读取配对修复轮（第六轮，隔离数据目录 + 真实 NewAPI `3121/3122`，自起 5199 端口）：

- N12：旧实现在 `navigator.locks.request()` 返回后、外层 `finally` 里才读完成水位。用页面内包层拉长“锁已释放、收尾未执行”的窗口，并让另一页在该窗口内完成真实登录后，修复前页面 `/auth/me` 已随 Cookie 变为 200（用户 `n10x`）却停在登录表单，`localStorage` 水位为 `1`；修复后同场景恢复正常工作台。该窗口是人为拉长的，不能据此认为自然时序下已稳定复现。
- 回归：写请求缺 `x-coda-user` 409 / 正确头 201 / 错位头 409、B 站会话读 A 站项目 404、普通 401 无 `Set-Cookie`、显式退出两条清 Cookie、身份不符退出 409 且会话仍 200、普通 2FA 用真实 TOTP 完成、另一页持锁 6 秒期间本页 `/auth/me` 在锁释放后才发出。

**仅代码分支确认（无专项实测）**：

- `quota: null` 时页面显示「站点未提供额度信息」：NewAPI `/api/user/self` 始终返回 `quota`，本轮无法在不改上游的前提下制造该响应，文案未在真实页面观察到。
- 慢 2FA 响应跨切换：本轮验证了普通 2FA 的跨标签页流程，但没有制造慢 2FA 响应复测。
- 失联计时器的完整分支：第四轮的验证是“真实原生锁 + 真实 45 秒等待”，但当时广播的消息不含合法 revision，且未经过 `runCookieChange()`，所以不能证明计时器真的进入了 `applyResult()`（消息可能被修订号比较忽略）。本轮仍未构造“经过包装入口的慢请求 + 真实 45 秒计时器”场景，相关结论只到代码路径。
- 新页面在转换进行中打开：本轮用真实慢登录（上游暂停）验证了 `boot` 的读锁会等待在途写锁，但未构造“上一轮 changed 触发 reload 后立即进入下一轮”的精确窗口。
- 1000 个未过期 `pending` 触发 429 的容量上限未做规模压测。
- 两页真正同一毫秒的极端并发未逐次命中；本轮用“先持锁 + 响应延迟交付 + 同上下文通知”覆盖了排队与会话转换交叠。

**该身份专项未验证**：Windows/Intel、正式安装包签名与公证、真实 Cloudflare R2/AWS、真实 Turnstile、站点登录 OAuth、慢 2FA 响应的专项复测，以及真实付费模型调用。音乐伙伴 OAuth 的隔离验证范围见上文「音乐伙伴部署」。

## 当前容量与运维边界

ACT：本阶段单进程运行，最多同时处理 2 个生成任务，同一用户最多 1 个；每用户最多 20 个待处理任务、1000 个活动项目、10000 个素材和 10000 条任务记录。扩大规模时应替换调度与归档实现，同时保留幂等收据。

SQLite 使用 WAL、FULL 同步提交和独立运行锁数据库；相同数据目录的第二个进程启动会失败，进程退出后操作系统释放锁。未完成上传和待删除素材会在启动时重新清理，清理成功前不释放配额。

全部媒体读写路径仍按“私有 Bucket + 服务端授权”设计：不依赖对象 ACL，也不假设 Bucket 已配置为私有之外的其他状态。R2 部署前确认 Bucket 未开启 Public Development URL 或公开自定义域名，并只使用限定该 Bucket 的 Token；AWS 部署前检查 Block Public Access 与 Bucket Policy。应用不会在启动时探测或修改这些设置。

初始结构仍由原 user_version=1 的事务建立；版本 2 添加 chatTurns，版本 3 添加 deviceAuthorizations/deviceSessions，版本 4 添加工程来源与素材归属字段，版本 5 添加独立的 aiRequests 表，版本 6 不可逆删除旧手工 credentials 表。启动在验证密钥后按顺序执行事务迁移，当前版本为 6。清理不读取或打印密封值，既有用户、素材、任务、对话与审计字段均保留。旧版程序会拒绝更新后的数据库，回退时使用升级前的完整备份及旧密钥，或继续以前向修复版本恢复；不能直接下调版本号。回退程序时保留 cloud 目录，不把云端数据转换为旧单机配置。

备份时先停止该云端服务，再备份整个 cloud 目录，包括可能存在的 WAL/SHM 文件，并单独安全备份服务端密钥；S3 对象须同时备份，详见上方「素材迁移与备份」。不能只复制运行中的 state.sqlite。更换密钥前必须实现重加密迁移，直接改密钥会被启动校验拒绝。

当前文本与媒体只使用固定 NewAPI 协议和服务端按任务创建的内部短期令牌，不保留旧供应商适配器、用户手工 Key 或新旧模式开关。支付与充值只跳转当前站点的 `/console` 和 `/console/topup`，本工具不实现支付、订单或钱包。
