# 双 NewAPI 站点身份与权益设计

> **状态（2026-10-30 归档）：除第 5 节（双站点上游配置校验与 NewAPI 协议路由原语）、第 8 节（站点租户权益映射与错误语义）、第 12 节（上游凭据安全原则）与第 17.4 节（工作台跨标签页会话规则）在对应边界内继续沿用外，本文其余章节全部失效，统一以 [CODA-CLOUD-SSO 规则](../cloudSso.md) 为准。**
> 尤其是「仅支持两个站点、不建本地账号/支付/管理员、桌面设备码授权、`apps/desktop/server` 负责身份与设备授权、身份存工作台 SQLite」均已由 `apps/sso/server`（三租户 `coda`/`siteA`/`siteB`、OIDC 授权码+PKCE、PostgreSQL、SSO 积分与 EZpay、`/v1` 计费网关）取代。
> 前置设计：[视频生产 SaaS 顶层架构与工程规则](../videoSaasArchitecture.md)、[站点接口规范白皮书](../siteApiWhitepaper.md)。

## 1. 背景与需求变更（已取代，见 `cloudSso.md` §1、§4）

最初目标是单站点、单模型上游。历史阶段（2026-10-25）曾确认改为：

- 固定提供两个 NewAPI 站点 `siteA`、`siteB`，用户可选择站点登录或注册。
- 两个站点的账号、套餐、额度、模型、工程、素材、任务和作品完全独立。
- 后续再完整自建本地账号、管理员、套餐、计费和充值体系。
- 管理员未来将能设置新注册用户默认去 `siteA`、`siteB` 或本地账号系统，但该策略依赖本地管理员与本地账号体系，不在本阶段实现。
- OAuth、Passkey 后置，本阶段只处理 NewAPI 登录、注册、双重验证、会话刷新和桌面设备授权。

本阶段是历史**双站点身份与权益接入**记录；现已由 `cloudSso.md` 的三租户 SSO 与 `/v1` 计费网关取代。

## 2. 历史阶段目标（已取代，见 `cloudSso.md` §1）

1. 固定支持两个且仅两个 NewAPI 站点，不开放自定义站点。
2. 两站分别完成登录、注册、双重验证、会话刷新、退出和桌面设备授权。
3. 使用真实接口展示各站点的套餐、额度、可用模型范围和充值/管理入口。
4. 站点显示名和 Origin 先使用占位配置，按新项目初始化，不保留、不迁移既有用户或工程数据。
5. 为后续统一模型调用提供固定、可审计的站点与凭据边界。

## 3. 历史非目标（已取代，见 `cloudSso.md` §1、§6、§8、§11）

历史阶段未做、现已由 `cloudSso.md` 承接的内容：

- OAuth、Passkey 或其他第三方登录协议。
- 本地账号、管理员后台、默认注册策略、支付、充值、订单或钱包。
- 模型目录与生成协议改造、旧供应商删除、Agent 推理切换。
- 跨站点账号合并、项目共享、额度共享、负载均衡或故障切换。
- 免密切换、双活动会话、通用多供应商注册中心。
- 真实付费模型调用或真实 R2/AWS 的新增验收。

这些范围已由 `cloudSso.md` 承接（跨租户合并、额度共享与故障切换仍严格禁止）。

## 4. 历史总体结构（已取代，见 `cloudSso.md` §2、§3）

```text
网页 / 桌面
    │ 选择 siteA 或 siteB
    ▼
工具 SaaS 服务端
    ├─ 固定站点注册表
    ├─ 身份路由与会话
    ├─ 设备授权与桌面账号存储
    └─ 权益适配与充值/管理链接
         │                       │
         ▼                       ▼
    siteA NewAPI             siteB NewAPI
    独立账号与数据            独立账号与数据
```

两个 NewAPI 是上游站点，不是两套工具 SaaS。网页和桌面只访问工具 SaaS。

## 5. 固定站点注册表

### 5.1 配置模型

```ts
type SiteId = "siteA" | "siteB";

type CloudSite = {
  id: SiteId;
  label: string;
  origin: string;
  verifyPath: "/api/user/login/2fa" | "/api/user/login/verify";
  identityProvider: SiteEntitlementProvider; // NewAPI 适配器，实现身份与可选权益
};
```

- 注册表只能在服务端配置和校验，双站点数量固定为 2，`id` 和 `origin` 均不得重复。已迁入 `apps/sso/server`（与 `coda` 自建租户共同组成三租户注册表，见 `cloudSso.md` §4）；权益能力直接来自每个站点的 `identityProvider.entitlement`，不存在单独的 `entitlementClient` 字段。
- 客户端只能提交 `tenant_hint` 预选登录页，不能提交站点 URL、issuer、用户 ID、角色或供应商配置，也不能作为授权依据。
- `siteA` 未显式设置 `CODA_SITE_A_ORIGIN` 时仅在配置层取默认值 `https://aitreez.com`（显示名默认「词元树」）；`siteB` 的显示名和 Origin 由配置提供，实际部署时由管理员填写，不能把示例地址当成生产地址。所有 Origin 均须通过同一套 HTTPS 根地址校验。
- 每个站点分别创建 NewAPI 身份适配器，不共享凭据。
- 不保留单站点身份装配分支，也不保留或迁移既有账号与工程数据；新项目从空数据开始。

### 5.2 身份路由（双站点上游部分继续有效，三租户完整规则见 `cloudSso.md` §4）

- `siteA`/`siteB` 的登录、注册、发送验证码和双重验证在 `apps/sso/server` 内按租户选择对应 NewAPI 身份服务。
- 登录成功后，业务请求从会话的 `tenant` 与 `profile.issuer` 反查站点，不能信任客户端传入的租户或 `userId`。
- 站点租户以 `tenant + (issuer + subject)` 生成唯一用户，同一邮箱在三个租户形成三个独立用户。
- 原 NewAPI 登录、注册和 2FA 逻辑复用，不重写协议，不为双站点复制两套公共实现。

## 6. 会话与站点切换（已取代，见 `cloudSso.md` §5、§12、§13）

- 网页同时只保留一个活动会话。
- 网页切换账号或租户时必须先退出再重新登录。
- 桌面改为通过 OIDC 授权码 + PKCE 登录 SSO，由桌面本机服务按 SSO issuer 加密保存令牌（不再按 `siteId` 保存旧设备令牌）。
- 某租户的 401 只影响当前会话，不删除其他租户的项目、素材或任务。
- 套餐失效或禁用只停止新生成，不删除历史项目与作品。
- 退出和切换必须区分数据归属，不能串写项目。

## 7. 桌面设备授权（已取代，改为 OIDC 授权码 + PKCE，见 `cloudSso.md` §5、§13）

### 7.1 授权绑定

- 桌面发起、轮询和领取设备授权必须带 `siteId`。
- 云端在设备授权记录中保存 `siteId`，确认页只能批准同站点的请求。
- A 站点的登录状态不能批准 B 站点的设备，B 站点设备令牌不能访问 A 站点的数据。
- 设备授权记录继续关联原始网页登录会话，网页退出或身份失效应使关联设备失效。

### 7.2 桌面存储

- `CODA_DESKTOP_ACCOUNT_ORIGIN` 仍指向工具 SaaS，不是任何一个 NewAPI 上游。
- 桌面账号加密存储增加 `siteId` 维度，密钥和文件权限沿用现有 `0600/0700` 与原子写入。
- 新项目直接按 `siteId` 创建账号加密存储，不读取、不迁移旧账号记录；两个站点不得共享设备令牌。
- 冷启动恢复按站点分别处理，断网不自动清除有效设备凭据，只有明确 401 才清理当前站点登录。

## 8. 权益模型与商业入口

### 8.1 统一返回结构

```ts
type SiteEntitlement = {
  status: "active" | "expired" | "disabled";
  plan: { code: string; name: string };
  modelIds: string[];
  quota: null | {
    unit: string;
    remaining: string;
    resetAt: number | null;
  };
  manageUrl: string;
  rechargeUrl: string;
};
```

- 每站适配器负责把实际 NewAPI 字段映射到统一结构，原始字段不得泄漏到页面或业务层。
- 权益查询使用当前会话所属站点的用户凭据，不使用全站管理 Key。
- `modelIds` 为空表示无可用模型；`quota: null` 表示不提供展示值，不表示无限额度。
- 金额、额度和计价数量使用十进制字符串，不使用浮点金额。
- `manageUrl` 与 `rechargeUrl` 只允许配置过的 HTTPS 地址，桌面通过安全的系统外链打开，不新建支付或钱包页面。

### 8.2 错误语义

- 权益接口 401 表示登录失效，按当前站点处理，不跨站点重试。
- 套餐失效或账号禁用返回明确状态，不伪造 active 权益。
- 额度不足不自动重试，展示当前站点充值入口。
- 接口异常不返回上游令牌、完整签名 URL、原始凭据或敏感响应。

## 9. 数据隔离与迁移（已取代，见 `cloudSso.md` §4、§9）

### 9.1 数据归属

- 项目、素材、任务、作品、设置和 S3 对象键全部按 `userId` 隔离。
- 普通项目接口只从当前会话取得用户，不接受用 `siteId` 或 `userId` 查询其他站点数据。
- 切换站点后旧数据仍保留在原站点，但不合并、不复制、不在新站点展示。
- 不做跨站点项目迁移、素材复制、额度共享或故障切换。

### 9.2 新项目初始化

- 本项目按新项目处理，不保留、不迁移既有用户、工程、素材或账号记录，也不删除任何现有数据目录。
- 两个站点的用户和数据只在首次登录、注册和创建时产生，初始均为空。
- 设备授权的 `siteId` 可放在密封记录中，不为双站点单独重建数据库。
- 未来修改站点 Origin 必须单独规划身份迁移，不能把换域名当成普通配置更新。

## 10. 对后续任务的约束（已取代，见 `cloudSso.md` §6、§7）

- 后续生成任务需在密封数据中保存 `siteId`，后台只能按该站点执行，不能读取“当前活跃站点”。
- 任务同时绑定提交时的 `sessionId` 和 `projectId`，执行前重新验证原会话、用户和项目归属。
- 站点选择不能覆盖项目归属，不能用另一个站点的凭据或额度继续原任务。
- 本阶段不修改旧生成路径；下一阶段统一模型目录和生成协议时再移除旧供应商与用户 Key。

## 11. HTTP 边界（已取代，见 `cloudSso.md` §3、§5、§10、§12）

| 接口 | 规则 |
| --- | --- |
| `GET /api/cloud/status` | 公开状态：`mode`、`identityProvider`、`generationEnabled`、`textEnabled`。`identityProvider` 是身份适配器标识（当前固定为 `"newApi"`），**不是**站点 ID 或站点 Origin；页面不应据此判断当前站点 |
| `GET /api/cloud/sites/list` | 始终返回两个固定站点的 `id`、`label`、`available` 和 `options`；`available` 表示该站本次 `options` 查询成功，失败时为 `false` 且 `options: null`，不隐藏或删除站点。不返回 Origin、密钥或管理配置 |
| `POST /api/cloud/auth/register` | 请求包含 `siteId` 和注册信息，由对应 NewAPI 处理 |
| `POST /api/cloud/auth/sendCode` | 请求包含 `siteId` 和验证码目标信息 |
| `POST /api/cloud/auth/login` | 请求包含 `siteId` 和登录信息 |
| `POST /api/cloud/auth/verify` | 请求包含 `siteId`、挑战标识与验证码；挑战与站点不一致返回 400 |
| `GET /api/cloud/auth/me` | 只使用当前会话，返回当前站点身份 |
| `POST /api/cloud/auth/logout` | 只处理当前会话，不影响其他站点的数据；`x-coda-user` 与 Cookie 会话的本地 `userId` 不一致时返回 409 且不清 Cookie，避免旧标签页误删新会话 |
| `POST /api/cloud/auth/device/start` | 请求包含 `siteId`、挑战与设备名称；清理过期授权时保留仍被有效 `deviceSessions` 引用的记录，1000 条容量只统计未过期 `pending` |
| `POST /api/cloud/auth/device/poll` | 请求包含 `siteId`、设备码与校验值，并校验记录站点一致 |
| `GET /api/cloud/auth/device/info` | 从授权记录返回站点、状态和短码，不接受客户端改站点 |
| `POST /api/cloud/auth/device/approve` | 当前会话只能批准同站点设备请求 |
| `GET /api/cloud/account/entitlement` | 返回当前会话所属站点的统一权益结构 |

除公开路径与 Bearer 设备路径外，业务请求可带 `x-coda-user`（页面已认证的 `IdentityUser.id`）：

- 与服务端会话 `userId` 不一致返回 409 并带 `x-coda-identity: mismatch`，不执行写操作。
- 写请求（非 GET/HEAD/OPTIONS）必须带该头，缺失同样 409；普通读请求缺失时仍按 Cookie 会话返回，带错则 409。`GET /auth/me` 是身份探测端点，不受该头限制，供跨标签页同步读取当前 Cookie 的真实身份。
- 该头只是拒绝条件，不能代替 Cookie/Bearer 鉴权，也不作为登录依据；桌面 Bearer 路径与公开路径不读取它。

错误语义按实际实现区分：

- 缺少或非法的 `siteId` 返回 400。
- 会话或设备令牌失效返回 401，只清理当前会话。
- 跨站点设备批准或跨站点轮询返回 403；用其他站点的会话读取本属于别站的数据按资源不存在返回 404，均不泄露另一站点的资源。
- 409 只用于真实状态冲突，例如设备请求已处理、授权记录已失效、请求标识内容冲突、偏好修订过期，或页面预期身份与当前会话不一致。
- 上游不可达或返回 5xx 时返回 503；上游响应结构无法解析时返回 502；权益适配缺失返回 501。内部适配器错误文案（例如「账号服务响应无效」）只出现在服务端错误对象与日志中，`apps/desktop/server/src/app.ts` 的统一错误处理会把所有 5xx 对外文案改写为「服务暂时不可用，请稍后再试」，客户端拿到的不是适配器原文；状态码本身仍是 502/503。
- 路由继续遵循一接口一文件，变更后执行 `bun run routes`，不手改生成文件。

## 12. 安全与隐私

- 用户站点令牌只由工具服务端加密保存，浏览器和桌面页面不可见。
- 不用全站管理 Key 代替用户凭据，不在两个站点间共享管理密钥。
- 桌面存储继续使用独立密钥、私有权限和原子写入。
- 日志不得记录站点令牌、完整签名 URL、密码、验证码或敏感响应。
- 站点切换、退出和设备撤销不能造成跨站点数据泄露。
- 普通设置和 localStorage 不保存站点访问令牌。

## 13. 历史实施任务边界（已取代，见 `cloudSso.md` §15）

### 任务一：注册表与身份路由

- 固定双站点注册表、身份服务映射和会话反查，站点显示名与 Origin 使用占位配置。
- 登录、注册、验证码和 2FA 按 `siteId` 路由。
- 提供两个站点的公开标识与登录方式，不开放站点增删。
- 新项目从空数据开始，不做历史数据兼容或迁移。

### 任务二：网页与桌面双站点登录

- 网页站点选择、登录/注册切换、独立失效处理与在途结果清理。
- 设备授权、确认、领取、撤销和冷启动恢复全部绑定 `siteId`。
- 桌面账号加密存储按站点隔离创建，不读取或迁移旧账号记录。

### 任务三：权益展示与真实验收

- 两站实际字段映射为统一权益结构。
- 展示套餐、额度、可用模型范围和充值/管理入口。
- 同步架构、运行和身份文档。
- 不修改模型生成协议，不实现 OAuth，不宣称后续阶段完成。

## 14. 历史验收标准（已取代，见 `cloudSso.md` §15）

- 两个隔离的真实 NewAPI 实例中，相同用户名也形成两个独立用户和两套工程数据。
- 两站分别完成注册、登录、会话刷新和退出；A 的会话不能读取 B 的工程、素材或权益。
- 切换站点后必须重新登录，旧页面和在途结果不能混入新站点。
- 桌面分别完成设备授权和冷启动恢复；A 不能批准 B，B 的令牌不能访问 A。
- 新项目从空数据开始，两个站点互不可见对方用户、工程和素材；不执行或要求任何历史数据迁移。
- 两站套餐、额度、模型范围和充值链接按真实接口展示，不伪造权益。
- 全仓类型检查与标准构建通过；桌面先按当前 macOS ARM 环境验收，Windows/Intel 留到后续。
- 不触发真实付费模型调用，不改变既有 S3 行为，不实现 OAuth。

## 15. 历史后续阶段规划（已由 `cloudSso.md` 承接并取代）

1. **统一模型目录、调用与计量**：移除旧供应商和用户 Key，保存模型、站点、任务和用量回执。
2. **自建账号、管理员与注册策略**：建立本地用户、角色、管理员后台，允许配置默认注册目标 `siteA`、`siteB` 或 `local`，但本地计费后端尚未启用。
3. **自建计费、充值与本地账号启用**：订单、支付、回调、账单、额度发放、模型扣费、对账和防重复入账，正式允许默认注册到本地账号系统。
4. **跨端工程接力、Agent 与全端收尾**：完成工程来源、桌面接手、资产回流、Agent 推理统一和平台验收。

每个阶段都必须单独完成设计评审和实施计划，不能把后续功能提前塞入本阶段。

## 16. 接口与资料来源

- 站点显示名和 Origin 允许使用占位配置，实施与验收时使用隔离真实地址替换，不把占位地址当成生产配置。
- NewAPI 官方文档作为接口基准，项目现有 `identity/newApi`、`identity/types`、`providers/models` 和媒体类型作为字段与错误语义补充。
- 官方鉴权说明：[NewAPI Authentication](https://github.com/QuantumNous/new-api/blob/master/docs/authentication.md)。
- 官方接口文档仓库：[NewAPI Docs v1](https://github.com/QuantumNous/new-api-docs-v1)。
- 官方用户模型字段：[NewAPI `model/user.go`](https://github.com/QuantumNous/new-api/blob/master/model/user.go)。
- 统一接口映射另见[NewAPI 接入契约](../newApiIntegration.md)，不依赖额外字段样例或任何密钥。

后续若直接移植 NewAPI 代码，必须另行审查其 [AGPL v3 许可证](https://github.com/QuantumNous/new-api/blob/master/LICENSE) 的源代码开放、修改声明和网络交互提供源代码义务；仅调用 API 与直接复制代码不是同一件事。

## 17. 历史阶段实现与验证记录（2026-10-25 归档；17.4 工作台跨标签页会话规则继续有效）

### 17.1 实际代码位置

| 范围 | 实现 |
| --- | --- |
| 固定注册表 | `apps/lite/server/src/utils/cloud/sites.ts`：`createCloudSites()`，每站 `verifyPath` 与 `createNewApiIdentityProvider` |
| 身份路由 | `apps/lite/server/src/utils/cloud/identity.ts`：每站一个 `createIdentityService`，`authenticate`/`authenticateStoredSession` 按 `profile.issuer` 反查 |
| 公开站点列表与权益 | `apps/desktop/server/src/routes/cloud/sites/list.ts`、`apps/desktop/server/src/routes/cloud/account/entitlement.ts` |
| 权益映射 | `packages/identity/src/newApi.ts` 的 `entitlement()`，使用 `GET /api/user/self` 与 `GET /api/user/models` |
| 设备授权 | `apps/lite/server/src/utils/cloud/device.ts`：`start/info/approve/poll/authenticate` 全部绑定 `siteId`；过期清理保留仍被 `deviceSessions` 引用的授权记录 |
| 网页 | `apps/lite/web/src/authPanel.vue`（站点选择、串行化切换、站点列表手动刷新）、`apps/lite/web/src/api.ts`（跨标签页 Web Locks / BroadcastChannel、预期身份）、`apps/lite/web/src/app.vue`（退出转换、跨标签页身份同步）、`apps/lite/web/src/settingsPanel.vue`（当前站点权益） |
| 预期身份一致性条件 | 前端 `sessionFetch` 发 `x-coda-user`；服务端 `apps/lite/server/src/utils/cloud/index.ts` 统一中间层核对，退出在 `apps/desktop/server/src/routes/cloud/auth/logout.ts` 额外核对本地会话 `userId` |
| 桌面 | `apps/desktop/server/src/utils/desktop/account.ts` 与 `apps/desktop/web/src/components/settings/panels/account.vue`，文件名和 AAD 为 `origin:siteId` |

### 17.2 完成情况

- 任务一（提交 `e6150ab`、修复 `91174d4`）：固定注册表、身份路由、公开站点列表、权益适配、设备授权站点绑定。
- 任务二（提交 `95d1f18`、修复 `d03dcc9`）：网页站点选择与串行化切换、桌面按站点设备授权与存储、动态站点可用性。
- 任务三（提交 `dac2094`，修复见同级任务报告 Fix round 1）：`settingsPanel.vue` 增加当前站点权益展示，并在偏好读取失败时仍等待权益请求结束才释放刷新锁；README、AGENTS、`development.md`、`cloudRuntime.md`、`moduleBoundaries.md`、`videoSaasArchitecture.md`、`newApiIntegration.md`、`packages/identity/readme.md` 与本文件同步为实际行为，验证声明按“实测 / 仅代码确认 / 未验证”分级。
- 终审修复轮（提交见 17.5）：修正设备授权记录生命周期、退出转换与跨标签页会话同步、预期身份一致性条件、注册验证码误清密码、站点列表手动刷新和 5xx 文案说明；不改变路由形状、账号模型或产品阶段。

### 17.3 验证证据分级

证据按“真实页面/HTTP 实测”“仅代码分支确认”“未专项验证”三类分别记录，不把后两类并入通过范围。

#### 17.3.1 真实页面或真实 HTTP 实测通过

两个隔离的真实 NewAPI 实例（各自独立数据库与端口）、真实 HTTP、真实浏览器与 macOS ARM 开发客户端：

- 同名账号在两站生成不同 `userId`，工程、素材、任务与权益互不可见（A 的项目在 B 的列表与 B 的会话下均不可见）。
- 跨站访问：A 的会话读取 B 的项目/任务/素材按 404 处理，跨站设备批准与跨站轮询返回 403，会话失效（含伪造 Cookie）返回 401，设备令牌与 Cookie 混用返回 401。
- 网页切换站点：登录 A 后退出（Cookie 被清除、`/auth/me` 401）→ 登录页重新出现站点选择 → 切到 B 后表单为空、标题为登录页 → 登录 B 后项目下拉为 B 的项目；B 登录后刷新页面仍为 B。该实测覆盖“必须先退出再登录”和“普通刷新不串站”。
- 桌面按 `siteId` 完成设备授权与冷启动恢复；A 的会话不能批准 B 的设备，B 的设备令牌不能读取 A 的项目；`me` 在两站分别返回两个不同 `userId`；两站设备凭据分别位于 `origin:siteId` 派生的文件名中。桌面面板一次只显示并使用当前选中站点的设备凭据，另一站的凭据只是可恢复的持久化状态；这不等于网页存在同 Cookie 的双活动会话，也不构成账号合并。
- 两站「账号设置」分别展示真实 `status`、`plan`、模型数量、剩余额度与 `manageUrl`/`rechargeUrl`，刷新与重新登录后不串站；模型为空时显示「当前没有可用模型」。
- 刷新锁：真实浏览器内用当次会话的一次性 `fetch` 拦截（`settings/get` 失败、`account/entitlement` 延迟 4 秒，未写入仓库）实测——权益请求结束前「重新读取」保持禁用，连点 3 次只触发 1 次权益请求，权益本身仍打真实服务端并正常渲染。
- 默认官方 `/2fa` 可用；显式配置 `/verify` 的站点只走 `/verify`，没有自动回退，另一未配置站点仍走 `/2fa`。
- 单站停机时该站 `available: false`、`options: null`，另一站仍可登录；该站权益请求返回 503。
- 全仓 `typecheck`、`build:server` 与 `git diff --check` 通过。

终审修复轮新增的真实证据（隔离数据目录 + 两个真实 NewAPI + 同一浏览器上下文两个标签页）：

- 设备授权：确认领取令牌后只把授权记录 `expiresAt` 在隔离库改为过去（人工仅调整隔离挑战期限），另一站发起真实 `device/start` 后原设备 `me`/`projects` 仍 200；设备会话到期后 401，且下一次 `start` 才清掉授权记录。容量 SQL 改为只统计未过期 `pending`，该项由代码复审确认；未做 1000 个有效 `pending` 的规模压测。
- 慢退出：`docker pause` 隔离 NewAPI 后从真实页面退出，期间不出现登录页；恢复后退出完成、提示未确认上游撤销，随后回到登录页再登录 B 成功。该轮只覆盖“退出完成后登录 B”的顺序，未在同一时序观测“B 登录后 A 的迟到退出响应到达”；锁覆盖请求与结果，`clearUser()`/`accept()` 在锁返回后执行。HTTP 层同时验证旧页面退出请求（预期 A、Cookie B）返回 409 且无清 Cookie 头。
- 多标签页：两页都在 A 时，标签页 1 退出并登录 B，标签页 2 同步为 B；旧页面带 A 预期身份写 B 返回 409，B 未产生错位项目，正常 B 写请求 201。
- 写请求缺少预期身份返回 409；身份一致时正常 201；读请求带错身份 409。Bearer 设备路径不受该头影响。
- 登录页「刷新站点列表」在站点停机恢复后同一页面即可恢复可选。
- 发送注册验证码失败后密码保留（隔离 NewAPI 临时开启邮件验证后实测；未开启该功能时按钮不显示）。

复审修复轮新增的真实证据（隔离数据目录 + 两个真实 NewAPI；隔离库为该站用户手工写入 TOTP secret，真实挑战与校验仍由 NewAPI 完成）：

- 普通 401 无 Cookie 副作用：无 session 与伪造 session Cookie 的 `GET /auth/me` 返回 401 且**不含** `Set-Cookie`；持有真实 flow Cookie 时该 401 之后仍可用同一 flow 完成验证得到 200；显式退出仍下发两条清 Cookie 头。
- 普通双标签页 2FA：页 1 密码登录拿到 `challenge`，页 1 用真实 TOTP 完成登录成功。
- 错误密码登录 401、注册 201 均不影响其他标签页既有会话；站点恢复后登录页手动刷新即可重新选择。
- **更正**：第二轮实测记录的事件类型与当时的代码不一致（challenge 与退出当时实际广播 `signedOut`），且“连续转换页 2 收到 `identity(B)`”只覆盖了单次转换，没有覆盖两页同时提交与晚到旧通知。这些结论不再作为证据使用，见下方第三轮。

第三轮（简化架构）新增的真实证据（隔离数据目录 + 两个真实 NewAPI，另起 5193 端口，不触碰控制方 5192 的进程）：

- 退出无响应：停止 SaaS 后从页 1 点击退出（请求未到达服务端），页 1 reload 后按真实 Cookie 恢复为已登录 B，页 2 同样按真实 Cookie 恢复，未出现“一页工作台、一页登录页”的分裂，也没有伪报退出成功；恢复 SaaS 后两页身份一致。
- 并发转换：页 1 用正确密码登录（响应已返回 200、延迟 5 秒交付），期间同上下文广播 `transition`；页 1 的登录结果没有被丢弃，最终 reload 后按真实 Cookie 显示该用户（RED 构建在同场景下停在登录页而 Cookie 已属于该用户）。
- 旧通知不覆盖新身份：通知不再携带身份，只有 `transition`/`changed`，晚到的 `changed` 只触发重新读取真实 Cookie。
- 2FA：两个未登录标签页下，页 1 拿到 challenge，页 2 收到 `changed` 后 reload、flow Cookie 未被清除；页 1 用真实 TOTP 完成登录，页 2 重载后为同一身份。
- 预期身份与边界：错误预期身份写 **409**、正常写 **201**、B 读 A 的素材与任务 **404**；普通 401 与密码错误登录均无 `Set-Cookie`；显式退出下发两条清 Cookie 头；身份不符的退出 409 且会话仍 200。
- 主题：本页 `settings/save` 保存 `dark` 后 reload，`document.documentElement.dataset.theme` 为 `dark`，说明重载路径会加载当前用户主题（远端换身份不再直接替换界面）。

第四轮（N7/N8/N9）新增的真实证据（隔离数据目录 + 控制方提供的两个真实 NewAPI `3121/3122`，自起 5195 端口）：

- N8 排队丢表单：同一上下文两个未登录标签页，前一页先取得锁（其登录响应延迟 4–5 秒交付），后一页在其锁内提交 2FA 账号并排队。RED 构建下后一页被补偿重载、challenge 表单丢失（数据库遗留 1 条未被使用的 `loginFlows`，页面显示前一页用户）；修复后同一时序下 challenge 表单保留，用真实 TOTP 完成 `POST /api/user/login/2fa` 登录成功，前一页重载后为同一身份。
- N9 失联计时器：一页真实取得 `coda.cloud.cookie` 锁并真实等待 50 秒，另一页在取得锁后广播 `transition` 后不再发 `changed`。45 秒到期时持锁页**没有被 reload**，锁在 50 秒后正常释放。**该证据的局限**：当时的广播消息不含合法 revision，且持锁页没有经过 `runCookieChange()`，因此不能排除“消息被修订号比较忽略”这一解释；计时器真正进入 `applyResult()` 的路径仍只有代码确认。
- N7 恢复提示：干净隔离上下文中写入恢复提示后重载，`/auth/me` 200 时 `[role=alert]` 仍显示该提示；主动登录成功后旧提示被清除。`recovery + 主题读取失败` 的共存组合在浏览器中未稳定复现，只做了构建产物与代码路径确认。
- 回归：普通双页 2FA 可用且 flow Cookie 未被另一页清除；错误预期身份写 409、正常写 201、B 读 A 素材/任务 404；普通 401 无 `Set-Cookie`、显式退出仍下发两条清 Cookie 头、身份不符的退出 409 且会话仍 200。

第五轮（N10/N7/N11）新增的真实证据（隔离数据目录 + 控制方提供的真实 NewAPI `3121/3122`，自起 5198 端口）：

- N10 分配即应用：`51fb38c` 构建中在登录请求进行期间读取 `localStorage` 得到已写出的 `revision=1`，此时 Cookie 尚未改变、新打开页面仍停在登录页；数据库/Cookie 状态与 `revision` 不一致，印证“已分配被当成已应用”。
- N10 修复后启动协调：另一页用真实原生锁持锁 6 秒期间，本页读取身份被阻塞 6002 ms 后才返回；用真实慢登录（上游暂停）制造在途写锁时，新打开/重载页面停在“加载中”直到锁释放，随后按实际 Cookie 显示正确用户。
- N7/N11：干净隔离上下文中写入恢复提示后重载，身份有效（`/auth/me` 200）时 `[role=alert]` 仍显示该提示；随后主动登录成功，旧提示消失。
- 回归：普通双页 2FA、409/201/404、普通 401 无清 Cookie、显式退出清 Cookie、身份不符的退出 409 均通过。

第六轮（N12）新增证据（隔离数据目录 + 真实 NewAPI `3121/3122`，自起 5199 端口）：

- 缺陷与修法：`readIdentityAfterPendingChanges()` 原实现把 `navigator.locks.request()` 的返回值直接返回，回到外层 `finally` 后才读 `initialRevision()`。锁释放到该读取之间若另一页完成了一次新登录，本页会把**新水位**配给**旧身份**（401/旧用户），随后那次 `changed` 因修订号不新而被丢弃，页面永久停在旧状态。现在身份结果与完成水位在同一个锁回调内成对取得，锁外只应用这组配对值。读取失败（`paired=false`）时不应用配对值、不推进 `appliedRevision`；本页收尾的重载条件是 `pendingRevision > appliedRevision`（即读取之后确实又完成了新的转换），与 `pairedRevision` 本身不构成重载判据。
- 修复前（`19a864f` 构建）复现：在页面内给 `navigator.locks.request` 包一层，让 `request()` 返回后先等待 15 秒再交回调用方（等价于“锁已释放、外层收尾尚未执行”的窗口），同时让另一页在该窗口内完成真实登录并提交 `revision=1`。结果：本页 `/auth/me` 返回 401、随后被另一页改写为 200（同一 Cookie 属 `n10x`），但页面**停在登录表单**，`localStorage` 水位为 `1`；日志显示锁在 `t=…190` 释放、外层读取水位在 `t=…3192`，读取到的是 `1`。
- 修复后同场景：同一包层、同一时序下页面最终显示 `n10x` 工作台，水位 `1`，不再停留登录页。
- 第七轮（N13）：`boot` 读取恢复提示时不再删除存储项。实测：写入提示后，在启动身份读取失败（401）并由 pending 触发一次补偿重载的分支上，提示在重载后仍显示；点击「关闭提示」后再次重载不再出现；重新写入提示后主动登录成功，提示与存储项都被清除。
- 回归（真实 HTTP，5199 构建）：写请求缺 `x-coda-user` 409、带正确头 201、带错位头 409；B 站会话读 A 站项目 404；普通 401 无 `Set-Cookie`；显式退出下发两条清 Cookie；身份不符的退出 409 且会话仍 200；普通 2FA（`n10tfa` + 真实 TOTP）可完成 `POST /api/cloud/auth/verify` 并 `/auth/me` 200；另一页持锁 6 秒期间本页 `boot` 的 `/auth/me` 在网络面板中于锁释放后才发出。
- 证据局限：上面的窗口是用页面内 `navigator.locks.request` 包层人为拉长的（真实浏览器里该窗口通常是毫秒级），因此它证明的是“该窗口一旦出现就会失败/修复”，不等于自然时序下已稳定命中；包层只存在于测试页内存，未改应用代码、未改服务端响应。

#### 17.3.2 仅代码分支确认（无专项实测）

- `quota: null` → 「站点未提供额度信息」：NewAPI 的 `/api/user/self` 始终返回 `quota`，本轮无法在不改上游的前提下制造该响应，页面文本未在真实页面观察到；该分支只有代码与类型保证。
- 慢 2FA 响应跨切换：本轮验证了普通 2FA 的跨标签页流程，但没有制造慢 2FA 响应复测。
- 跨标签页 `transition` 发送方中途失联时接收方 45 秒后按同一结束路径重载：只有代码分支确认，未专项实测。第四轮曾用真实原生锁 + 真实 45 秒等待观察“持锁页未被 reload”，但当时的广播不含合法 revision、持锁页也没走 `runCookieChange()`，不能证明计时器真的进入了 `applyResult()`（见 17.3.1 的 N9 条目）。
- 1000 个未过期 `pending` 触发 429 的容量上限未做规模压测。

#### 17.3.3 未验证范围

- Windows、macOS Intel 与正式安装包签名/公证。
- 真实 Cloudflare R2、真实 AWS S3、生产 HTTPS Endpoint。
- 真实 Turnstile、OAuth/Passkey。
- 真实付费模型调用与生成结果写回 S3。
- 2FA 慢响应竞态的专项复测（本轮只验证挑战与验证的正常路径与站点级非回退路径）。

### 17.4 网页跨标签页会话规则

浏览器 Cookie 在同一 Origin 的所有标签页共享，页面内身份与锁只在各自标签页有效，因此按以下规则协同：

- 登录、双重验证和退出统一在原生 Web Locks（`coda.cloud.cookie`）内提交，跨标签页串行；锁请求 45 秒只限制“等待获取锁”，取得锁后的请求受客户端 30 秒超时约束。浏览器缺少 Web Locks、BroadcastChannel 或可用的 `localStorage` 时转换直接报错，不静默降级。注册不建立或改写 Cookie，不进入该锁。
- 通知只携带一个**在锁内分配的单调修订号**（`transition`/`changed` 各带 `revision`）：它只用于排序与丢弃迟到消息，不含身份、结果、时间戳或任何凭据。
- `localStorage` 里的数字只代表**已完成**的转换：锁内开始时只分配（不写），请求结束后先在锁内提交该值、更新本页水位，再广播 `changed`。开始前写一次相同的已完成值以确认存储可写；写失败则不执行 Cookie 请求。新打开或重载的页面因此不会把“已分配”当成“已应用”。
- 启动身份读取（`boot` 的 `/auth/me`）在同一把 `coda.cloud.cookie` 锁内执行，不分配 revision、不广播；若另一页正在改写 Cookie，先等它提交完成再读。读取到的身份与它对应的完成水位必须**在同一个锁回调内**成对取得：锁外再读水位可能已经属于下一次转换，会把新水位配给旧身份。锁外只应用这组 `{ 身份, 水位 }`，本页收尾时只有存在更新的 `pending` 才重载。主题等业务请求在锁外执行，避免被“账号正在切换”的保护拒绝。
- 其他标签页收到 `transition` 只设为只读（不递增 epoch、不清表单、不丢弃已成功返回的结果）；比本页已应用修订号更旧的 `transition`/`changed`/计时器一律忽略。收到更新的 `changed` 后整页重载，由真实 Cookie + `/auth/me` 恢复身份与主题。
- 45 秒失联计时器携带其 `transition` 的修订号，并走与真实 `changed` 相同的处理函数：若本页后来已完成更新修订号，旧计时器自然失效；若本页仍在等待锁或正在执行请求，则记录为待处理而不立即重载；只有确实存在更新的远端结果时才在本地结束后重载。
- 当前页的成功仍由本页 `accept`/`authenticated`/退出成功分支处理（2FA 的 challenge 留在当前页）。**进入锁回调后**失败（网络错误、超时、解析失败、其他页先改 Cookie）先把非敏感错误文本写入 `sessionStorage`，再整页重载；`boot` **读取但不删除**该提示，因此它能跨启动读取失败后必要的补偿重载继续显示，身份与主题加载完成后**仍保留**，主题读取失败以「主题读取失败：…」**追加**、恢复流程失败以「恢复失败：…」追加，三者互不覆盖。提示只在两种情况清除：用户点击错误框的「关闭提示」（同时清 `error` 与 `sessionStorage`），或主动登录成功。未拿到锁的等待超时只提示稍后再试。
- 普通 401 不改写共享 Cookie：`packages/identity/src/express.ts` 的 `authenticate` 失败路径只返回 401，不清除 session/flow Cookie；失效 Cookie 保留到过期、被登录覆盖或显式退出，期间持续 401。前端也不把公开入口的 401 当作会话失效，只有已认证业务请求的 401 才让当前页回登录页。显式 `POST /auth/logout` 仍清两个 Cookie。
- 服务端再用 `x-coda-user` 与 `session.userId` 比对做一致性条件：不一致返回 409（`x-coda-identity: mismatch`）且不执行任何写操作；写请求缺少该头同样 409；`GET /auth/me` 作为身份探测端点不受该头限制；退出额外核对本地会话 `userId`，旧页面退出不能删除新会话。该头不能用于登录或授权，Bearer 设备路径不读取它，公开路径不受影响。

### 17.5 终审修复轮记录

- 第一轮提交 `fix: 加固设备生命周期与网页会话切换`（基于 `34915da`）：设备授权清理只删无有效 `deviceSessions` 引用的过期记录，挑战容量只统计未过期 `pending`；网页 Cookie 写入串行化与跨标签页失效同步；退出覆盖完整转换并忽略期间的 401；预期身份一致性条件覆盖写请求与退出；发送注册验证码只清 Turnstile；登录页增加常驻站点列表刷新；三处 5xx 文档文案与计划中的 2FA 实测表述校正。
- 复审发现两处 Important 未关闭：普通 401 清共享 Cookie 会破坏另一标签页刚生成的 2FA 挑战（N1）；连续转换时新的 `changed` 被正在进行的身身份刷新早退吞掉，旧身份界面恢复（N2）。
- 第二轮提交 `fix: 消除跨标签身份探测竞态`：移除普通认证失败清除 Cookie 的副作用；跨页通知改为携带确定身份/明确状态，接收方直接应用、不再锁外探测，并合并连续转换的最终结果。
- 第三轮（scoped review 后）复核认为结果状态机本身不可靠：退出失败被无条件广播为已退出、并发转换会用 epoch 丢弃已成功的登录、时间戳去重不含本页。据此改为简化架构——通知只含 `transition`/`changed`，其他标签页在结束后整页重载并按真实 Cookie 恢复，当前页失败同样重载并由 `sessionStorage` 传递非敏感提示；身份与结果不再跨页传递。
- 第四轮（scoped review 后）修复三处恢复顺序缺陷：恢复提示在认证成功后被清空（N7）；本地排队期间收到旧 `changed` 会用补偿重载丢掉随后成功的 2FA challenge（N8）；45 秒计时器绕过本地转换保护（N9）。改为在 Web Lock 内分配单调修订号（只用于排序，不含身份），计时器复用同一 `changed` 处理路径，本地结束后只在确有更新结果时重载。
- 第五轮（scoped review 后）修复三处：修订号曾“分配即写”导致新页面把未完成转换当成已应用（N10），现在只写已完成水位，并让启动身份读取在同一把 Cookie 锁内等待在途转换；主题读取错误改为追加而非覆盖恢复提示（N7）；主动登录成功清除旧恢复提示、boot 保留本次提示（N11）。
- 第六轮（scoped review 后）修复 N12：启动身份读取的身份结果与其完成水位现在在同一个锁回调内成对取得并成对应用，锁外不再重读水位，本页收尾时只在存在更新 `pending` 时重载。此前锁释放后再读水位会把下一轮转换的水位配给旧身份，随后的 `changed` 被当作旧消息丢弃，页面永久停在旧状态。
- 第七轮（scoped review 后）修复 N13：`boot` 之前读取恢复提示时会同时从 `sessionStorage` 删除，而新增的“读取失败后按 pending 补偿重载”会再做一次整页重载，导致恢复原因只显示一瞬就丢失。现在改为 `readFailureNotice()` 只读不删，提示可跨必要的重载继续显示；`clearFailureNotice()` 只在用户点「关闭提示」或主动登录成功时调用，`recover()` 仍覆盖保存本次最新错误文本。
- 各轮均未改变路由路径或 HTTP 方法，未新增依赖、测试模块或临时脚本。

### 17.6 明确不属于本阶段

自建本地账号、管理员后台、默认注册目标策略、自建计费/充值/订单、跨端工程接手与资产回流、模型生成协议改造均未实施，不得据此宣称完成。
