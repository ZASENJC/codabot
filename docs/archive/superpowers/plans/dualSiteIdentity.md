# 双 NewAPI 站点身份与权益实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 在固定双 NewAPI 站点下完成登录、注册、2FA、会话刷新、桌面设备授权和权益展示，两个站点的用户与数据完全隔离。

**Architecture:** 工具 SaaS 使用固定双站点注册表，按 `siteId` 路由 NewAPI 身份服务。会话继续通过 `profile.issuer + subject` 隔离用户、工程、素材和任务；桌面设备授权和加密存储增加 `siteId` 维度。站点显示名和 Origin 使用占位配置，新项目不做历史数据迁移。

**Tech Stack:** Bun 1.3.14、TypeScript、Express 5、Zod、Vue 3、bun:sqlite、NewAPI 官方 API。

**Spec:** `docs/archive/dualSiteIdentityDesign.md`、`docs/newApiIntegration.md`。执行前必须阅读，NewAPI 官方资料来源以这两份文档列出的链接为准。

## Global Constraints

- 只支持 `siteA`、`siteB` 两个固定 NewAPI 站点，不允许客户端提交任意 Origin、用户 ID、角色或供应商配置。
- 站点显示名和 Origin 使用占位配置，实际部署与验收时替换；新项目从空数据开始，不读取、不迁移旧账号或工程数据。
- 两个站点的账号、套餐、额度、模型、工程、素材、任务和作品完全独立；不做账号合并、负载均衡或故障切换。
- 本阶段只做身份、设备授权与权益展示，不实现 OAuth、Passkey、支付、默认注册策略、本地账号系统或模型生成改造。
- 默认双重验证路径为官方 `POST /api/user/login/2fa`；现有 `/api/user/login/verify` 只作为站点级显式配置，不在一次登录中自动尝试两条路径。
- 会话同时只激活一个站点；切换站点结束当前工具会话并重新登录，不做免密切换或双活动会话。
- `issuer + subject` 是用户主键；同一邮箱在两个站点也必须生成两个 `userId`。
- 桌面设备授权、设备令牌和账号加密存储全部按 `siteId` 隔离；新项目不读取旧存储。
- 站点令牌只由工具服务端加密保管；不返回给浏览器或桌面页面，不写日志或 localStorage。
- 金额、额度和计价数量使用十进制字符串；`used_quota` 不得当作剩余额度，额度为 0 不得解释为套餐过期。
- 不新增依赖、测试模块、mock、fixture 或临时自检脚本。验证使用类型检查、标准构建、隔离真实 NewAPI、真实 HTTP 和浏览器。
- 每个任务只提交该任务文件，不推送远端；推送需要用户另行明确要求。

## Review Focus

- **跨站点身份与设备串用**：A 的会话、设备确认或设备令牌不能读取或批准 B 的资源，任务必须在 Task 1/2 验证。
- **同名账号与数据隔离**：同一用户名在两个站点必须生成不同 `userId`，项目、素材和 S3 前缀不得混用，任务在 Task 3 验证。
- **站点切换与在途结果**：切换后必须重新登录，旧页面和在途结果不能进入新站点，任务在 Task 2 验证。
- **官方与现有 2FA 路径**：只按站点配置使用 `/2fa` 或 `/verify`，不能自动回退或重复提交，任务在 Task 1 验证。
- **额度与权益误读**：`quota` 才是剩余额度，`used_quota` 不得替代；空模型列表和空额度不能解释成全部开放或无限额度，任务在 Task 3 验证。
- **新项目边界**：不读取旧桌面记录、旧工程或旧账号，不删除现有数据目录，任务在 Task 2/3 验证。

## File Structure

- Create `apps/lite/server/src/utils/cloud/sites.ts`：固定双站点注册与配置校验。
- Create `apps/lite/server/src/utils/cloud/identity.ts`：按 `siteId` 的身份服务路由、会话反查和权益路由。
- Create `apps/desktop/server/src/routes/cloud/sites/list.ts`：公开两个站点的标识和登录方式。
- Create `apps/desktop/server/src/routes/cloud/account/entitlement.ts`：返回当前会话所属站点的统一权益。
- Modify `packages/identity/src/types.ts`：增加 `SiteId` 与 `SiteEntitlement` 类型及可选权益能力。
- Modify `packages/identity/src/newApi.ts`：增加 NewAPI 用户资料、模型目录和权益映射。
- Modify `packages/identity/src/client.ts`：登录、注册、验证码和 options 支持 `siteId`。
- Modify `apps/lite/server/src/utils/cloud/index.ts`：替换单身份装配为双站点注册表。
- Modify `apps/lite/server/src/utils/cloud/device.ts`：设备授权与确认绑定 `siteId`。
- Modify `apps/desktop/server/src/utils/desktop/account.ts`：桌面账号操作和加密存储按 `siteId` 隔离。
- Modify `apps/desktop/server/src/routes/cloud/auth/{login,register,options,verify,sendCode}.ts`：接收并校验 `siteId`。
- Modify `apps/desktop/server/src/routes/desktop/account/{status,start,poll,me,logout}.ts`：接收并校验 `siteId`。
- Modify `apps/lite/web/src/authPanel.vue`：站点选择和按站点登录/注册。
- Modify `apps/lite/web/src/settingsPanel.vue`：套餐、额度、模型范围、管理和充值入口。
- Modify `apps/desktop/web/src/components/settings/panels/account.vue`：桌面站点选择和按站点设备授权。
- Modify `apps/desktop/server/src/cloudRouter.ts`：仅由 `bun run routes` 生成。
- Modify `README.md`、`AGENTS.md`、`docs/development.md`、`docs/cloudRuntime.md`、`docs/moduleBoundaries.md`、`docs/videoSaasArchitecture.md`、`docs/archive/dualSiteIdentityDesign.md`、`docs/newApiIntegration.md`、`packages/identity/readme.md`：同步实际行为与验证边界。

---

### Task 1: 双站点注册表与身份路由

**Files:**
- Create: `apps/lite/server/src/utils/cloud/sites.ts`
- Create: `apps/lite/server/src/utils/cloud/identity.ts`
- Create: `apps/desktop/server/src/routes/cloud/sites/list.ts`
- Create: `apps/desktop/server/src/routes/cloud/account/entitlement.ts`
- Modify: `packages/identity/src/types.ts`
- Modify: `packages/identity/src/newApi.ts`
- Modify: `apps/lite/server/src/utils/cloud/index.ts`
- Modify: `apps/lite/server/src/utils/cloud/device.ts`
- Modify: `apps/desktop/server/src/routes/cloud/auth/login.ts`
- Modify: `apps/desktop/server/src/routes/cloud/auth/register.ts`
- Modify: `apps/desktop/server/src/routes/cloud/auth/options.ts`
- Modify: `apps/desktop/server/src/routes/cloud/auth/verify.ts`
- Modify: `apps/desktop/server/src/routes/cloud/auth/sendCode.ts`
- Modify: `apps/desktop/server/src/cloudRouter.ts`

**Interfaces:**
- Consumes: 现有 `createIdentityService`、`createNewApiIdentityProvider`、`IdentitySession`、`CloudDatabase`、NewAPI 官方接口。
- Produces: `SiteId`、`SiteEntitlement`、`createCloudSites()`、`createCloudIdentity()`、`runtime.sites`、`runtime.identity`、设备授权中的 `siteId` 绑定。

- [x] **Step 1: 定义站点与权益类型**

在 `packages/identity/src/types.ts` 增加：

```ts
export type SiteId = "siteA" | "siteB";
export type SiteEntitlement = {
  status: "active" | "expired" | "disabled";
  plan: { code: string; name: string };
  modelIds: string[];
  quota: null | { unit: string; remaining: string; resetAt: number | null };
  manageUrl: string;
  rechargeUrl: string;
};
export type SiteEntitlementProvider = IdentityProvider & {
  entitlement?(credentials: IdentityCredentials): Promise<SiteEntitlement>;
};
```

`createIdentityService` 保持现有单站点实现，不为双站点重写会话核心。

- [x] **Step 2: 实现固定双站点注册表**

创建 `apps/lite/server/src/utils/cloud/sites.ts`：

```ts
import { createNewApiIdentityProvider } from "@coda/identity/newApi";
import type { SiteId } from "@coda/identity/types";

export function createCloudSites(env = process.env) {
  const configs = [
    { id: "siteA" as const, label: env.CODA_SITE_A_LABEL?.trim() || "站点 A（占位）", origin: env.CODA_SITE_A_ORIGIN ?? "" },
    { id: "siteB" as const, label: env.CODA_SITE_B_LABEL?.trim() || "站点 B（占位）", origin: env.CODA_SITE_B_ORIGIN ?? "" },
  ];
  if (configs.some(item => !item.origin) || configs[0].origin === configs[1].origin) throw new Error("两个站点 Origin 必须配置且不能相同");
  return configs.map(item => {
    const url = new URL(item.origin);
    if (url.origin !== item.origin || url.username || url.password || url.search || url.hash || url.pathname !== "/" ||
      (url.protocol !== "https:" && !(url.protocol === "http:" && ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname)))) {
      throw new Error("站点 Origin 必须是 HTTPS 根地址；本机验证允许 loopback HTTP");
    }
    const identityProvider = createNewApiIdentityProvider({ baseUrl: item.origin });
    if (identityProvider.issuer !== item.origin) throw new Error("站点 issuer 与 Origin 不一致");
    return { ...item, identityProvider };
  });
}
```

生产必须 HTTPS；占位标签可替换，非法或重复 Origin 必须阻止启动，不允许回退到 `CODA_ACCOUNT_ORIGIN`。

- [x] **Step 3: 实现身份路由 facade**

创建 `apps/lite/server/src/utils/cloud/identity.ts`，为每个站点各创建一个 `createIdentityService`，保留原服务用于 `profile`、刷新、登录和退出。facade 提供：

```ts
type CloudIdentity = {
  options(siteId: SiteId): ReturnType<IdentityProvider["options"]>;
  login(siteId: SiteId, input: IdentityLoginInput): ReturnType<ReturnType<typeof createIdentityService>["login"]>;
  register(siteId: SiteId, input: IdentityRegistrationInput): Promise<void>;
  sendRegistrationCode(siteId: SiteId, input: { email: string; turnstileToken?: string }): Promise<void>;
  verify(siteId: SiteId, token: string, input: { method: string; code: string }): ReturnType<ReturnType<typeof createIdentityService>["verify"]>;
  authenticate(token: string): Promise<IdentitySession>;
  authenticateStoredSession(id: string): Promise<IdentitySession>;
  logout(token: string): Promise<{ upstreamSignedOut: boolean }>;
  entitlement(session: IdentitySession): Promise<SiteEntitlement>;
};
```

规则：

- `siteId` 不存在返回 400。
- 登录、注册、options、verify 和权益只调用对应站点。
- `authenticate` 先读会话，再按 `profile.issuer` 找服务；不存在或 issuer 未配置返回 401，不逐个站点尝试。
- `authenticateStoredSession` 同样按会话 issuer 路由，不能因 `siteId` 变化跨站点刷新。
- `logout` 只注销会话所属站点。
- `entitlement` 只在 provider 实现 `entitlement` 时调用；未实现返回 501。

- [x] **Step 4: 补齐 NewAPI 权益适配**

在 `packages/identity/src/newApi.ts` 的返回对象中增加 `entitlement(credentials)`：

- `GET /api/user/self` 复用当前 `request` 与凭据。
- `GET /api/user/models` 读取当前登录用户的模型 ID 并去重保序；`/v1/models` 只接受 `sk-` 令牌，登录用户凭据会被拒绝，本阶段不使用该路径（执行时按此修正了原计划）。
- `status === 1` 映射 `active`，其他为 `disabled`；不从额度推断过期。
- `plan` 使用 `group`；`quota.remaining = String(quota)`，`unit = "quota"`，`resetAt = null`。
- `manageUrl = origin + "/console"`，`rechargeUrl = origin + "/console/topup"`。

`used_quota` 不参与剩余额度计算，原始字段不返回给客户端。

- [x] **Step 5: 替换 cloud 装配与设备授权**

在 `apps/lite/server/src/utils/cloud/index.ts`：

- 用 `createCloudSites()` 替换单一 `createNewApiIdentityProvider({ baseUrl: ... })`。
- 用 `createCloudIdentity(database.identityStore, sites)` 创建 facade，保留 `createIdentityHttp` 的 Cookie 与 Origin 行为。
- `runtime` 增加 `sites` 和 `entitlement: session => identity.entitlement(session)`。
- `createCloudDevice` 接收同一 facade，不再绑定单站点。

在 `apps/lite/server/src/utils/cloud/device.ts`：

- `start(siteId, challenge, name)` 在密封记录中保存 `siteId`。
- `info` 返回 `siteId`。
- `approve` 只允许 `session.profile.issuer` 与记录站点 Origin 相同。
- `poll(siteId, code, verifier)` 校验记录站点一致。
- `authenticate` 继续按设备会话关联的用户身份校验，不能跨站点复用令牌。

- [x] **Step 6: 更新身份路由与公开站点列表**

- `login/register/verify/sendCode/options` 增加 `siteId: z.enum(["siteA","siteB"])`，并传给 facade。
- `sites/list.ts` 返回两个站点的 `id`、`label` 及各自 `options()` 结果，不返回 Origin 或密钥。
- `account/entitlement.ts` 调用 `runtime.entitlement(u.cloud.session(req))`，未登录仍由现有中间件处理。
- 在 `apps/desktop/server` 执行 `bun run routes`，只让生成器修改 `cloudRouter.ts`。

- [x] **Step 7: 类型检查与真实身份链路验证**

Run:

```bash
cd apps/desktop/server && bun run routes
bun run --cwd packages/identity typecheck
bun run --cwd apps/desktop/server typecheck
```

随后使用两个隔离真实 NewAPI 实例验证：

1. `siteA`、`siteB` 分别完成注册、登录、刷新与退出；同名用户得到不同 `issuer + subject`。
2. 官方 `/2fa` 路径可完成验证；配置 `/verify` 时只走该路径，没有自动回退或重复提交。
3. A 的会话不能读取 B 的权益，未知 `siteId` 返回 400。
4. A 的设备请求不能用 B 的会话批准，B 的 `poll` 不能领取 A 的设备令牌。
5. `quota` 返回剩余额度，`used_quota` 不混入；模型列表为空时不显示可用模型。
6. 管理链接和充值链接分别指向对应站点的 `/console` 与 `/console/topup`。

- [x] **Step 8: 提交任务一**

```bash
git diff --check
git add packages/identity/src/types.ts packages/identity/src/newApi.ts apps/lite/server/src/utils/cloud/sites.ts apps/lite/server/src/utils/cloud/identity.ts apps/lite/server/src/utils/cloud/index.ts apps/lite/server/src/utils/cloud/device.ts apps/desktop/server/src/routes/cloud/sites apps/desktop/server/src/routes/cloud/account apps/desktop/server/src/routes/cloud/auth apps/desktop/server/src/cloudRouter.ts
git commit -m "feat: 支持双站点身份与权益接入"
```

---

### Task 2: 网页与桌面双站点登录

**Files:**
- Modify: `packages/identity/src/client.ts`
- Modify: `apps/lite/web/src/authPanel.vue`
- Modify: `apps/desktop/server/src/utils/desktop/account.ts`
- Modify: `apps/desktop/server/src/routes/desktop/account/status.ts`
- Modify: `apps/desktop/server/src/routes/desktop/account/start.ts`
- Modify: `apps/desktop/server/src/routes/desktop/account/poll.ts`
- Modify: `apps/desktop/server/src/routes/desktop/account/me.ts`
- Modify: `apps/desktop/server/src/routes/desktop/account/logout.ts`
- Modify: `apps/desktop/web/src/components/settings/panels/account.vue`

**Interfaces:**
- Consumes: Task 1 的 `SiteId`、身份 facade、设备授权站点绑定和 `options()`。
- Produces: 网页站点选择、按站点设备授权、按站点隔离的桌面账号记录。

- [x] **Step 1: 更新身份客户端的站点参数**

在 `packages/identity/src/client.ts`：

- `options(siteId)` 作为 query 传递。
- `login`、`verify`、`register`、`sendCode` 的请求体包含 `siteId`。
- `me()` 支持可选 `siteId` 查询参数用于桌面，`logout(siteId?)` 将其放入请求体。

示例：

```ts
options: (siteId: SiteId) => request(`options?${new URLSearchParams({ siteId })}`),
login: (siteId: SiteId, input: IdentityLoginInput) => request("login", { ...input, siteId }),
logout: (siteId?: SiteId) => request("logout", siteId ? { siteId } : {}),
```

- [x] **Step 2: 网页增加站点选择和切换**

在 `apps/lite/web/src/authPanel.vue`：

- 加载两个站点并默认 `siteA`，切换时调用对应 `identity.options(siteId)`。
- 登录、注册、验证码和 2FA 都携带当前 `siteId`。
- 切换站点时调用 `resetSession()`，清空 challenge、表单临时状态、错误与旧在途结果；密码和验证码必须清空。
- 用户已登录时需要先退出当前工具会话，再选择另一个站点，不显示免密切换。

- [x] **Step 3: 桌面账号存储与接口按站点隔离**

在 `apps/desktop/server/src/utils/desktop/account.ts`：

- `prepareStorage(site, siteId)` 的文件名和 AAD 改为 `${site}:${siteId}`，新项目不读取旧 `state<hash(site)>`。
- `status/start/poll/me/logout` 都接收 `siteId` 并传给对应存储与远端设备接口。
- `start`、`poll` 的远端请求体包含 `siteId`；设备确认页继续指向工具 SaaS 的 `/?device=<id>`。
- `me/logout` 只操作当前站点记录，不影响另一个站点。

在 `apps/desktop/server/src/routes/desktop/account/*.ts` 用 `z.enum(["siteA","siteB"])` 校验 `siteId`，查询或 body 按现有方法传递，不允许省略。

- [x] **Step 4: 桌面账号面板增加站点选择**

在 `apps/desktop/web/src/components/settings/panels/account.vue`：

- 加载站点列表并默认 `siteA`，未登录时允许选择站点。
- `status/start/poll/me/logout` 都带当前 `siteId`；`me` 以 query 传递，`logout` 以 body 传递。
- 切换站点时清除 `user`、`pending` 和旧计时器，重新读取状态，不把旧设备确认页或令牌带入新站点。
- 保留 `0600/0700`、超时、断网恢复、401 清理和原生外链行为，不增加旧存储迁移。

- [x] **Step 5: 类型检查与双端真实验证**

Run:

```bash
bun run --cwd packages/identity typecheck
bun run --cwd apps/desktop/server typecheck
bun run --cwd apps/lite/web typecheck
bun run --cwd apps/desktop/web typecheck
```

随后验证：

1. 网页在 A 注册/登录后，切到 B 必须重新登录；旧表单、challenge 和在途结果被清空。
2. 同一用户名在 A/B 显示不同用户和项目列表，切换后旧项目不可见。
3. 桌面分别完成 A/B 设备授权，A 不能批准 B；两个站点的加密状态文件不同。
4. 冷启动按站点恢复，断网保留凭据，明确 401 只清理当前站点。
5. 新项目不读取旧桌面账号文件或旧工程，现有数据目录不被删除。

- [x] **Step 6: 提交任务二**

```bash
git diff --check
git add packages/identity/src/client.ts apps/lite/web/src/authPanel.vue apps/desktop/server/src/utils/desktop/account.ts apps/desktop/server/src/routes/desktop/account apps/desktop/web/src/components/settings/panels/account.vue
git commit -m "feat: 支持网页与桌面双站点登录"
```

---

### Task 3: 权益展示、文档与真实双站验收

**Files:**
- Modify: `apps/lite/web/src/settingsPanel.vue`
- Modify: `README.md`
- Modify: `AGENTS.md`
- Modify: `docs/development.md`
- Modify: `docs/cloudRuntime.md`
- Modify: `docs/moduleBoundaries.md`
- Modify: `docs/videoSaasArchitecture.md`
- Modify: `docs/archive/dualSiteIdentityDesign.md`
- Modify: `docs/newApiIntegration.md`
- Modify: `packages/identity/readme.md`
- Modify: `docs/archive/superpowers/plans/dualSiteIdentity.md`

**Interfaces:**
- Consumes: Task 1 的 `GET /api/cloud/account/entitlement` 和 Task 2 的双端登录。
- Produces: 可交接的双站点配置、权益展示和验收记录。

- [x] **Step 1: 在账号设置中展示权益**

在 `apps/lite/web/src/settingsPanel.vue`：

- 读取 `account/entitlement`，展示 `status`、`plan`、`modelIds`、剩余额度、管理链接和充值链接。
- 模型数量按 `modelIds.length` 显示，额度显示 `remaining + unit`，`quota: null` 显示“站点未提供额度信息”，不得写成无限额度。
- 链接使用对应站点的 HTTPS 地址并安全打开；不添加支付、充值或钱包表单。
- 保留当前显示偏好与凭据编辑，不在本任务删除旧模型配置。

- [x] **Step 2: 同步实际运行与身份文档**

更新：

- `README.md`：双站点入口、配置和当前完成范围。
- `AGENTS.md`：固定双站点、按 `siteId` 隔离、禁止跨站点会话/设备/项目访问和新项目无迁移规则。
- `docs/development.md`：`CODA_SITE_A_*`、`CODA_SITE_B_*` 配置，dev=5174、build 按实际端口，两个 NewAPI 的真实验证要求。
- `docs/cloudRuntime.md`：双站点身份、设备授权、权益映射、额度、管理/充值链接和错误语义。
- `docs/moduleBoundaries.md`：双站点注册表与现有 local/cloud 边界。
- `docs/videoSaasArchitecture.md`：阶段调整后的双站点规则，不再写成单站点身份体系。
- `docs/archive/dualSiteIdentityDesign.md`：只记录本阶段实际完成与未验证范围，不把后续自建账号计费写成已完成。
- `docs/newApiIntegration.md`：保留官方与现有 2FA 路径差异、字段映射和官方链接。
- `packages/identity/readme.md`：双站点身份路由和可选 `entitlement` 能力。
- `docs/archive/superpowers/plans/dualSiteIdentity.md`：勾选实际完成步骤并记录提交与未验证项。

- [x] **Step 3: 运行全仓检查和真实双站闭环**

Run:

```bash
bun run typecheck
bun run build:server
git diff --check
```

使用两个隔离真实 NewAPI 实例和真实浏览器完成：

1. 两站分别注册、登录、刷新、退出；相同用户名仍产生不同用户与工程。
2. A 的会话不能读取 B 的项目、素材、任务或权益，跨站请求返回 403/404 且不泄露内容。
3. 切换站点必须重新登录，旧页面与在途结果不混入新站点。
4. 桌面分别授权与冷启动恢复；A 不能批准 B，B 的令牌不能访问 A。
5. 两站套餐、额度、模型范围和充值链接按真实接口展示，管理/充值页面 URL 正确。
6. 默认官方 `/2fa` 可用；显式 `/verify` 配置只在对应站点生效，不自动回退。
7. 新项目从空数据开始，不读取或删除旧数据目录。
8. 不触发真实付费模型调用，不改变既有 S3 行为，不实现 OAuth。

证据说明（保持勾选，逐项标明证据来源）：第 1、2、4–8 项在本轮 Task 3 用两个隔离真实 NewAPI + 真实浏览器/HTTP 实测通过；第 3 项的“切换必须重新登录、普通刷新不串站”本轮实测通过，“旧页面与在途结果不混入新站点”的证据来自 Task 2 fix round 的真实浏览器 + 延迟代理实测，且只覆盖**密码登录**的在途响应（被代数判断丢弃、旧 `finally` 不清新站点表单）；2FA 在途响应只做代码分支核对，未单独构造慢响应复测，本轮也没有重复构造业务请求的跨切换延迟场景。修复轮新增了多标签页共享 Cookie 的真实浏览器验证（详见 `docs/archive/dualSiteIdentityDesign.md` 17.4），复审修复轮进一步用真实双站验证了普通双标签页 2FA 与连续转换后的最终身份一致，但仍未做慢 2FA 专项复测。Step 1 的 `quota: null` 文案只有代码分支保证，未在真实页面观察到（上游始终返回 `quota`）。详细分级见 `docs/archive/dualSiteIdentityDesign.md` 17.3 与 `docs/cloudRuntime.md`「双站点身份、权益与设备验证范围」。

- [x] **Step 4: 提交任务三与阶段记录**

```bash
git diff --check
git add apps/lite/web/src/settingsPanel.vue README.md AGENTS.md docs/development.md docs/cloudRuntime.md docs/moduleBoundaries.md docs/videoSaasArchitecture.md docs/archive/dualSiteIdentityDesign.md docs/newApiIntegration.md packages/identity/readme.md docs/archive/superpowers/plans/dualSiteIdentity.md
git commit -m "docs: 完成双站点权益与运行说明"
```

向用户报告提交、构建结果、真实双 NewAPI 验证范围，以及真实 R2、付费生成、Windows/Intel 和 OAuth 尚未验证的事实。不要推送远端，等待用户审阅后再进入下一阶段。

---

## 执行记录

| 任务 | 提交 | 说明 |
| --- | --- | --- |
| Task 1 | `e6150ab` | `feat: 支持双站点身份与权益接入` |
| Task 1 修复 | `91174d4` | `fix: 绑定挑战站点并同步双站点配置文档` |
| Task 2 | `95d1f18` | `feat: 支持网页与桌面双站点登录` |
| Task 2 修复 | `d03dcc9` | `fix: 串行化站点切换并刷新桌面站点可用性` |
| Task 3 | 本计划所在提交 | `docs: 完成双站点权益与运行说明`；实际哈希见同级任务报告 |
| Task 3 修复 | 本计划所在提交 | `fix: 对齐双站权益验收与刷新状态`；实际哈希见同级任务报告 |
| 终审修复轮 | 本计划所在提交 | `fix: 加固设备生命周期与网页会话切换`；实际哈希见终端提交记录 |
| 复审修复轮 | 本计划所在提交 | `fix: 消除跨标签身份探测竞态`；实际哈希见终端提交记录 |
| 简化架构轮 | 本计划所在提交 | `fix: 统一共享会话的页面恢复`；实际哈希见终端提交记录 |
| 恢复顺序修复轮 | 本计划所在提交 | `fix: 保持跨页挑战与恢复顺序`；实际哈希见终端提交记录 |
| 协调轮 | 本计划所在提交 | `fix: 协调启动身份与转换完成水位`；实际哈希见终端提交记录 |

真实页面/HTTP 实测通过（两个隔离真实 NewAPI、真实 HTTP、真实浏览器、macOS ARM 开发客户端）：同名账号两站不同 `userId` 与工程、跨站 404/403/401、网页换站先退出再登录且普通刷新不串站、按站点设备授权与冷启动恢复、两站权益字段与管理/充值链接、模型为空显示无可用模型、默认 `/2fa` 与显式 `/verify` 不互相回退、单站故障只让该站 `available: false`、偏好读取失败时刷新锁仍等权益请求结束（浏览器内一次性 fetch 拦截制造 4 秒延迟，连点 3 次只有 1 次权益请求）、全仓 `typecheck` 与 `build:server` 通过。

终审修复轮另实测通过（隔离数据目录 + 真实浏览器/HTTP）：已确认设备的授权记录超过挑战期限后，另一站真实 `device/start` 不清除它，原设备 `me`/`projects` 仍 200；设备会话到期后 401，且下一次 `start` 才清理授权记录（容量 SQL 只统计未过期 `pending` 由复审确认，未做 1000 个有效 pending 的规模压测）；`docker pause` 制造慢退出期间不出现登录页，退出完成后登录 B 成功并提示未确认上游撤销（该轮是顺序验证，未在同一时序观测 B 登录后 A 的迟到退出响应）；同一浏览器上下文两个标签页换站后旧标签页同步失效，旧页面写请求被 409 拒绝且未在 B 产生项目；登录页手动刷新站点列表可在站点恢复后重新选择；发送注册验证码失败后密码保留。

复审修复轮另实测通过（隔离数据目录 + 真实浏览器/HTTP，隔离库为该站用户手工写入 TOTP secret，真实挑战与校验仍由 NewAPI 完成）：普通 401 不再下发清 Cookie，持有真实 flow Cookie 的 401 之后仍可完成验证；两个未登录标签页下，页 1 拿到 2FA challenge 后可用真实 TOTP 完成登录；错误密码登录与注册不影响其他标签页既有会话；写入的预期身份校验仍返回 409/201。**更正**：该轮记录的事件类型（`unchanged`/`identity(B)`）与当时代码不符，且未覆盖两页同时提交与晚到旧通知，相关表述已撤回。

简化架构轮（第三轮）另实测通过（隔离数据目录 + 两个真实 NewAPI，另起 5193 端口）：退出请求无响应（停止 SaaS）后，发起页与其他标签页都按真实 Cookie 整页重载恢复，未伪造退出成功；正确登录响应已返回但延迟交付期间收到同上下文 `transition`，成功结果未被丢弃，最终按真实 Cookie 显示该用户（旧构建同场景停在登录页）；普通双标签页 2FA 仍可完成且另一页重载后身份一致；错误预期身份写 409、正常写 201、跨站素材/任务 404；普通 401 与密码错误均无清 Cookie，显式退出仍清；保存主题后重载按当前用户加载。

恢复顺序修复轮（第四轮）另实测通过（隔离数据目录 + 控制方提供的两个真实 NewAPI `3121/3122`，自起 5195 端口）：前一页持锁且响应延迟交付、后一页在其锁内提交 2FA 账号并排队；旧构建下后一页被补偿重载丢失 challenge（库中遗留 1 条未使用 `loginFlows`），修复后保留 challenge 并用真实 TOTP 完成登录，两页最终一致；写入恢复提示后整页重载，身份有效时提示仍显示；普通双页 2FA、409/201/404、普通 401 无清 Cookie、显式退出清 Cookie 回归通过。修订号仅用于排序、不含身份。该轮的 N9 计时器验证未经过 `runCookieChange()` 且消息不含合法 revision，不能证明计时器进入了统一处理路径，已在后续更正。

协调轮（第五轮，同一隔离环境，自起 5198 端口）：`51fb38c` 中登录请求进行期间 `localStorage` 已写入 `revision=1` 而 Cookie 尚未改变，新页仍停在登录页（N10 RED）；修复后另一页真实持锁 6 秒期间本页身份读取被阻塞 6002 ms 才返回，慢登录在途时新页等到锁释放并按真实 Cookie 显示正确用户；恢复提示在身份有效时保留、主动登录成功后清除。

仅代码分支确认（无专项实测）：`quota: null` 的「站点未提供额度信息」文案（NewAPI 的 `/api/user/self` 始终返回 `quota`，无法在不改上游的前提下构造该响应）；慢 2FA 响应跨切换；失联计时器经包装入口进入统一处理路径的完整分支；恢复提示与主题错误并存的组合；1000 个未过期 `pending` 触发 429 的容量上限；两页真正同一毫秒提交的极端窗口。

未验证：Windows/Intel、正式安装包签名与公证、真实 Cloudflare R2/AWS、真实 Turnstile、OAuth/Passkey、真实付费模型调用，以及 2FA 慢响应竞态的专项复测。

不在本阶段范围且未实施：自建本地账号、管理员与默认注册策略、自建计费/充值/订单、跨端工程接手与资产回流、模型生成协议改造。
