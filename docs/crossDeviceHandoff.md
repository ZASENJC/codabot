# 跨端工程交接与最终模型边界

本文描述工程清单、素材与跨端使用的当前规则。身份、站点配置和模型网关的现行职责以 [Cloud SSO 规则](./cloudSso.md) 为准；[NewAPI 接入契约](./newApiIntegration.md) 仅保留上游协议和历史实现，运行配置另见 [多用户后端](./cloudRuntime.md)。

设备状态展示以当前在线状态为准：离线客户端的 `connectedDeviceId` 只是上次连接记录，不能显示为仍已连接。云端客户端连接本机的标记还须核对本机控制连接；内网直连不依赖云端控制连接。注册或心跳超时须显示具体错误及重连状态，不能无限停留在无错误的“正在连接”。

桌面注册帧携带 `primary`、`primaryDirectory`、`lanAddresses` 时，Web 中继必须部署支持这些字段的版本。注册和状态帧保留对已知字段的类型、长度和身份校验，忽略未来版本的额外元数据；旧 `strictObject` 中继会在认证前拒绝新版注册帧，表现为电脑离线。仅验证 WebSocket 能升级不足以证明注册成功，验收还须覆盖登录、设备在线、项目访问及本机读写。

## 1. 工程位置与来源

工程只保存在一台实际设备上：桌面客户端、手机或用户在桌面版 Chrome/Edge 中选择的本地文件夹，服务端不保存工程文件。桌面上的工程可经跨端接力（见第 4 节）在线上 Web 或手机浏览器中打开继续，文件仍在桌面。每个工程有不可变的 `projectId`；目录只是存放位置，移动目录时新旧 `.coda.json` 的 `projectId` 必须相同。

- 新建工程（含线上 Web 新建）一律是 `origin:"desktop"`，不绑定账号；切换账号、租户或离线使用自定义供应商都可继续使用该工程。接力按桌面与页面的登录账号判定，不写入清单。
- `origin:"cloud"` 只存在于旧线上接手功能下线前接手到本地的工程：照常作为本地工程打开和编辑，清单不被改写；联网生产仍按清单绑定的站点与账号核对，不一致只提示、不静默改绑或新建。

## 2. 严格工程清单与素材路径

`.coda.json` 由 `@coda/contracts/projectManifest` 统一解析，包含 `formatVersion:1`、`projectId`、`origin`、`siteId`、`userId`、`canvas` 和 `assets[]`。前端继续通过 `apps/desktop/web/src/lib/projectManifest.ts` 复用同一解析器和 `useWorkspaceFiles`，没有第二份 schema。

- 未知字段、非法 UUID、非法来源、绝对路径、路径逃逸、非 `assets/` 路径、重复素材 ID 或路径均拒绝，不静默修正。
- `siteId` 与 `userId` 必须同时为空或同时有效；半绑定视为损坏。它们只用于错站提示，不是授权依据。
- 新建离线桌面工程分配新的本地 UUID 和 `origin:"desktop"`；无清单旧目录首次导入不会继承既有绑定。已知工程的清单缺失必须报错。
- 素材 `kind` 为 `input`、`generated` 或 `export`。路径由 `assetPath()` 统一派生：
  - `generated`：`assets/generated/<assetId>.<ext>`；
  - `input` / `export`：`assets/<assetId>.<ext>`。
- 云端 S3 对象键仍是 `users/<userId>/projects/<projectId>/assets/<assetId>`，不使用本地相对路径或原始文件名。

## 3. 线上 Web 的本地文件夹与生成中继

- 线上 Web 用 File System Access API 访问用户选择的本地文件夹，目录参数为 `local:<uuid>` 句柄键，句柄只存在本浏览器的 IndexedDB。`useWorkspaceFiles` 在 Web 模式改用 `apps/desktop/web/src/lib/localDirectory.ts` 适配器，状态码与 `EEXIST`/`ENOENT`/`ESTALE`/`ENOTEMPTY`/`EBUSY` 等错误码与桌面 `/api/workspaces/files/*` 一致。读写权限只在用户点击打开项目时申请；刷新后未授权时工作台回到首页。Safari、Firefox 与手机浏览器在登录前提示改用 Chrome/Edge。
- 生成接口经 `apps/desktop/web/src/lib/webRelay.ts` 中继：首次生成按清单 `projectId` 在服务端登记工程（只是素材与任务的归属，不含文件）；参考素材从本地读出上传为 `kind:"input"` 素材，上传标识由任务标识与素材位置派生，重试幂等；纯文本参考文档在本地读出后以文本提交。
- 任务结果存为 `kind:"generated"` 素材；页面查到结果后下载写入本地 `assets/generated/<assetId>.<ext>` 并登记清单（同一工程在跨标签页锁内串行，已落盘不重复下载），结果路径改回本地路径。写入失败时任务按失败展示原因，保留期内恢复该任务会重新下载。
- `input`/`generated` 中继素材创建 24 小时后由服务端每小时清理删除；工程仍有排队或运行中任务时顺延。本地文件是唯一副本。

## 4. 跨端接力

接力让线上 Web（电脑或手机浏览器）打开桌面本机的项目继续操作。项目文件夹始终留在桌面，云端不保存工程文件或副本；桌面需要在线、打开 Coda Bot 并登录与页面相同的账号。

- **传输**：参照 [yetone/alma-relay](https://github.com/yetone/alma-relay)（MIT）的 protocol 2。桌面登录后由 `apps/desktop/server/src/utils/mobileLink/cloudRelay.ts` 主动连一条 WebSocket 到 Web 工作台 `/api/cloud/relay/agent`（`CODA_DESKTOP_WORKBENCH_ORIGIN`）并保持；中继 `apps/lite/server/src/utils/cloud/relay.ts` 挂在同一监听端口，只在内存中转发，按 `userId + deviceId` 隔离。浏览器请求按帧在这条连接上多路复用：JSON 控制帧（`hreq`/`hreqend`/`hres`/`hend`/`herr`/`hcancel`/`hack`）与二进制数据帧 `[kind:u8][idLen:u8][id][payload]`，上传与响应都按 256 KiB 分块边读边转，每个请求最多 4 MiB 未确认，浏览器读得慢时桌面自然放慢。每台电脑最多 256 个并发请求，事件流等常驻请求不占用其他请求的通道；浏览器离开时中继发 `hcancel`，桌面中止本机请求。请求发完后 120 秒没有响应头返回 504。
- **两种链路（管理员在 SSO 后台“跨端接力链路”切换，默认服务器原生）**：服务器原生链路下请求经上述 WebSocket 由 Web 工作台转发。Worker 链路下数据改经 Cloudflare Workers 中继 `apps/lite/relayWorker`（按“用户 + 电脑”划分的 Durable Object，默认建在离电脑最近的机房，电脑连接用 WebSocket 休眠、心跳由运行时直接应答，帧协议相同）：Web 工作台仍负责在线状态、开关与鉴权，并用 `CODA_RELAY_TICKET_SECRET`（与 Worker 的 `RELAY_TICKET_SECRET` 相同）以 AES-256-GCM 密封签发票据——电脑票据只在接力开启时经控制连接签发，有效 5 分钟、每 4 分钟换新；浏览器经 `/api/cloud/relay/open` 拿到 60 秒内有效且只能用一次的进入票据，Worker 立即经 `/api/cloud/relay/renew` 换成 5 分钟的浏览器票据写入本域 `__Host-codaRelay` Cookie。Worker 对写请求每次回 Web 工作台续签（实时核验工作台会话），读请求在票据有效期内本地校验、过期后续签；浏览器票据过期超过 12 小时不再续签。`/assets/` 下带哈希的文件按“用户 + 电脑 + 路径”缓存在 Cloudflare 节点，不跨用户共享。切换链路后已在使用的接力会回到线上 Web 重新进入。链路只对已登录用户可读（`/api/sso/account/relay`）。
- **鉴权**：桌面连接后 10 秒内用工作台设备令牌注册（实时 introspect 核验），之后每 4 分钟用新令牌重新核验，超过 10 分钟未核验或 90 秒没有任何帧即断开；桌面每 25 秒心跳并记录往返时间。同一台电脑重连时旧连接让位（关闭码 4000）。浏览器请求以本站登录会话鉴权（写请求实时核验）。
- **开关**：桌面登录后始终保持在线连接（只报在线，不转发请求）；接力是否开启主要在线上 Web 首页 Dock 的“接力”里按电脑切换（`/api/cloud/relay/toggle`），打开后直接进入。桌面设置“设备互联”中的“默认开启接力”（有账号登录态时默认开启，仅当用户显式关闭时记录 `userDisabledRelay`）决定 APP 启动时的初始状态，切换时立即生效。接力关闭时中继与桌面都拒绝该电脑的接力请求。
- **进入与退出、主工作区同步与自适应内网接力**：
  - `/api/cloud/relay/open` 写入接力 Cookie 并整页切到 `/?relay=1`；之后除 `/api/cloud/*` 外的页面与接口都由该电脑提供。Dock 的“断开接力”经 `/api/cloud/relay/exit` 回到线上 Web；打开首页时若电脑离线、接力已关闭或登录失效，自动清除接力 Cookie 回到线上 Web。不能选择本地文件夹的浏览器（如手机）登录后直接打开接力列表。
  - **四象限连接策略与模型权限矩阵**：
    1. **有登录 + 有部署公网（或已配置内/公网配对连接）**：客户端同时具备账号登录态与已保存且可达的内/公网配对连接（`directConnection.json`）时，默认优先走用户配对连接（`kind: "direct"`），**同时允许使用本机自定义供应商模型与登录账号站点模型**。
    2. **有登录 + 只有内网（未配置配对连接）**：客户端已登录账号（支持 `coda`、`siteA` AITREEZ、`siteB` 🍑Code 三租户）且未配置配对连接时，默认走**账号接力**（`kind: "relay"`，同一内网自动直连，外出自动切换云端中继），**严格限制仅允许使用当前登录账号有权限的站点模型（禁用自定义模型）**。
    3. **无登录 + 有部署公网**：走**部署公网 HTTPS 配对连接**（`kind: "direct"`，扫码或 12 位配对码），**允许使用自定义供应商模型**。
    4. **无登录 + 只有内网**：**仅内网配对或本机独立使用**，**允许使用自定义供应商模型**。
    - 客户端保存配对记录后绝不屏蔽本机账号登录、自定义供应商管理或切换为同账号接力连接，用户可在“设置 → 设备互联”或互联弹窗中随时在配对连接与账号接力间切换，或清除配对记录。
  - **主工作区同步**：在“设置 → 设备互联”中可将当前桌面端或服务器后端设为**该账号的主工作区**（`primaryWorkspace`）并可选配置**主工作区工程目录**（`primaryDirectory`）。状态随 `cloudRelay` 同步到中继目录（同一账号下开启新的主工作区会自动取消旧设备的主工作区标记）；任何桌面端、移动端或服务器后端登录同一账号后，经 `POST /api/connection/syncPrimary` 按上述优先级自动连接（若无可达配对连接则自动接力同步在线的主工作区）。
  - **自适应内网直连与云端 Relay 切换**：宿主机启动接力时同时开启内网接力监听（默认端口 `43124`，上报本机局域网地址列表 `lanAddresses` 及 `/api/cloud/relay/ping` 探针）。客户端连接接力设备时自动探测目标设备的局域网地址：若处于同一内网，直接走内网接力直连（`transport: "lan"`）；当手机外出离开内网或内网请求连接失败时，自动无缝切换到云端 Relay（`transport: "relay"`）。
- **缓存**：接力时桌面把 `/assets/` 下带内容哈希的页面脚本与样式标为长期缓存，第一次加载后不再经过接力。
- **安全响应头**：桌面发送端、服务器原生中继与 Worker 中继的响应头白名单都包含 `content-security-policy`，素材响应的 `sandbox` 三跳都保留；设备互联代理（`remoteConnection.ts`）不转发上游页面的 CSP，只保留 `sandbox`。
- **权限与账号模型鉴权**：
  - 接力仅限两端均登录同一账号（核验 `issuer + userId + tenant`）可用；宿主机无论是收到云端 WebSocket 转发还是内网接力直连请求，都实时核验请求方的同账号令牌与本机当前登录状态。
  - **接力严格限制仅可使用当前登录账号有权限的模型**：接力请求在宿主机运行于 `relayContext` 上下文中（`isCloudRelayActive()`），此时文本、媒体与向量模型目录一律屏蔽本机离线自定义供应商（`customProviders`），任何尝试调用 `custom:...` 模型的请求均直接拒绝并返回 `403`（「接力连接仅可使用当前登录账号有权限的模型」），所有模型调用必须经由 SSO `/v1` 网关实时鉴权。
  - 接力请求在桌面按设备互联的共享设备处理：不能访问 `/api/desktop/*`（账号状态与额度只读 `/api/desktop/account/status`、`me`、`entitlement` 除外）、`/api/mobileLink/*`、`/api/connection/*`、`/mcp`、`/a2a`；只能访问本机最近项目、主工作区目录（`primaryDirectory`）与设备互联共享目录内的工程。
- **单端占用**：打开项目前在桌面服务端领取占用（`/api/workspaces/lease/*`，90 秒有效、每 30 秒续约），本机、接力页面与设备互联共用同一份记录；其他端正在使用时由用户确认接管，被接管方续约失败后提示并回到首页，已保存的内容保留。工作区文件写入（`write`/`rename`/`copy`/`mkdir`/`remove`）带 `x-coda-lease`，服务端在文件锁内校验：他端持有未过期占用，或本端已失去占用且尚未重新领取，返回 `409 leaseLost` 且不落盘；接管方离开后旧页面仍被拒绝。页面收到拒绝后立即确认占用，失去占用时取消排队保存并关闭工作台。没有占用记录的目录（新建工程、打开前补写清单、Coda、服务器工作区选择器）照常写入；过期但没人领取的占用仍归原客户端，休眠唤醒后不被踢出。领取占用不等待工程内的写入结束（Agent 运行期间一直持有会话文件锁），接管瞬间在途的旧写入仍可能落盘，但不会盖掉接管方之后的保存。`importImage`、Agent、FFmpeg 与媒体任务等服务端后台写入不校验占用。占用只在桌面进程内存中，桌面重启后清空。线上 Web 直接打开浏览器本地文件夹时没有桌面服务端，不领取占用（Web 工作台也没有这组接口）；接力页面仍照常领取。
- **记忆**：Agent 在桌面执行，全局记忆、对话记录与工程文件都留在桌面，接力页面直接使用。
- **已知限制**：经 Cloudflare 的单次请求体上限约 100 MB（服务器中继上限 200 MB）；Worker 链路的写请求仍需回 Web 工作台实时核验；中继在单台 旧开发机 上，跨地区访问的每次往返受网络延迟影响；中继进程重启时进行中的请求中断，桌面数秒内自动重连。

2026-11-03 曾短暂上线的“云端副本接力”（工程文件上传到 R2、`syncProjects` 等表、全局记忆上云）已撤回：Web 工作台启动时删除遗留对象和表并把数据库升到版本 13，桌面不再上传工程或记忆。服务端 R2 工作区、桌面 `/api/desktop/cloud/*` 接手物化与显式上传到工程同样不恢复。

## 5. 模型请求与历史任务

所有新模型请求只传 `modelId`。旧 `[providerId, modelId]` 选择值只在读取时取第二项，不用于新请求或新配置。历史数据库、历史会话的 `providerId`、内部 SDK 必须给出的固定 `newApi` 仅作审计或 SDK 标识，不是用户选择或供应商运行时。

- 模型目录由 SSO 声明与实时权益确定，桌面和工作台消费 SSO 返回的 `modelSpec`；权益空数组表示无可用模型。桌面按同一登录会话（issuer、用户、租户、sid）把网关 `/v1/models` 的成功结果缓存 30 秒，供 Agent 每步调用、开场推荐与意图复核复用，模型上下架最多晚 30 秒生效；实际调用仍由网关逐请求核验。桌面端另支持本机密封存储（`data/offlineProviders/`）的离线自定义供应商（通过设置面板「供应商管理」及登录弹窗跳转入口配置 Base URL、API Key 与自定义模型），以独立目录标识 `custom:<供应商 ID>:<模型 ID>` 按显式 `customProviderId` 路由，无论是否登录、断网或网关故障都可使用（含音乐模型；协议可选 OpenAI 兼容或 Anthropic Messages，后者仅文本；编辑器提供 Magpie 本地代理一键接入）；桌面来源工程（`origin: "desktop"`）不绑定特定账号，可在不同登录账号或离线自定义供应商间无缝切换接力，在线网关故障不静默回退到同名自定义模型。音乐接单固定 variant 与能力快照，派发前能力变更则拒绝，历史任务查询不依赖新目录。
- 新文本、媒体、音乐和 Agent 请求使用 SSO Access Token 调用 SSO `/v1`，令牌不进入页面、响应、日志、localStorage 或普通设置。网关逐次核验身份和模型权益；上游凭据只由 SSO 持有。
- 生成 POST 不自动重试，结果未知时保留原请求标识；历史伙伴音乐任务按同一身份通过 SSO 只查不重发。新任务的伙伴专用来源上传和作品引用暂不开放。
- 含未处理旧 relay 令牌的任务停止调度与恢复，手动恢复及重复生成返回 409，原密封结果保留。

## 6. 幂等、恢复与异常语义

- `queued` 尚未跨过付费调用边界；`running` 在启动时改为 `unknown`。已派发请求的结果不明时保持 `unknown`，不假定未扣费，也不自动重发。
- 视频和音乐任务只查询既有上游任务；新 SSO 音乐任务没有上游 ID 时可按原 `requestId` 查询网关，历史伙伴音乐任务经 SSO 伙伴接口查询。pending 继续只查；上游未确认结果时保持 unknown。网关查询因对账竞争返回 `task_changed` 时，客户端按暂时不可用处理，仅重试查询原任务。音乐恢复不能覆盖其他活跃任务，原渠道具备生产权限时通过显式 `tasks/recover` 请求恢复，普通状态查询只读；旧供应商或 `recoveryBlocked` 任务不会自动重发。恢复不重新读取参考素材来发起新请求。桌面音频节点恢复后持续查询原任务并同步任务日志，直到取得结果、失败或结果待确认；生成和恢复期间拒绝同任务手动查询，同任务并发查询只接受最新代次。恢复请求发出后发生异常时保留原 ID 并标为待查询；连续 90 秒查询不可用时停止跟踪并保留原任务供查询。停止跟踪开始时、节点关闭或账号及工程切换会结束本次轮询；账号或工程身份无法确认时，未完成任务保留为待查询。身份读取的每次请求最长等待 10 秒。
- 桌面视频缺少本地网关任务 ID 时，用提交该任务的账号网关令牌只读查询原 `requestId`，核对请求、模型和视频类型；SSO 解密任务元数据并核实租户、模型、渠道、请求标识与上游任务标识后返回绑定标记，桌面凭该标记继续查询原任务。未确认绑定时保持 `unknown`，后续查询仍使用原请求，不重新提交；网关已确认失败或取消时记录失败。查询期间账号、会话或工程绑定发生变化时停止恢复。状态轮询对 `unknown` 视频或音频任务触发的自动恢复按任务至少间隔 30 秒（进程内记录），产物暂时无法下载时不会每次轮询都重查网关并重新下载。
- 画布的图片、视频和普通音频生成节点把进行中任务的 `requestId` 保存在节点数据 `pendingTask` 中。切出画布、关闭工程或退出软件只停止跟踪，不取消服务端任务；重新打开节点后用原 `requestId` 只读续查并写回输出，不重新提交。只有点击停止或删除节点才取消任务。视频和音频结果待确认时保留 `pendingTask`，下次打开继续查询（软件重启后由上述自动恢复取回）；图片没有可恢复的上游异步任务，软件重启后待确认即放弃续查。复制节点不继承 `pendingTask`。局部重绘需要在前端合成，卸载时仍会取消，不做续查。
- 音乐媒体结果按任务和上游 artifact key 派生独立幂等素材引用，多产物分别保存；文本保留各版本。其他媒体沿用任务引用。批次新建素材失败时尝试回滚，本批复用的既有素材不删除。
- 普通非流式 `POST /chat/send`：同用户、同 `requestId`、同 `requestHash` 返回原记录；内容冲突返回 409。
- 流式 `POST /ai/generate`：重复 `requestId` 一律返回 409 且 `data.code="duplicate_request"`，不重放 SSE、不重新计费。它与普通对话的幂等返回不是同一规则。
- 会话失效为 401，跨站设备操作为 403，跨用户或跨站资源为 404；真实状态冲突为 409，限流为 429，可选能力未实现为 501，上游结构无法解析为 502，上游不可达为 503。不能把任何失败都当作可重试或可恢复。

## 7. 不可逆旧配置清理

- 本地启动时只删除明确的 `customProviders`、`mediaProviderConfigs` 旧设置键及专用 `providers` 旧供应商目录，不读取或打印其中的值；其他设置和通用插件配置保留。
- 云端数据库 `user_version=6` 执行 `DROP TABLE IF EXISTS credentials`，不读取密封内容。新项目不再创建该表。
- 这些清理不可逆，执行前需按既有备份规则保存数据。历史 `requestId`、`requestHash`、`providerId`、`upstreamTaskId` 和任务密封记录只为审计与恢复保留，不用于恢复旧供应商运行时。
- 本任务没有在真实用户配置或数据库上执行清理，也没有读取真实 secret。

## 8. 已验证与未验证范围

此前任务已在隔离真实 NewAPI、MinIO/Garage、桌面 `createApp` 和浏览器环境中验证双站身份、设备授权、权益、S3 素材、接手下载与中断恢复，以及文本失败路径、SSE 取消和内部令牌撤销。MinIO/Garage 不等于真实 R2/AWS，失败或拒绝路径不等于成功生成。

### 2026-10-26 集中验收

本次使用两个全新独立 Docker volume 的 NewAPI `v1.0.0-rc.46`、真实 SeaweedFS S3、cloud server、macOS ARM 桌面 `createApp` 本机 HTTP 和全新 Chrome profile。临时账号、密钥和数据只放在 `/tmp/cross-device-task6/`，未读取用户 secret、旧 Cookie 或旧测试密钥，未使用生产服务、mock、fixture 或付费生成。桌面验收不是 Electrobun UI 或节点浏览器矩阵。

- 完成真实网页登录、`start → approve → poll` 设备授权；网页创建 `origin:"cloud"` 工程并上传真实 PNG。桌面从空目录接手，projectId/origin/绑定保持一致，清单经历 pending、pending+complete、ready，本机 PNG 的 SHA-256 与云端一致，本地存在有效 `codaCanvas` 画布。
- 用本机 FFmpeg 从该 PNG 产出真实 H.264 MP4，经 `/api/desktop/cloud/assets/upload` 显式上传为 `export`。首次双请求返回 201/409（reserved 冲突），随后同 `clientRef` 重试返回同一素材；云端仅一条 export，用户配额不重复增加。另一离线 `origin:"desktop"` 工程只在首次显式导出前补建同 UUID 云记录，网页读取 200、改名和生成均 403、跨用户和跨站读取均 404。
- S3 实际对象树只有两个工程的 3 个媒体对象，没有 `.coda.json` 或画布。A/B 文本与媒体目录只返回本站部署声明和权益交集；旧 credentials/providers/providerFile/TF 余额代表路径的真实 HTTP 均为 404。Chrome 设置页恢复本次会话并显示本站模型，密码和手工 Key 输入为 0，无旧供应商入口。
- 真实 NewAPI 内部令牌完成登录刷新、创建、按全名查找、同条件复用、单模型/限时/禁跨组约束、完整 key 只在服务器侧读取及撤销；没有发起模型生成。`assetDownload` 在真实工作区锁冲突返回 409 时，观测到一次原始 `ReadableStream.cancel()` 透传调用，未发布目标或临时文件。退出桌面后，严格清单校验后的无凭据 discard 返回 `discarded:false`，文件哈希不变，不要求当前用户核对。
- 标准组合首次在全仓 typecheck 因 `nodeScaffold` 泛型请求类型推成 `unknown` 而失败；做一行类型修复后，`packages/nodeScaffold` 与 `apps/desktop/web` 聚焦类型检查通过，首次组合未到达的 `build:server`、`build:desktop` 和 `git diff --check` 各执行一次并通过。没有将原组合表述为一次通过，也没有反复全仓复跑。

恢复时注意：跨 `await` 的接手与上传应使用 `files.list()` 返回的规范化 `directory`，macOS 的 `/tmp` 会解析为 `/private/tmp`。清单和已发布文件在冲突后保留；使用同一清单与 `transferId` 做 verify/discard，不盲目重下或删除目录。无凭据的 `discarded:false` 已表示幂等完成，不要求重新登录。

### 本次未验证边界

- 未执行付费文本、图片、视频或音频生成，没有成功 delta/toolCall/usage，也没有把本地 FFmpeg 导出冒充模型结果。真实 15 分钟登录 JWT 到期后的查询/换发、所有签发结果不明组合和自然到期过程未实测；本次只验证主动登录刷新。
- 未执行真实 R2/AWS、生产 HTTPS、Turnstile、匿名市场许可、真实旧数据迁移或备份恢复；SeaweedFS 只代表另一种真实 S3 兼容实现。本次停止容器后保留卷，不等于恢复演练。
- 未验证 Windows/macOS Intel、正式签名/公证安装包、完整 Electrobun UI、逐节点浏览器矩阵和自然并发统计。按控制方要求，本次不做断网、超时、重启、下载中断续传、目录移动冲突、重名素材等大型故障矩阵，既往报告不视为本轮复验。
- 最终独立全分支审查及后续针对性复审已完成，11 项 Important 与复审残留均已修复并关闭；代码审查通过不等于本节的运行边界已验证。修复后未重跑原完整真实主链路，新增竞态、浏览器路由和批量物化组合仍以静态审查及类型/构建检查为证据。
