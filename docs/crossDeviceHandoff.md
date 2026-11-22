# 跨端工程交接与最终模型边界

本文描述工程清单、素材与跨端使用的当前规则。身份、站点配置和模型网关的现行职责以 [Cloud SSO 规则](./cloudSso.md) 为准；[NewAPI 接入契约](./newApiIntegration.md) 仅保留上游协议和历史实现，运行配置另见 [多用户后端](./cloudRuntime.md)。

设备状态展示以当前在线状态为准：离线客户端的 `connectedDeviceId` 只是上次连接记录，不能显示为仍已连接。云端客户端连接本机的标记还须核对本机与中继服务的连接；内网直连不依赖云端连接。注册或心跳超时须显示具体错误及重连状态，不能无限停留在无错误的“正在连接”。

注册和状态帧保留对已知字段的类型、长度和身份校验，忽略未来版本的额外元数据。仅验证 WebSocket 能升级不足以证明注册成功，验收还须覆盖登录、设备在线、项目访问及本机读写。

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

接力让安卓、另一台电脑或线上 Web 的浏览器打开桌面本机的项目继续操作。项目文件夹始终留在桌面，云端不保存工程文件或副本；桌面需要在线、打开 Coda Bot 并登录与客户端相同的账号。

- **独立的中继服务**：接力由 `apps/relay`（Cloudflare Worker `coda-relay`，`https://relay.codabot.app`）承担，只依赖 SSO，不依赖线上 Web（`apps/lite/server`）。中继地址由 SSO 后台“跨端接力链路”的地址配置，桌面、安卓与 Web 经 `/api/sso/account/relay` 读取其中的 `workerOrigin`（后台的服务器原生/Worker 模式已废弃，客户端只读地址）。Web 下线时，桌面注册、设备列表、开关、App 接力与内网直连的首次信任照常可用，只有浏览器入口不可用。dev.16 及更早的客户端仍连 Web 内置中继，与新中继不兼容，接力失效，需升级到 0.0.2-dev.17 及以后。
- **传输**：参照 [yetone/alma-relay](https://github.com/yetone/alma-relay)（MIT）的 protocol 2。桌面登录后在 Electrobun、独立 Server 与 Android 下由 `apps/desktop/server/src/utils/mobileLink/cloudRelay.ts` 主动连一条 WebSocket 到中继 `/__relay/agent` 并保持；在 Tauri 桌面建置下改由 Rust `coda_core::desktopAccount::RelayAgent`（经 `/_control/relay/*` 与 loopback 回调 `/__coda_relay_event` 协同 `cloudRelay.ts`）持有该条出站连接并复用同一套本机 loopback 转发与 `x-coda-relay-secret` 隔离，远端连接代理（`remoteConnection.ts`）的云端中继与内网 TLS 转发对应走 Rust 受信代理 `/a/relay-cloud/*` 与 `/a/relay-lan/{targetId}/*`（Rust 侧执行证书钉扎 TLS 并注入工作台令牌，明文令牌不进入 Bun；当前仅完成静态检查，实机云端／内网接力联调尚未验证）。注册、在线状态、开关、主工作区、内网地址与证书、全部接力请求都在这一条连接上。中继按 SSO 用户 ID 为每个账号建一个 Durable Object（`RelayAccount`），用休眠 WebSocket 保管该账号所有电脑（最多 10 台）的连接，心跳 `{"t":"ping"}` 由运行时直接应答；设备与客户端元数据存在该实例的存储里（离线电脑保留 7 天，客户端记录最多 16 条），工程内容只在内存中转发。请求按帧多路复用：JSON 控制帧（`hreq`/`hreqend`/`hres`/`hend`/`herr`/`hcancel`/`hack`）与二进制数据帧 `[kind:u8][idLen:u8][id][payload]`，上传与响应都按 256 KiB 分块边读边转，每个请求最多 4 MiB 未确认，客户端读得慢时桌面自然放慢。每台电脑最多 256 个并发请求，事件流等常驻请求不占用其他请求的通道；客户端离开时中继发 `hcancel`，桌面中止本机请求。请求发完后 120 秒没有响应头返回 504。
- **鉴权**：中继直接向 SSO 核验工作台访问令牌：从 `${SSO}/oidc/jwks` 取公钥本地验 ES256（锁定 `alg`、已知 `kid`，`iss=${SSO}/oidc`、`aud=codaWorkbench`、`typ=at+jwt`、`scope` 含 `coda.workbench` 与有效期），实时核验调 SSO `GET /api/sso/auth/me`（会话、用户与客户端状态，并核对用户 ID 与租户）。桌面连接的升级请求带令牌（只接受 `azp=codaDesktop`），本地验签并实时核验后才交给该账号的实例，失败时以关闭码 4401（凭据被拒）或 4503（暂时不可用）告知；连接后 10 秒内注册，之后每 4 分钟发 `{"t":"auth","token"}` 重新实时核验，超过 10 分钟未核验或 90 秒没有任何帧即断开；桌面每 25 秒心跳并记录往返时间。同一台电脑重连时旧连接让位（关闭码 4000）。账号实例只按令牌或 Web 签发票据里的用户 ID 选定，实例再核对自己的归属；客户端传入的内部头在入口被清除。
- **三种入口**：
  - **App 数据通道**（安卓与桌面作为客户端，`apps/desktop/server/src/remoteConnection.ts`）：请求直接发到中继，带 `Authorization: Bearer <工作台令牌>`（`azp=codaDesktop`）与 `x-coda-relay-device`，任意路径按帧转给同一账号的所选电脑；读请求本地验签，写请求实时核验且 `Origin` 必须是中继地址，带 Cookie 或跨站请求一律拒绝。不比对 `x-coda-user`（与原 Bearer 路径相同）。
  - **设备接口**：`GET /__relay/devices`（本地验签）、`POST /__relay/toggle`（实时核验，转给电脑切换并等它回报，最多 10 秒）供桌面、安卓与线上 Web（`azp` 为 `codaDesktop` 或 `codaWorkbench`）使用；`POST /__relay/client` 由作为客户端的设备登记自己的名称、连接对象与链路（实时核验）。设备列表返回离线电脑最后上报的内网地址与证书，供内网直连在 Web 或中继暂时不可用时也能建立信任。
  - **浏览器接力**（线上 Web 的可选入口）：Web 首页 Dock 的“接力”经 Web 的 `/api/cloud/relay/devices`、`toggle` 读写中继（用 Web 会话的访问令牌），`/api/cloud/relay/open` 在电脑在线且已开启时签发 60 秒内有效、只能用一次的进入票据（`CODA_RELAY_TICKET_SECRET` 与中继 `RELAY_TICKET_SECRET` 相同，AES-256-GCM 密封）并整页跳到中继 `/__relay/enter`；中继立即经 Web `/api/cloud/relay/renew` 换成 5 分钟的浏览器票据写入本域 `__Host-codaRelay` Cookie。写请求每次回 Web 续签（实时核验工作台会话），读请求在票据有效期内本地校验、过期后续签；浏览器票据过期超过 12 小时不再续签。中继在转发前比对 `x-coda-user`：与票据用户不同、或写请求缺少该头，返回 409 并带 `x-coda-identity: mismatch`。接力页面启动时在会话切换锁内经只读账号接口固定身份，然后才加载设置、挂载业务页面；fetch 与 axios 都携带该身份，接力页面不执行 Web 本地目录生成适配。
  - `/assets/` 下带哈希的文件按“账号 + 电脑 + 路径”缓存在 Cloudflare 节点，不跨账号共享。
- **开关**：桌面登录后始终保持与中继的连接（只报在线，不转发请求）；接力是否开启可在线上 Web 的“接力”或客户端设备列表里按电脑切换（经中继 `/__relay/toggle`）。桌面设置“设备互联”中的“默认开启接力”（有账号登录态时默认开启，仅当用户显式关闭时记录 `userDisabledRelay`）决定 APP 启动时的初始状态，切换时立即生效。接力关闭时中继与桌面都拒绝该电脑的接力请求。
- **进入与退出、主工作区同步与自适应内网接力**：
  - 浏览器进入后中继整页切到 `/?relay=1`，之后的页面与接口都由该电脑提供。Dock 的“断开接力”经中继 `/api/cloud/relay/exit` 回到线上 Web；打开首页时若电脑离线、接力已关闭或登录失效，中继清除接力 Cookie 回到线上 Web。不能选择本地文件夹的浏览器（如手机）登录后直接打开接力列表。
  - **四象限连接策略与模型权限矩阵**：
    1. **有登录 + 有部署公网（或已配置内/公网配对连接）**：客户端同时具备账号登录态与已保存且可达的内/公网配对连接（`directConnection.json`）时，默认优先走用户配对连接（`kind: "direct"`），**同时允许使用本机自定义供应商模型与登录账号站点模型**。
    2. **有登录 + 只有内网（未配置配对连接）**：客户端已登录账号（支持 `coda`、`siteA` AITREEZ、`siteB` 🍑Code 三租户）且未配置配对连接时，默认走**账号接力**（`kind: "relay"`，同一内网自动直连，外出自动切换云端中继），**严格限制仅允许使用当前登录账号有权限的站点模型（禁用自定义模型）**。
    3. **无登录 + 有部署公网**：走**部署公网 HTTPS 配对连接**（`kind: "direct"`，扫码或 12 位配对码），**允许使用自定义供应商模型**。
    4. **无登录 + 只有内网**：**仅内网配对或本机独立使用**，**允许使用自定义供应商模型**。
    - 客户端保存配对记录后绝不屏蔽本机账号登录、自定义供应商管理或切换为同账号接力连接，用户可在“设置 → 设备互联”或互联弹窗中随时在配对连接与账号接力间切换，或清除配对记录。
  - **主工作区同步**：在“设置 → 设备互联”中可将当前桌面端或服务器后端设为**该账号的主工作区**（`primaryWorkspace`）并可选配置**主工作区工程目录**（`primaryDirectory`）。状态随 `cloudRelay` 同步到中继服务（同一账号下开启新的主工作区会自动取消旧设备的主工作区标记，离线的旧设备在重新注册时收到 `primaryReplaced`）；任何桌面端、移动端或服务器后端首次登录同一账号后，经 `POST /api/connection/syncPrimary` 按上述优先级自动连接（若无可达配对连接则自动接力同步在线的主工作区）。当用户主动断开连接切回本机独立模式后，`mobileConnection.json` 原子保存 `{ mode: "local", manualDisconnect: true }`，跨服务重启、随机端口变更与后台轮询均保持本机模式不自动重连，直至用户显式连接或完成新的账号登录。
  - **自适应内网直连与云端 Relay 切换**：宿主机启动接力时同时开启内网接力监听（默认端口 `43124`，上报本机局域网地址列表 `lanAddresses` 及 `/api/cloud/relay/ping` 探针）。客户端连接接力设备时自动探测目标设备的局域网地址：若处于同一内网，直接走内网接力直连（`transport: "lan"`）；当手机外出离开内网或内网请求连接失败时，自动无缝切换到云端 Relay（`transport: "relay"`）。
  - **配对直连的 HTTPS 与证书固定**：设备互联共享端口只提供 HTTPS，证书与私钥存于数据目录 `mobileLinkTls.json`（P-256/SHA-256、`0600`、原子保存，默认 10 年有效，临期 24 小时前轮换）。二维码 version 2 携带证书 SHA-256 指纹；自签直连先按二维码指纹固定证书再提交配对，公网 TLS 终止反代则要求系统 CA 与地址主机名校验通过。
    - 12 位配对码不直接提交给对端：客户端先观察对端证书，以 scrypt 结合证书指纹（自签直连）或公网主机名（系统 CA 校验通过时）推导验证值，提交 `clientNonce`/`clientProof` 并校验服务端返回的 `serverProof`，失败即中止。配对码有效期 5 分钟、成功后消费，手工配对限每分钟 10 次且串行推导。该机制不属于 PAKE；主动伪装服务器可取得用于离线猜码的验证值，scrypt 只提高猜码成本，不能替代对方屏幕或可信渠道上的证书核对。
    - **设备唯一标识符与旧版本记录自动清理**：桌面端与移动端统一按系统级设备唯一标识符派生确定性 UUID（macOS `IOPlatformUUID`、Windows `MachineGuid`、Linux `machine-id`、Android `Settings.Secure.ANDROID_ID`，极简容器回退数据目录持久化种子，`utils/mobileLink/deviceIdentity.ts`）识别设备。配对直连与同账号接力（`idScheme: 2` / `uidBound: true`）均以该唯一 `deviceId` 去重与覆盖更新，同一台设备重装或重新配对不会重复产生多条记录。旧版 `http://`、缺固定证书、缺设备唯一标识符或离线旧版本的遗留记录在读取本地配置（`mobileLink`、`directConnection.json`、`mobileConnection.json`）、云端接力中继与 `workbenchSettings` 元数据时直接自动清理，不再保留“需要重新配对”旧记录。
    - 心跳、配对、代理请求与 SSE 流统一走 TLS 校验；直连的 `http://` 地址在所有运行环境均拒绝。证书变更或校验失败不降级为 HTTP。设置面板展示证书核对码供双方人工核对。
  - **内网证书与账号绑定**：账号接力的 LAN 监听只提供 HTTPS，使用本机数据目录 `lanTls.json` 中的 P-256/SHA-256 设备证书与私钥（`0600`，原子保存）。客户端只能从中继服务已认证的设备列表取得证书，以该证书为信任锚并同时校验 SHA-256 指纹和 `<deviceId>.coda.local` 主机名；探测响应不能替换信任证书。持久化信任绑定 issuer、用户和租户；设备查询、开启、证书保存与发送令牌还须核对同一 sid 和本机会话版本，账号变化时丢弃旧结果。旧记录没有可信证书时先走 HTTPS 云中继，再从中继设备列表补齐；不回退 HTTP，也不使用网关受众令牌。已保存信任的连接在中继暂时不可用时仍先探测内网直连并继续使用；内网鉴权只依赖 SSO（本地验签与写请求实时核验），不经中继。
  - **失败处理**：桌面经注册与状态帧的 `lanTls` 字段上报证书与 HTTPS 地址（`lanAddresses` 固定为空，不广告 HTTP 地址），中继保存在设备元数据里。证书临期按需轮换；损坏的现有凭据不覆盖，仅禁用 LAN 并保留云中继。TLS 未通过时请求不发送；写请求已发出后连接中断不重放，除非入口明确表示尚未执行业务。
- **缓存**：接力时桌面把 `/assets/` 下带内容哈希的页面脚本与样式标为长期缓存，第一次加载后不再经过接力。
- **安全响应头**：桌面发送端与中继服务的响应头白名单都包含 `content-security-policy`，素材响应的 `sandbox` 两跳都保留；设备互联代理（`remoteConnection.ts`）不转发上游页面的 CSP，只保留 `sandbox`。
- **权限与账号模型鉴权**：
  - 接力仅限两端均登录同一账号（核验 `issuer + userId + tenant`）可用。云端请求由中继服务按令牌（App 与设备接口）或 Web 签发的票据（浏览器入口）放行，写请求实时核验；内网只接受 `codaDesktop` 签发客户端的 `aud=codaWorkbench`、`scope=coda.workbench` 令牌。内网只读验签结果最多缓存 15 秒，写请求逐次携调用方令牌经 SSO `/api/sso/auth/me` 实时核验会话、用户和客户端状态，再检查本机账号未变化；失败不回退本地缓存，不接收 `codaGateway` 令牌。
  - **接力严格限制仅可使用当前登录账号有权限的模型**：接力请求在宿主机运行于 `relayContext` 上下文中（`isCloudRelayActive()`），此时文本、媒体与向量模型目录一律屏蔽本机离线自定义供应商（`customProviders`），任何尝试调用 `custom:...` 模型的请求均直接拒绝并返回 `403`（「接力连接仅可使用当前登录账号有权限的模型」），所有模型调用必须经由 SSO `/v1` 网关实时鉴权。
  - 同账号接力（线上 Web 与手机，云端中继或内网 TLS）等同电脑本机主人：`isLocalWorkspaceRequest()` 对带 `x-coda-workspace: 1` 的接力请求返回真，插件、技能、团队、MCP 服务器、节点、扩展与用量等本机管理接口都可用，Coda 与 Work 不再走受限工具与受限档案，工作区可访问任意目录（服务器部署仍按原有工作区根目录）。只有 `lib/restrictedDevice.ts` 的 `relayLocalOnlyPrefixes` 须回电脑本机：`/mcp`、`/a2a`、`/api/desktop/*`（账号状态与额度只读 `/api/desktop/account/status`、`me`、`entitlement` 除外）、`/api/mobileLink/*`、`/api/connection/*`、`/api/workspaces/selectDirectory`、`/api/workspaces/files/open`、`/api/workspaces/files/reveal`，返回 403「请在电脑本机上完成此操作」。设置可改全部字段（含权限模式、个性化、系统提示词）；通用设置接口（`/api/settings/get`、`save`）读取时凭据仍脱敏、回存时保留原值，在这里改凭据返回 403，这只是为了不让整份回存写坏凭据，不是信任边界——插件、MCP 服务器、A2A 等管理接口与电脑本机一致，会返回并可修改其中的凭据。账号模型限制延伸到接力发起的后续执行：接力回合与电脑本机回合互不接入、追加或代答提问（409）；经接力保存（页面或 Coda 工具）的例行任务记下接力账号（`cloudRelay`），到点后核对电脑当前账号一致才在接力上下文中执行，账号已变化则不执行并记录原因。仅本地扫码／配对码直连的设备未核验账号身份，仍按设备互联的共享设备规则限权（`isPairedDeviceRequest()`）。
- **单端占用**：打开项目前在桌面服务端领取占用（`/api/workspaces/lease/*`，90 秒有效、每 30 秒续约），本机、接力页面与设备互联共用同一份记录；其他端正在使用时由用户确认接管，被接管方续约失败后提示并回到首页，已保存的内容保留。工作区文件写入（`write`/`rename`/`copy`/`mkdir`/`remove`）带 `x-coda-lease`，服务端在文件锁内校验：他端持有未过期占用，或本端已失去占用且尚未重新领取，返回 `409 leaseLost` 且不落盘；接管方离开后旧页面仍被拒绝。页面收到拒绝后立即确认占用，失去占用时取消排队保存并关闭工作台。没有占用记录的目录（新建工程、打开前补写清单、Coda、服务器工作区选择器）照常写入；过期但没人领取的占用仍归原客户端，休眠唤醒后不被踢出。领取占用不等待工程内的写入结束（Agent 运行期间一直持有会话文件锁），接管瞬间在途的旧写入仍可能落盘，但不会盖掉接管方之后的保存。`importImage`、Agent、FFmpeg 与媒体任务等服务端后台写入不校验占用。占用只在桌面进程内存中，桌面重启后清空。线上 Web 直接打开本地文件夹时，以工程 ID 为键通过 Web Locks 在同源标签页间独占，另一页打开须确认接管，被接管页收到 BroadcastChannel 通知后停止自动保存并回到首页；画布按目录与文件名保存版本快照，每次写入都带 `expectedRevision`，冲突返回 `ESTALE`。Web Locks 不跨不同浏览器实例，版本检查可发现已有外部改动，但不是跨浏览器的原子文件锁；接力页面仍由桌面服务端管理占用。
- **记忆**：Agent 在桌面执行，全局记忆、对话记录与工程文件都留在桌面，接力页面直接使用。
- **已知限制**：经 Cloudflare 的单次请求体上限约 100 MB；每个写请求都调 SSO 实时核验，SSO 不可达时写请求失败（读请求凭缓存公钥继续）；浏览器入口的写请求仍需回线上 Web 续签，Web 下线时浏览器接力不可用；中继实例重新部署或迁移时进行中的请求中断，桌面数秒内自动重连。

2026-11-03 曾短暂上线的“云端副本接力”（工程文件上传到 R2、`syncProjects` 等表、全局记忆上云）已撤回：Web 工作台启动时删除遗留对象和表并把数据库升到版本 13，桌面不再上传工程或记忆。服务端 R2 工作区、桌面 `/api/desktop/cloud/*` 接手物化与显式上传到工程同样不恢复。

## 5. 模型请求与历史任务

所有新模型请求只传 `modelId`。旧 `[providerId, modelId]` 选择值只在读取时取第二项，不用于新请求或新配置。历史数据库、历史会话的 `providerId`、内部 SDK 必须给出的固定 `newApi` 仅作审计或 SDK 标识，不是用户选择或供应商运行时。

- 模型目录由 SSO 声明与实时权益确定，桌面和工作台消费 SSO 返回的 `modelSpec`；权益空数组表示无可用模型。桌面按同一登录会话（issuer、用户、租户、sid）把网关 `/v1/models` 的成功结果缓存 30 秒，供 Agent 每步调用、开场推荐与意图复核复用，这些后台调用看到模型上下架最多晚 30 秒；页面的文本与媒体模型目录接口（`/api/ai/models`、`/api/ai/media/models`）每次直查网关并刷新这份缓存，页面在打开模型选择或窗口回到前台时按 15 秒间隔重拉目录，SSO 后台换绑分组渠道或上下架模型后无需重启 APP；实际调用仍由网关逐请求核验。桌面端另支持本机密封存储（Electrobun 与独立 Server 存于 `data/offlineProviders/`；Tauri 桌面默认将 API Key 迁入 OS 钥匙串、`data/offlineProviders/vaultState.json` 仅存非机密 metadata 与 handle 且保留旧加密文件直至用户同意清理）的离线自定义供应商（通过设置面板「供应商管理」及登录弹窗跳转入口配置 Base URL、API Key 与自定义模型），以独立目录标识 `custom:<供应商 ID>:<模型 ID>` 按显式 `customProviderId` 路由，无论是否登录、断网或网关故障都可使用（含音乐模型；协议可选 OpenAI 兼容或 Anthropic Messages，后者仅文本；也可在 Magpie 中统一管理后经 Coda Bot 插件同步，这些桥接模型只在本机可用，云端接力期间不列出也不能调用）；桌面来源工程（`origin: "desktop"`）不绑定特定账号，可在不同登录账号或离线自定义供应商间无缝切换接力，在线网关故障不静默回退到同名自定义模型。音乐接单固定 variant 与能力快照，派发前能力变更则拒绝，历史任务查询不依赖新目录。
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
