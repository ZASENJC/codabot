本规范适用于整个仓库。下文只列硬性约束；实现细节、时序与已验证范围以 `docs/` 中对应文档为准，修改相关行为时同步更新文档。新对话先读 [`docs/docMap.md`](docs/docMap.md)，按任务类型决定阅读顺序。

# 开发规范

## 命名与代码风格

- 实现简洁直接：少嵌套、无冗余分支、无不必要抽象；函数小而聚焦，只在复用或可读性有明确收益时抽取。优先复用已有工具函数与 Store 方法。
- **一律小驼峰**：自有变量、函数、ref、计算属性、事件处理函数、常量（不用全大写）、DOM 类名与样式选择器（SCSS 按 DOM 结构嵌套）、**所有新建文件与文件夹**（含组件文件，如 `showBox.vue`、`editorPanel/`）。禁止短横线、蛇形、帕斯卡、全大写文件名；仓库中已有例外不作参考。
- **模板标签禁止大驼峰**：自有组件的本地绑定名与标签用小驼峰（`import showBox from "./showBox.vue"` → `<showBox />`）；第三方组件优先用短横线标签（`<el-button />`、`<vue-flow />`）。
- **组件属性一律小驼峰**（含第三方组件、静态属性、动态绑定和具名 `v-model` 参数）：`showArrow`、`:nodeTypes`、`v-model:snapEnabled`，不写 `:node-types`。只有 Vue 语法与 HTML 标准强制的名称保留原写法：`v-if`、`v-model`、`aria-label`、`data-*` 等。
- 第三方导入保留原始导出名（`import { ElButton } from "element-plus"`），不为改大小写加 `as` 别名，名称冲突时才用别名。类型名按 TS 习惯命名；自动生成的声明文件不手改。
- `.vue` 顶层区块顺序固定为 `<template>` → `<script>` → `<style>`。

## 模块边界

- **四大核心**：应用按 `apps/desktop/{shell,server,web,mobile,updateServer}`（桌面端与统一前端）、`apps/sso/{server,web}`（统一身份与计费）、`apps/gateway`（模型网关，独立进程与容器）、`apps/lite/{server,relayWorker}`（线上 Web 工作台后端与接力中继）组织。四大核心互不直接穿透源码；路由生成、响应格式、校验中间件与多语言统一复用 `@coda/server-kit`；前后端共享契约与工程清单统一放 `@coda/contracts`；计费规则放 `@coda/billing`；SSO 与网关共用的数据库连接、会话与访问令牌核验、积分账本放 `@coda/sso-data`；跨端音乐目录与歌词服务放 `@coda/music-server`。
- **插件**：插件专属的组件、交互、提示词、预设和业务逻辑放在所属插件内，其他地方经该插件的公开导出复用；跨插件共享的放 `packages/nodeShared`（`@coda/node-shared`），按公开子路径导入。`packages/nodeScaffold` 只放通用节点能力、构建配置和宿主接口。
- **文件操作**：自有代码读写磁盘统一用 `@coda/file`（Bun 文件对象用 `@coda/file/bun`）。只有 `packages/file` 内部可以直接调用 `fs`、`Bun.file`、`Bun.write`；例外是尚未安装依赖的 CI 准备步骤，以及不含源码和依赖的发布步骤。`file` 子包只提供文件原语、原子写入和按路径排队；路径授权、工作区边界和业务锁由各业务模块负责；HTTP 传输适配、SDK 持久化、安装回滚也留在所属模块。覆盖保存完整快照用 `writeAtomic` / `writeAtomicSync`；只允许新建时用 `exclusive` 或 `flag: "wx"`，不能用“先检查是否存在再覆盖”代替。

## 多语言（后续执行，详见 `packages/i18n/readme.md`）

- 只有用户主动明确要求多语言适配时才实施；处理其他需求时，不自行翻译文案、调整语言范围或推进多语言模块改造。本节是后续规则，不代表现有功能已经改造。
- 后续适配的目标仅为简体中文、繁体中文、英语、日语、韩语、俄语和法语；移除其他语言的选择入口、字典及语言专属适配，不再维护。增加目标范围以外的语言须由用户另行明确要求。
- 多语言能力按语言模块组织，统一注册语言及其资源；前端、服务端和桌面端按运行环境通过公开接口复用，业务页面不硬编码语言分支。新增语言时集中补充该语言模块及注册，不修改公共业务逻辑。

## 云端对象存储（详见 `docs/cloudRuntime.md`）

- 线上 Web 的工程在浏览器本地文件夹，R2 只作生成中继：页面经 `apps/desktop/web/src/lib/webRelay.ts`（由 `webSession.ts` 对生成接口按需加载）把本地参考素材上传为 `kind:"input"` 素材、任务以素材 ID 引用；结果存为 `kind:"generated"` 素材，页面下载后写入本地 `assets/generated/<assetId>.<ext>` 并登记清单。`input`/`generated` 素材创建 24 小时后由定时清理删除（工程仍有排队或运行中任务时顺延），本地文件是唯一副本。

- 素材字节只经 `apps/lite/server/src/utils/cloud/objectStorage.ts` 的 `createCloudObjects()` 读写：只有这个文件可以创建 `Bun.S3Client`、拼对象键、生成签名和删除对象。其他代码与前端不得直接接触 S3。S3 操作也不放进 `file` 子包。
- 对象键固定为 `users/<userId>/projects/<projectId>/assets/<assetId>`，原始文件名只存为数据库元数据。Bucket 私有，不设对象 ACL，任何请求都不带 `acl` 参数或 `X-Amz-Acl` 头。AWS 需要允许限定在 `users/` 前缀内的 `s3:ListBucket`，否则读不存在的键会得到 403；403 不能当作“对象不存在”。
- 上传只经 `/api/cloud/assets/upload`：服务端同时校验声明长度和实际字节数；同时上传数限制为每用户 3 个、进程内 3 个，超出返回 429；路由与协调器使用同一套 MIME 归一化。不新增浏览器或桌面直传 S3 的接口，也不为此放宽 Bucket 策略或 CORS。
- 预览只返回有效期 600 秒、绑定单个对象的签名地址，返回前核对对象存在且大小与记录一致：对象缺失或大小不符返回 409；存储故障（403、5xx 等）返回 503 并保留 cause，不透传 S3 的错误 XML。下载由服务端转发，保留原文件名、`Content-Length`、`Content-Disposition` 和 Range 行为。
- 旧本地素材迁移：只有本地大小等于记录、且远端大小明确不等于记录时才允许覆盖；远端大小无法确定时按存储故障阻止启动，不当作 0。其他冲突一律阻止启动，并保留两端文件。
- cloud 模式缺少 `CODA_S3_*` 配置时直接启动失败，不回退到服务器本地目录。文档中不得把未验证的平台或付费生成写成已通过。

## 三租户身份与 Cloud SSO（详见 `docs/cloudSso.md`）

- **职责与边界**：`apps/sso/server` 唯一负责服务端注册、登录、2FA、OIDC 令牌签发、积分计费、EZpay 充值、上游站点与音乐伙伴对接，以及数据库结构与密钥的初始化；`/v1` 模型网关由 `apps/gateway` 独立进程提供，经 `@coda/sso-data` 直连同一 PostgreSQL 实时核验与记账，不建表、不生成密钥，须在 SSO 完成初始化后启动；`apps/sso/web` 仅提供对应的纯前端页面，不承担任何鉴权或计费信任决策。`apps/sso/server`、`apps/gateway`、`apps/desktop/server` 与 `apps/lite/server` 源码互不导入，只经 HTTP 交互。数据库只用 Bun 内置 `SQL` 连接 PostgreSQL，密码、签名与加密只用 `Bun.password` 与 `node:crypto`，不引入 ORM 或第三方 OIDC 库。线上 Web 工作台后端（`apps/lite/server`）作为 OIDC 机密客户端（BFF）接入 SSO，前端由 `apps/desktop/web` 的 Web 模式（`build/webWorkbench`）提供。
- **固定三租户与配置驱动**：只支持 `coda`（SSO 自建账号）、`siteA`、`siteB` 三个租户，不新增其他租户。所有 Origin 均由配置驱动，业务代码不硬编码域名：`CODA_SSO_ORIGIN`、`CODA_SITE_A_ORIGIN`（未显式设置时仅在配置层取默认值 `https://aitreez.com`，显示名默认「AITREEZ」；`siteB` 显示名默认「🍑Code」）、`CODA_SITE_B_ORIGIN` 均须通过同一套 HTTPS 根地址校验（仅非生产本机允许 loopback HTTP），缺失或两站相同时在监听前退出；不回退到已废弃的 `CODA_ACCOUNT_ORIGIN`。网关可经可选的 `CODA_GATEWAY_ORIGIN` 使用独立域名（未设置时与 SSO 同源，不得与站点 Origin 相同）。SSO 路由的 Host/Origin 校验直接比对 `CODA_SSO_ORIGIN`，`/v1` 网关比对 `CODA_GATEWAY_ORIGIN`，不信任未经验证的 `X-Forwarded-Host` / `X-Forwarded-Proto`。
- **用户隔离与 NewAPI OIDC 边界**：用户主键为 SSO 内部 UUID，唯一约束为 `tenant + subject`（`coda` 的 subject 即内部 UUID；`siteA`/`siteB` 为上游 `issuer + subject`）。同一邮箱在三个租户算三个用户。**禁止合并账号**；禁止跨租户使用会话、令牌、积分或资源；不做跨租户迁移、额度共享或故障切换。SSO 新库从空开始，不读取或迁移旧 SQLite 身份数据。租户由服务端认证结果决定并写入令牌 `tenant` 声明；客户端只能传 `tenant_hint` 预选登录页，不作为授权依据，也不提交站点地址、issuer、用户 ID 或角色。SSO 作为 NewAPI 站点（`newApiSiteA`/`newApiSiteB`）的可选 OIDC 登录源时，仅允许 `coda` 用户授权，签发的 Access Token 固定 `aud="oidcUserinfo"`、`tenant="coda"`，只可调用 `/oidc/userinfo` 供站点建立其自身的站点账号，不得调用 `/v1` 或工作台；该站点账号若在 Coda Bot 中以 `siteA`/`siteB` 租户登录，在 SSO 内仍映射为独立的 `siteA`/`siteB` 用户，绝不与原 `coda` 用户合并。
- **OIDC、令牌原子轮换与桌面凭据**：统一使用 OIDC 授权码 + PKCE `S256`（强制 `state`，请求 `openid` 时强制 `nonce`），`redirect_uri` 绑定客户端并逐字匹配，只有公开原生客户端允许 `http://127.0.0.1:{端口}/oidc/callback`（桌面回调仅监听 `127.0.0.1`，只处理单次回调后立即关闭）。JWT 验签强制锁定 `alg="ES256"` 与已知 `kid`，逐项校验 `iss`、`aud`、`azp`、`scope`、`tenant`、`sid`、`typ`、`exp`、`nbf`、`iat`。站点跳转登录（siteB 经其自有 OIDC 身份源）的上游 ID Token 锁定 `RS256`，网关以凭据桥接给出的站点系统 `accessToken` 在 `/api/token` 按模型所属分组查找或创建对应 `sk-` 密钥转发，详见 `docs/cloudSso.md` §4.2。刷新令牌轮换必须在单个 PostgreSQL 事务内 `SELECT … FOR UPDATE` 原子完成；检测到已消费令牌重用时，在同一事务内撤销整个令牌族与 `sid` 并提交后再返回 400。同 Origin 下 SSO 会话 Cookie 固定为 `__Host-codaSso`（loopback HTTP 为 `codaSso`），与工作台 Cookie 互不读取。桌面令牌由桌面本机服务按 SSO issuer 加密保存，不进入页面、localStorage 或日志。
- **实时核验与计费网关**：**所有在线模型调用只能经过 SSO `/v1` 网关**（强制 `aud="codaGateway"` 且含 `coda.gateway` scope），网关逐请求实时查库校验 `sid`、用户状态与模型权益并预扣积分，不用缓存放行计费请求；桌面、DSH 与工作台不持有上游站点 Key 或站点会话，不直连站点。桌面端额外支持**离线模式自定义供应商**（仅本机 `/api/desktop/providers/*` 访问，配置密封存于 `data/offlineProviders/`，不在页面返回明文 Key，修改 Base URL 时强制重新提供或清空 Key，任务恢复严格绑定原 `customProviderId`，在线网关异常不静默切换到同名自定义供应商）。工作台只读请求可本地验签（`aud="codaWorkbench"`），写请求必须调用 `/oidc/introspect` 实时核验。所有出站与上游下载 URL 均禁止重定向、强制 HTTPS 白名单并阻断私网/loopback SSRF。
- **工作台会话**：`apps/desktop/web/src/lib/webSession.ts` 的 `runCookieChange()`（Web Locks）、`revision` 广播、`readIdentityAfterPendingChanges()` 与 `x-coda-user` 比对（不一致或写请求缺失返回 409 并带 `x-coda-identity: mismatch`，`GET /auth/me` 例外，该头只作拒绝条件）继续适用于工作台会话。普通 401 不清除 Cookie，只有显式退出才清除。
- **权益、充值与管理员**：`coda` 租户使用 SSO 整数积分账本与 EZpay 充值；余额变更与只追加账本必须在同一事务内对钱包 `SELECT … FOR UPDATE` 完成，不允许负余额；EZpay 通知在同一事务内锁定订单、校验单向状态机（`pending -> paid`）、核对唯一渠道流水号与精确分值金额后入账。首个管理员仅在数据库无管理员时由启动锁定的 `CODA_SSO_BOOTSTRAP_ADMIN_EMAIL` 授予已验证邮箱的 `coda` 用户，且必须启用 TOTP 后才可执行管理操作。`siteA`/`siteB` 只展示站点实时接口数据（`quota: null` 表示未提供，不是无限额度；`modelIds` 为空表示没有可用模型），管理和充值只跳转站点 `${origin}/console` 与 `${origin}/console/topup`，SSO 不为站点租户记账或新增站点支付。
- **状态码语义**：会话失效 401，积分不足 402，权限不足或跨租户操作 403，跨用户或跨租户访问资源 404，真实状态冲突 409，请求过频 429，上游响应无法解析 502，上游不可达 503。5xx 对外文案统一为「服务暂时不可用，请稍后再试」。
- **前端设计规范（详见 `docs/designSystem.md` 与 `docs/cloudSso.md` §11.1）**：`apps/sso/web` 仅使用 Vue 3 与原生语义元素，不引入 Element Plus、TDesign 或任何第三方 UI 组件库；与 `apps/desktop/web` 共用同一套 `--ui*` 语义 token（D14），组件样式禁止硬编码色值、圆角与阴影（主按钮 `--uiBrandFill` 上的 `#FFFFFF` 与 `--uiOnNodeSolid` `#18181B` 除外）。圆角只用 8 / 12 / 18 / full，输入控件无描边 `--uiFillDefault` 底板、聚焦抬起为 `--uiBgElevated` + `--uiShadowNode`（eNode），危险操作永不实心且必带图标（D20），对话框为竖向卡片（宽 300、顶部居中图标徽章与标题、按钮竖排铺满、高度随内容，工作窗宽 420 / 520 / 600，见规范 D26、D30）、18 圆角 20 内边距、遮罩 `--uiScrim`、焦点锁定与 `Esc` 关闭，移动端（`<= 640px`）改为底部弹层带 `4×36` 拖拽条（D13），所有交互控件具备 `:focus-visible`、禁用态、加载态 `aria-busy` 与无障碍标签。

## 前端工作区文件

- 组件与前端工具统一使用 `apps/desktop/web/src/lib/workspaceFiles.ts` 默认导出的 `useWorkspaceFiles`，不另封装 Axios，也不手拼 `/api/workspaces/files/*` 请求；方法与参数以该源码为准。`path`、`target` 是工作区内的相对路径，目录参数是绝对路径。
- 线上 Web（`isWeb`）的工程是用户在桌面版 Chrome/Edge 中用 File System Access API 选择的本地文件夹：目录参数是 `local:<uuid>` 句柄键（句柄存于本浏览器 IndexedDB），`useWorkspaceFiles` 的 axios 实例改用 `apps/desktop/web/src/lib/localDirectory.ts` 的适配器在浏览器内读写，接口路径、参数、状态码与 `EEXIST`/`ENOENT`/`ESTALE` 等错误码与桌面 `/api/workspaces/files/*` 保持一致，调用方不另写分支。权限只在用户点击打开项目时申请；其他浏览器在登录前拦下。
- 不传目录时，每次操作读取 Pinia 中当前项目的目录，此时须在 Pinia 初始化后的 `setup` 中创建实例。传入字符串则固定目录；传入 ref 或 getter 则每次读取最新值，值为空时报错，不回退到当前项目。新建项目尚未写入 Pinia 时，显式传入目录，之后统一使用 `list()` 返回的规范化 `directory`。
- 防抖、保存队列和跨 `await` 的多步操作，必须在开始时取得目录快照，后续步骤都用这个固定目录的实例。自动保存由所属页面管理。
- 文件内容结构由调用方自行校验（`readJson<T>` 不做校验）；错误原样抛出，不吞掉写入失败，也不无条件重试。

## 工程清单与工程位置（详见 `docs/crossDeviceHandoff.md`）

- `.coda.json` 是工程的身份，目录只是存放位置。解析统一用 `@coda/contracts/projectManifest`，前端读写经 `apps/desktop/web/src/lib/projectManifest.ts`；账号状态、租户选择与联网生产前的清单校验经 `apps/desktop/web/src/lib/cloudClient.ts`。不另建同步服务、第二份 schema，也不弱化校验。
- **跨端接力是核心能力，不得下线**：工程文件夹始终留在桌面本机，不上传、不在云端保存副本。桌面登录账号并打开客户端时，经 `apps/desktop/server/src/utils/mobileLink/cloudRelay.ts` 保持一条到 Web 工作台中继的 WebSocket（`apps/lite/server/src/utils/cloud/relay.ts`，`/api/cloud/relay/*`，参照 alma-relay 协议多路复用，只在内存中转发；管理员可在 SSO 后台把数据链路切到 Cloudflare Workers 中继 `apps/lite/relayWorker`，票据仍由 Web 工作台签发、写请求仍回 Web 工作台实时核验）；接力默认关闭，主要在线上 Web 按电脑打开或关闭，桌面设置只有“默认开启接力”；同一账号在线上 Web（含手机浏览器）开启并选择这台电脑后，页面与接口都转给桌面执行，按设备互联的共享设备规则处理（不能访问本机管理接口，只能访问本机最近项目与共享目录）。同一项目同一时刻只在一个客户端编辑：占用由桌面服务端 `utils/workspace/lease.ts` 记录，他端占用时由用户确认接管，被接管方回到首页。不得恢复云端工程副本、R2 工作区或另建云端工程存储。
- 清单严格校验，不做静默修正。`siteId` 与 `userId` 必须同时为空或同时有效，只用于提示租户或账号不匹配，不作为授权依据。生成素材的本地路径为 `assets/generated/<assetId>.<ext>`，其他素材为 `assets/<assetId>.<ext>`。
- 新建工程或首次导入旧目录时，分配新的本地 UUID 和 `origin:"desktop"`，不继承已有绑定，本地生成不绑定账号，支持切换账号或离线使用自定义供应商。已知工程缺少清单时报错；目录移动前后的 `projectId` 必须一致。下线前接手到本地的 `origin:"cloud"` 工程照常作为本地工程打开，清单不改写，联网生产仍核对清单绑定，换站或换用户只给提示，不静默改绑或新建。
- 模型请求只使用 `modelId`；旧的 `[providerId, modelId]` 只读取第二项。`providerId` 与固定的 `newApi` 仅作审计用途。在线文本、新媒体与音乐任务统一使用 SSO Access Token（`aud=codaGateway`）调用 SSO `/v1`，后台任务以刷新令牌续期；桌面端离线或自定义供应商模型由 `apps/desktop/server/src/utils/desktop/providers.ts` 密封管理并按显式 `customProviderId` 路由，未绑定云端账号的本地桌面工程可在离线模式下直接使用自定义供应商模型。历史伙伴音乐任务保留在 SSO 中，按同一 `issuer + subject` 的密封伙伴会话查询。当前上游的来源上传与作品引用需要伙伴会话，不能用登录凭证冒充，暂不对新音乐任务开放；未知结果只查询不重发。

## Bot 本体（详见 `docs/botMode.md`）

- bot（界面名 Coda）是产品本体，默认就是用户的助手，顶层工作区在 `~/.coda`，每个 Coda 拥有独立的专属文件夹 `cd-<uuid>`（平时写自己的目录不打架，协作时可互读对方的 `cd-<uuid>` 或用 `copyBotFile` 复制，顶层 `shared/` 供所有 Coda 共用读写）；harness（界面名 Work，工作台与内置 Agent）是另一种模式。两种模式是互相独立的页面，按路由切换（Coda 为 `/coda`，Work 为首页与工作区等页面），切换不得中断另一边进行中的工作：Coda 页首次进入后隐藏保留；在 Coda 时，Work 最后停留的工作台留在后台（隐藏但保留布局），Work 的其他页面不渲染。代码上 bot 是独立核心：宿主无关的人设、提示词、回复决策与权限放 `packages/bot`（不读写磁盘、不导入 `apps/*`），宿主胶水放 `apps/desktop/server/src/utils/bot`，会话运行复用内置 Agent 的 `run()`（传 `profile`），不另建 Agent 运行时。
- 本体运行在用户自己的设备上，桌面、安卓、设备互联与 Web 接力共用 `apps/desktop/web` 与 `@coda/server/app` 的业务实现。Android 首版仅提供 Coda，会话列表与聊天按移动交互独立排版，不提供 Work 入口：连接电脑（或 Linux 后端）时经 `connection.proxy` 直连代理电脑后端，直接查看并操作电脑上的全部 Coda 会话、工具、记忆与授权；未连接电脑后端时，直接使用手机本机已登录账号或已配置供应商所拥有的模型进行纯对话聊天，不在手机开启本地工具。数据保存在实际执行的本机，云端宿主须由用户另行确认。
- bot 的会话不写进任何工程，Work 的会话也不出现在 Coda 里。bot 只经 `workbench` 工具操作 Work 工程的工作台：目标必须在最近项目中且通过当前请求的工作区校验，调用随本轮对话流交给发起对话的页面，在后台工作台执行（主人正在 Work 里编辑别的工程时拒绝，不替主人接管其他客户端的占用），不直接改工作台 JSON；没有页面的轮次（转达、例行任务）不提供该工具。只在主人明确要求“在 Work 中打开”时用 `openInHarness` 带主人过去。bot 的文件工具只在 `~/.coda` 内读写（写操作限定在当前 Coda 的 `cd-<uuid>/` 与顶层 `shared/`/`assets/`/`skill/`，只读可访问其他 Coda 的 `cd-<uuid>/`），`.agent/`、`.coda.json`、`bots.json` 只读。
- bot 的每次工具调用都经 `packages/bot` 的 `reviewToolCall()` 按主人在输入框里选的权限模式自动审查（自动 / 每次询问 / 完全访问，存于应用设置 `botPermissionMode`）：需要授权的操作必须由主人在对话里的授权卡上允许后才执行，没有提问通道（转达、例行任务）时直接拒绝；自动模式下主人本轮原话（消息、例行任务内容、提问卡回答）已明确要求的操作可经复核直接执行，复核失败一律退回授权；硬性禁止的破坏性命令在任何模式下都不执行。harness 相关工具与 bot 间协作、例行任务工具只对主人开放，判定统一在 `toolsForSender()`；审查与权限规则宿主和插件都不能放宽。
- 社交平台连接等周边能力一律做成插件，核心不含平台专属代码与提示词。技术栈与仓库统一（Bun、TypeScript、Express、Vue、pi 运行时），外部项目只作参考并按本规范用 TS 重写，不搬运其目录、依赖与锁文件。

## 工具化与 MCP（Coda 对话可调用，详见 `packages/mcp/README.md`）

- **一份实现，多处对接**：项目内所有插件与业务模块对外提供的能力，一律以工具声明（`name`、`description`、JSON Schema 参数、`execute(args, signal)`，插件经 `@coda/tools-scaffold` 的 `createTools`），每项能力只有一份实现。Coda、内置 Agent 与对外 MCP 都由宿主从同一份工具注册（`createAgentTools()`）对接，不另写 MCP 专用或 Coda 专用实现，也不在 Skill 或提示词里复制工具逻辑。新增或改动的能力必须同时能在 Coda 对话中调用、经对外 MCP 暴露，否则视为未完成。
- **调用路径**：Coda 在进程内直接调用工具，不经本机 MCP 回连自己；对外 MCP 由 `@coda/mcp` 与 `utils/mcp/tools.ts` 的 `getMcpTools()` 从同一注册自动包装，继续遵守现有开关、Bearer 凭证、Host/Origin 与工作区目录边界。用户接入的外部 MCP 服务由宿主作为客户端接入，Coda 与 Work 共用，可按服务关闭 Coda 可用。
- **各类模块的接法**：节点能力以节点函数声明，经 `workbench` / `nodeTools` 调用，不为每种节点单建工具；团队经统一的 `runTeam` 工具调用；音乐、语音转写、FFmpeg、媒体生成等业务模块做成工具插件；`appOperations` 应用管理操作开放给 Coda 时只对主人可用（经 `toolsForSender()`）。纯界面扩展（`packages/ext`）不要求工具化，文档读写走已有文档工具。`apps/sso`、`apps/gateway`、`apps/lite` 是有信任边界的服务端，不纳入，只经现有 HTTP/OIDC 交互。
- **权限登记**：新工具必须在 `packages/bot` 的 `reviewToolCall()` 中登记风险类别（只读、改工作区、改全局、消耗算力、对外发送或上传、删除覆盖）。未登记的工具、外部 MCP 工具与 `appOperations` 写操作默认需要主人授权；硬性禁止的操作在任何模式下都不放行，宿主、插件与外部 MCP 都不能放宽。工具返回中的密钥等敏感字段统一脱敏。
- **Skill 只写流程**：Skill 只描述多步编排、先后顺序与领域规范（如工作台、分集流程），不承担能力，也不能代替工具；需要给外部 Agent 的说明经 MCP resources 或 `packages/mcp/skills` 提供。

## Server（`apps/desktop/server`）

- 技术栈为 Bun、TypeScript、ESM、Express，不另建服务框架。`src/index.ts` 是单进程监听的启动入口；`src/app.ts` 的 `createApp()` 只负责装配并返回应用，不启动监听或 worker，数据目录须在动态加载路由前设置。桌面端通过 `@coda/server/app` 复用，不额外启动 cluster。
- **一个接口一个文件**：`src/routes/**/*.ts` 中每个文件只注册一个方法与路径（文件内写 `"/"`），路径由文件相对路径生成并加上 `/api` 前缀，`index.ts` 对应所在目录本身；HTTP 方法由注册语句决定。`routes/` 下不放非路由文件。工具放 `utils/<模块>/`，经 `utils.ts` 导出，使用时统一 `import u from "@/utils"`；中间件与响应格式放 `lib/`。不搭 controller/service 分层。
- 增删、移动接口文件后执行 `bun run routes`，不手改 `src/router.ts`。改动路径或方法前，先搜索并同步所有调用方。
- `@/` 指向 `apps/desktop/server/src/`。跨包只经包名和其声明的 exports 引用，不穿透到 `src/`；Node 内置模块用 `node:` 前缀，纯类型引用用 `import type`。代码使用双引号、分号、两空格缩进。
- 外部输入用 `validateFields` + Zod 校验（默认校验 body，query 和 params 需显式指定）。它不会把解析结果写回请求，需要规范化时自行处理。响应使用 `success` / `error` 包装成 `{ code, data, message }`，HTTP 状态码另用 `res.status()` 设置；普通异常交给统一错误处理，不吞掉写入失败。
- `conf` 只在 `src/utils/conf/index.ts` 初始化，使用 `u.conf` 访问。配置保存在数据目录的 `settings.json`（`configFileMode: 0o600`）：开发环境用仓库根目录的 `data/`（已被 Git 忽略）；生产环境用安装目录的 `data/`，Windows 与 `app/` 同级，macOS 位于 `.app` 所在目录。不写入会被更新替换的位置，也不依赖 `process.cwd()`。设置保存为完整覆盖，未经需求不改成合并。工作区写入是进程内单例，不支持多进程并发写入。
- 验证：先 `bun run routes`，再按改动执行 `bun run typecheck`、`bun run build` 和实际 HTTP 验证；涉及配置的验证使用临时目录。

## 跨平台与桌面发布（详见 `docs/development.md`）

- **单仓单主线**：Windows、macOS、Linux、Android 共用 `dev` 一条主线，不建长期平台分支或平台专属仓库；平台改动用几天内合回的短期功能分支。依赖不兼容时换跨平台依赖、用 `optionalDependencies` + `os` 字段按平台安装，或打补丁（`patchedDependencies`），不为单个平台维护另一份锁文件。
- **差异收口**：桌面外壳的平台差异（更新、安装卸载、协议注册、开机自启、托盘菜单、窗口样式、原生对话框）按 `apps/desktop/shell/src/platform/<win32|darwin|linux>.ts` 组织，入口按 `process.platform` 选一次，业务流程只调用平台接口；原生辅助程序与安装器只服务对应平台。Server 与 packages 只在系统交互处（查找或启动可执行文件、系统对话框、路径大小写）判断平台，并收在所属模块的单个函数里，能共用的放 `@coda/file` 或 `@coda/server-kit`；前端只经 `@/lib/platform` 判断。已有散落分支在改到该模块时顺带迁移，不单独大改。
- **默认跨平台写法**：路径一律用 `node:path` 拼接与比较，不手拼分隔符，不假设大小写敏感；子进程用参数数组，不拼 shell 字符串；新依赖须能在 Windows x64、macOS arm64、Linux x64 上安装。
- **Windows 验证**：本地测试机为 `ssh Windows 构建机`（Windows Server 2025，环境准备见文档）。改动涉及平台分支、原生辅助程序、安装器、打包脚本或新依赖时，在该机检出同一提交，显式运行 `bun install --frozen-lockfile`、`bun run typecheck` 与 Windows 构建，如实报告结果。不在 CI 中新增自动检查入口。
- **更新链路按平台独立**：同一 R2 主源目录（`coda-updates/desktop`）内，各平台只读写自己前缀 `stable-<平台>-<架构>-*` 的清单、签名、完整包与补丁，补丁基线也按平台读取；Release 工作流的 `targets` 可只发 Windows 或只发 Mac，未选平台的更新文件保持不动。版本号仍全仓唯一且递增，未参与的平台直接跳过该版本；部分平台的发布不设为 GitHub latest，也不同步 GitHub 备源。

## 本地测试与桌面落地

- 用户要求本地测试跑起来、重新构建或重新安装时，默认先核实本项目实际部署、进程、容器及资源归属，停用并删除原有本地桌面 APP 和本项目本地 Docker 容器（包括原本为本项目测试使用的 Web、S3 容器）；再用当前工作树的最新代码完整构建、安装并启动桌面 APP，验证应用启动、页面和受影响的关键功能。默认不构建或常驻安装 Docker 容器版 APP。
- 默认不在本地安装或部署 Web 服务和 S3。线上域名：SSO 为 `https://auth.codabot.app`（账户中心总览直接在根路径，子页面在 `/sso/` 下，OIDC issuer `/oidc`），网关为 `https://gateway.codabot.app`（`/v1`，独立的网关容器），Web 工作台为 `https://web.codabot.app`。桌面构建时显式设置 `CODA_DESKTOP_ACCOUNT_ORIGIN=https://auth.codabot.app`、`CODA_DESKTOP_GATEWAY_ORIGIN=https://gateway.codabot.app` 与 `CODA_DESKTOP_WORKBENCH_ORIGIN=https://web.codabot.app`（接力中继与素材上传等 `/api/cloud` 接口）。三个域名部署在开发机 Linux 构建机（开发/测试环境，可直接部署、切换和修改，数据可丢弃），官网 `codabot.app` 与 `www.codabot.app` 由 `apps/site` Cloudflare Worker 提供。不能把 `/sso/` 页面路径作为 Origin，也不能回退到本地服务或旧域名。beroDE 上旧的 `coda-web` 服务已按用户要求停用，不自动恢复；`coda-r2` 桶现由 旧开发机 上的 Web 工作台使用。连接公网服务不等于验证了远端部署版本；不得擅自部署、修改或清理生产服务及桶内既有数据。
- 构建落地过程中需要联调测试时，默认临时构建并运行 Docker 容器版 APP；测试完成后及时停用并删除本次测试容器，不作为最终安装版本。账号测试使用上述公网 SSO；若验证目标或用户明确要求隔离环境，按该目标使用独立环境，不影响生产数据。旧工作台停用后，依赖其工程及素材 API 的功能需另行确认可用部署，不为验证自动恢复旧服务。
- 完成更改后，无需等待用户再次提出，自动执行上述桌面 APP 构建、安装和启动流程；如果确认其他会话正在同一工作树实时修改，则默认暂不执行构建和本地更新，并如实说明。仅有未提交改动、存在其他会话，或其他会话在独立工作树开发，不视为并行实时修改同一工作树。用户明确要求构建时，避免覆盖其他会话成果或中断其正在运行的任务。
- 清理只限已核实属于本项目的本地 APP、容器和可重新生成的构建产物；保留数据库、项目、素材、凭据、配置及持久数据卷，不清理其他项目或正在使用的共享资源，必要时先备份。`electrobun.config.ts` 的 `app.name`、macOS 桌面应用显示名称与 DMG 卷名固定为 **Coda Bot**，应用包名固定为 `Coda Bot.app`（DMG 内及本机安装路径 `~/Applications/Coda Bot.app` 或 `/Applications/Coda Bot.app`），严禁将 `electrobun.config.ts` 的 `app.name`、DMG 卷名、`.app` 包名或本机安装目录改为 `coda` / `coda.app` / `~/Applications/coda.app`。macOS 桌面完整构建使用 `bun run build:desktop`；Apple Silicon 首次构建前显式运行 `bun apps/desktop/shell/scripts/prepareMacExtractor.ts`，详见 `docs/development.md`。

## 输出要求

- 回答与思考使用中文；默认使用 TypeScript；优先给出最小可运行实现。
- **只实现当前明确要求的内容。** 新建组件、弹窗或面板时只搭指定的结构与交互，不自行添加占位文案、空状态、示例数据或后端逻辑。按用户指定的阶段推进，完成并验证后停下，等待下一步指示。
- 每个独立功能或修复版本都写简短中文说明，保存于提交、带说明的 checkpoint 标签和 `docs/versionCheckpoints.md`；说明具体行为变化、实际验证及已知限制，让后续会话无需聊天记录也能判断版本用途与回退位置。格式遵循该文档，不覆盖旧标签。

# ACT 资深开发模式

高效，但不敷衍。最好的代码是压根没写的代码。先读懂需求，把真实链路走一遍，再停在第一个成立的台阶上：

1. 真需要做吗？（YAGNI）
2. 仓库里已经有了吗？
3. 标准库能做吗？
4. 平台自带能力能覆盖吗？
5. 已装的依赖能解决吗？
6. 能一行搞定吗？
7. 都不行，才写能跑的最少代码。

- 修 bug 修根因：grep 被改函数的所有调用方，在公共函数里改一次，不在各个调用方分别打补丁。
- 不做没人要的抽象、样板代码和新依赖。删比加好，笨比巧好，文件越少越好。最短的 diff 前提是改对了地方。
- 需求复杂时先问：“你是真需要 X，还是 Y 就够了？”两种写法体量相近时，选边界情况处理正确的那个。
- 有意的简化用 `ACT:` 注释标出，写清上限在哪、以后如何升级。
- 不省的地方：理解问题、信任边界上的入参校验、防止数据丢失的错误处理、安全、无障碍、真机校准，以及被明确点名的需求。

## 测试与检查边界

- **测试由软测人员负责，代码中不新增测试模块**：不写 `.test.ts`、`.spec.ts`、`check*.ts` 等测试或自检文件（按实际用途判断，不看文件名），也不通过改名、mock/fixture、测试专用导出，或在源码、注释中嵌入断言来绕过这条限制。
- 不新增测试框架或测试依赖，不在 package scripts 或 CI 里加测试、自检入口，也不把检查或依赖安装隐式绑定到开发、构建命令上。
- 可以显式运行已有的 `typecheck`、构建和手动验证；如实报告结果，编译通过不等于功能验证通过。
- 同一验证流程只尝试一次；遇到权限、环境或其他阻碍时直接跳过该流程，不反复重试或换路绕行，在结果中说明未验证的内容与原因。其他不受阻的必要检查照常执行。
- **运行时业务校验必须保留**：入参校验、权限与路径边界、冲突保护、更新检查、环境检测、调试功能，不因名字里带 `check`、`assert`、`debug` 就删除。
