# CODA-CLOUD-SSO 整改实施规范

状态：已基本落地（编写于 2026-10-31，2026-11-05 对照当前代码静态核对）。41 个条目中 34 项已落地、7 项部分落地、无未落地项；核对只读源码，未运行功能验证。部分落地的条目：

- W1.1、W2.4：共享计数器满额且所有键都达到阈值时限制新键，没有按本文要求淘汰最旧键。
- W1.8：网关拆为 `apps/gateway` 后，其 `src/index.ts` 只启动对账定时器，未接入清除定时器、`gateway.stop()` 与关闭限流器的退出流程。
- W3.2：`dispatchUpstream` 对未发出的错误会切换渠道，但没有保留本文要求的 HTTP 401/403/429 切换。
- W3.5、W3.6：未知用量人工处置的范围包含部分异步及含 `sealedTask` 的记录；重复相同处置返回 `alreadyApplied` 而不是 409。
- W3.8：`asyncMedia` 缺少 `no_charge` 证据时统一映射为 502，4xx 不再必然释放预扣。

以下是原始规范，未随实现更新，行号与路径可能已偏移（网关已拆出 SSO）。原状态：待实施（2026-10-31）。本文依据对 `apps/sso/server`、`apps/sso/web`、`docs/cloudSso.md` 及相关 `packages/identity`、`apps/desktop/server` 代码的架构审查结论编写，是可逐条执行的工程规范。实施方按本文顺序修改代码，不需要自行做设计决定；本文与 `docs/cloudSso.md` 冲突时，以本文“文档同步”一节给出的修订后文本为准，并在实施时同步修订 `docs/cloudSso.md`。

行号锚点以提交 `7d02d54` 为准。行号偏移时按函数名或引用的原代码片段定位，不按行号硬改。

---

## 0. 全局约束（所有条目都必须遵守）

### 0.1 仓库硬性规则（`AGENTS.md`）

1. 不新增任何测试或自检文件（`.test.ts`、`.spec.ts`、`check*.ts` 等，按用途判断），不新增测试依赖、测试脚本或 CI 入口；不在源码或注释中嵌入断言。
2. 新建文件与文件夹一律小驼峰：本次只允许新建 `apps/sso/server/src/utils/sso/rateLimit.ts` 与 `apps/sso/server/src/migrations/m015SsoIndexes.sql` 两个文件。
3. 代码风格：双引号、分号、两空格缩进；自有变量、函数、常量一律小驼峰（常量不用全大写）；Node 内置模块用 `node:` 前缀；纯类型引用用 `import type`。
4. `routes/**` 一个文件只注册一个接口；本次不新增、不移动路由文件；不手改 `apps/sso/server/src/router.ts`。
5. 不引入新依赖、ORM、第三方 OIDC 库或 UI 组件库；数据库只用 Bun `SQL`；加密与哈希只用 `node:crypto` 与 `Bun.password`。
6. 有意的简化用 `ACT:` 注释标出上限与升级方式；不添加需求以外的占位文案、示例数据或额外功能。
7. 前端（`apps/sso/web`）只用 Vue 3 与原生语义元素；`.vue` 顺序为 `<template>` → `<script>` → `<style>`；样式只用 `--ui*` token，不写裸色值、圆角或阴影；危险操作不实心且带图标；对话框焦点锁定、`Esc` 关闭、`<= 760px` 转底部弹层；提交中 `aria-busy="true"`。
8. 回答与注释使用中文。

### 0.2 OIDC 与账务不变量（`docs/cloudSso.md`，任何条目都不得破坏）

1. JWT 验签只接受 `alg="ES256"` 且 `kid` 命中有效 JWKS；`iss`、`typ`、`aud`、`exp`、`nbf`、`iat` 逐项校验，`azp`、`scope`、`tenant`、`sid` 由实时查库校验。
2. 授权码与刷新令牌的核销、轮换、重用撤销必须在单个 PostgreSQL 事务内完成；检测到重用时先提交撤销再返回 `400 invalid_grant`（以 `{ ok: false }` 返回值提交事务，不在事务内抛错）。
3. `/v1` 网关每个请求实时查库校验 `sid`、用户状态与模型权益并预扣积分；不用缓存放行计费请求。只有公钥 JWKS、`KeyObject` 和签名私钥这类签名材料允许进程内短缓存（见 W4.6）。
4. 余额变更与只追加账本必须在同一事务内、在钱包行锁下完成；`ledger` 不更新、不删除；不允许负余额；`pointLots` 与钱包余额由账本触发器保持一致，不在应用层直接改 `pointLots`。
5. 加锁顺序固定为：OIDC 客户端行 → 用户行 → `sessions` → `oidcAuthCodes` → `oidcRefreshTokens`；计费为：用户行 → 钱包行 → `holds` → `usage`。新增代码不得改变或反转这个顺序。
6. 三租户隔离：所有查询按 `userId`（SSO 内部 UUID）与 `tenant` 约束，不跨租户合并或共享。
7. 5xx 对外文案统一为「服务暂时不可用，请稍后再试」；日志不得出现密码、验证码、令牌、上游凭据、渠道 Key、商户密钥或支付签名。

### 0.3 执行方式与验证规则

- 执行顺序：阶段 0 → W1 → W2 → W3 → W4 → W5 → 第 8 节最终验收。每个工作流内按条目编号顺序执行。
- 按 `AGENTS.md`“按用户指定的阶段推进，完成并验证后停下”执行：用户只授权部分工作流时，完成该部分及其验证后停下；用户授权全部时连续执行。
- 每个工作流末尾的“验证”必须执行。同一验证流程只尝试一次；遇到权限或环境阻碍时跳过该流程，在结果中写明未验证的内容和原因，不换路绕行。类型检查或构建通过不等于功能验证通过。
- 手动 HTTP 验证只在隔离环境进行：临时 PostgreSQL 16 容器 + 本机 `apps/sso/server`（`NODE_ENV` 不为 `production`，`CODA_SSO_ORIGIN=http://127.0.0.1:<端口>`，使用临时数据目录），验证后删除临时容器。不得连接或修改生产 SSO、生产数据库或桶内数据。

通用验证命令（各工作流按需执行，下文只写增量）：

```bash
bun run --cwd apps/sso/server routes
bun run --cwd apps/sso/server typecheck
bun run build:cloudSso
```

执行 `routes` 后 `git diff --stat apps/sso/server/src/router.ts` 必须为空（本次不改路由表）。

---

## 1. 阶段 0：公共前置

### P0.1 把 `formatSafeErrorSummary` 移到 `lib/`

- 文件：`apps/sso/server/src/app.ts:11-17`、`apps/sso/server/src/lib/responseFormat.ts`
- 改动：
  1. 把 `app.ts` 中 `function formatSafeErrorSummary(cause: unknown)` 原样剪切到 `lib/responseFormat.ts` 末尾，改为 `export function formatSafeErrorSummary(cause: unknown): Record<string, string | number>`。
  2. `app.ts` 导入改为 `import { errorFromCause, formatSafeErrorSummary } from "@/lib/responseFormat";`。
- 不变量：函数体逐字不变（只输出 `name`、`status`、`code` 三个经正则过滤的字段）。
- 用途：W1.8、W3.2、W3.9、W5.2 的日志统一使用它。

### P0.2 共享 `readJwtKid`

- 文件：`packages/identity/src/oidc.ts`，放在 `function unauthorized(...)`（约 106 行）之后。
- 新增代码：

```ts
export function readJwtKid(token: string): string | null {
  if (typeof token !== "string" || token.length > 16384) return null;
  const header = token.split(".", 1)[0];
  if (!header || !/^[A-Za-z0-9_-]+$/.test(header)) return null;
  try {
    const parsed = JSON.parse(Buffer.from(header, "base64url").toString("utf8")) as { kid?: unknown };
    return typeof parsed.kid === "string" && parsed.kid.length > 0 && parsed.kid.length <= 128 ? parsed.kid : null;
  } catch {
    return null;
  }
}
```

- 不变量：只读取 kid，不参与验签判定；验签仍只由 `verifyEs256Jwt` 完成。
- 用途：W4.6（SSO JWKS 缓存）、W5.3（BFF 冷却）。

### P0.3 数据库按用途派生的 HMAC

- 文件：`apps/sso/server/src/utils/sso/database.ts`
- 改动：
  1. 第 2 行导入改为 `import { createCipheriv, createDecipheriv, createHmac, hkdfSync, randomBytes, randomUUID } from "node:crypto";`。
  2. 在 `function unseal<T>(...)`（约 127-129 行）之后新增：

```ts
type KeyedHashPurpose = "recoveryCode" | "emailCode";
const keyedHashKeys = new Map<KeyedHashPurpose, Buffer>();

function keyedHash(purpose: KeyedHashPurpose, value: string): string {
  let key = keyedHashKeys.get(purpose);
  if (!key) {
    key = Buffer.from(hkdfSync("sha256", dataKey, Buffer.alloc(0), `codaSso:keyedHash:${purpose}`, 32));
    keyedHashKeys.set(purpose, key);
  }
  return createHmac("sha256", key).update(value, "utf8").digest("hex");
}
```

  3. 在返回对象（约 505-515 行）中加入 `keyedHash`。
- 不变量：派生密钥只来自已存在的 `dataKey`，不新增环境变量，不把派生密钥写库或打日志。
- 用途：W2.6。

### 阶段 0 验证

```bash
bun run --cwd packages/identity typecheck
bun run --cwd apps/sso/server typecheck
```

---

## 2. W1：限流、中间件顺序与 DoS 防护

### W1.1 新建 `apps/sso/server/src/utils/sso/rateLimit.ts`

完整文件内容：

```ts
import { isIP } from "node:net";

export type WindowCounter = ReturnType<typeof createWindowCounter>;

// ACT: 进程内固定窗口计数，满额时淘汰最早写入的键而不是拒绝新键；多实例部署时改为 PostgreSQL 或共享缓存。
export function createWindowCounter({ windowMs, maxEntries }: { windowMs: number; maxEntries: number }) {
  const entries = new Map<string, { count: number; resetAt: number }>();

  function live(key: string, now: number) {
    const entry = entries.get(key);
    if (entry && entry.resetAt <= now) {
      entries.delete(key);
      return undefined;
    }
    return entry;
  }

  function count(key: string): number {
    return live(key, Date.now())?.count ?? 0;
  }

  function add(key: string): { count: number; resetAt: number } {
    const now = Date.now();
    let entry = live(key, now);
    if (!entry) {
      if (entries.size >= maxEntries) {
        const oldest = entries.keys().next().value;
        if (oldest !== undefined) entries.delete(oldest);
      }
      entry = { count: 0, resetAt: now + windowMs };
      entries.set(key, entry);
    }
    entry.count += 1;
    return entry;
  }

  function hit(key: string, max: number) {
    const entry = add(key);
    if (entry.count > max) throw rateLimited(entry.resetAt);
  }

  function assertBelow(key: string, max: number) {
    const entry = live(key, Date.now());
    if (entry && entry.count >= max) throw rateLimited(entry.resetAt);
  }

  function remove(key: string) {
    entries.delete(key);
  }

  // 同一计数器所有条目窗口相同且按创建顺序插入，resetAt 单调递增，遇到首个未过期条目即可停止。
  function sweep() {
    const now = Date.now();
    for (const [key, entry] of entries) {
      if (entry.resetAt > now) break;
      entries.delete(key);
    }
  }

  const timer = setInterval(sweep, Math.min(windowMs, 60_000));
  timer.unref();

  return { count, add, hit, assertBelow, remove, close: () => clearInterval(timer) };
}

function rateLimited(resetAt: number) {
  return Object.assign(new Error("请求过于频繁，请稍后再试"), {
    status: 429,
    code: "rate_limited",
    retryAfterSeconds: Math.max(1, Math.ceil((resetAt - Date.now()) / 1000)),
  });
}

// IPv4 原样返回；IPv4 映射地址还原为 IPv4；IPv6 按 /64 聚合，防止单主机轮换地址绕过限流。
export function normalizeClientIp(raw: string | undefined): string {
  const ip = (raw ?? "").trim().replace(/%.*$/, "");
  if (!ip) return "unknown";
  const mapped = /^::ffff:(\d{1,3}(?:\.\d{1,3}){3})$/i.exec(ip);
  if (mapped) return mapped[1]!;
  if (isIP(ip) !== 6) return ip;
  return `${expandIpv6(ip).slice(0, 4).map(part => parseInt(part, 16).toString(16)).join(":")}::/64`;
}

function expandIpv6(ip: string): string[] {
  let text = ip.toLowerCase();
  const dotted = /(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(text);
  if (dotted) {
    const [a, b, c, d] = dotted.slice(1).map(Number) as [number, number, number, number];
    text = `${text.slice(0, dotted.index)}${((a << 8) | b).toString(16)}:${((c << 8) | d).toString(16)}`;
  }
  const [head = "", tail] = text.split("::");
  const headParts = head ? head.split(":") : [];
  if (tail === undefined) return headParts;
  const tailParts = tail ? tail.split(":") : [];
  return [...headParts, ...new Array<string>(8 - headParts.length - tailParts.length).fill("0"), ...tailParts];
}
```

- 不变量：只在 `utils/sso/` 内部使用（按现有模块方式 `import { ... } from "@/utils/sso/rateLimit"`），不加入 `utils.ts` 导出；不依赖 `X-Forwarded-*` 头，只处理 Express 按 `CODA_SSO_TRUSTED_PROXIES` 解析出的 `req.ip`。

### W1.2 在 `utils/sso/index.ts` 中创建分桶计数器与配额表

- 文件：`apps/sso/server/src/utils/sso/index.ts`
- 删除：第 60-83 行的 `limits` Map、`checkRateLimit`、旧 `checkAccountRateLimit`；第 211 行 runtime 中的 `checkRateLimit`（全仓只有本文件使用，实施前用 `grep -rn "checkRateLimit" apps/sso/server/src` 复核）。
- 新增导入：`import { createWindowCounter, normalizeClientIp } from "@/utils/sso/rateLimit";`、`import type { OidcClientRecord } from "@/utils/sso/oidc";`、`import { formatSafeErrorSummary } from "@/lib/responseFormat";`。
- 在 `try {` 之后（第 25 行后、`createSsoMailer` 之前）新增，必须先于 `createSsoGateway` 定义：

```ts
const rateQuotas = {
  publicIpPerPath: 15,
  accountPerPath: 10,
  totpPerPath: 10,
  payNotifyPerIp: 300,
  userWrite: 60,
  payCreate: 10,
  oidcPublicPerPath: 60,
  oidcBasicPerPath: 1200,
  oidcClientToken: 1200,
  oidcClientRevoke: 1200,
  oidcClientIntrospect: 6000,
  gatewayFloodPerIp: 3000,
  gatewayAuthFailurePerIp: 600,
  gatewayPerUser: 300,
} as const;

const limiters = {
  publicIp: createWindowCounter({ windowMs: 60_000, maxEntries: 20_000 }),
  account: createWindowCounter({ windowMs: 60_000, maxEntries: 20_000 }),
  totp: createWindowCounter({ windowMs: 60_000, maxEntries: 10_000 }),
  payNotify: createWindowCounter({ windowMs: 60_000, maxEntries: 2_000 }),
  userWrite: createWindowCounter({ windowMs: 60_000, maxEntries: 20_000 }),
  oidcIp: createWindowCounter({ windowMs: 60_000, maxEntries: 20_000 }),
  oidcClient: createWindowCounter({ windowMs: 60_000, maxEntries: 1_000 }),
  gatewayIp: createWindowCounter({ windowMs: 60_000, maxEntries: 20_000 }),
  gatewayAuthFailure: createWindowCounter({ windowMs: 60_000, maxEntries: 20_000 }),
  gatewayUser: createWindowCounter({ windowMs: 60_000, maxEntries: 20_000 }),
};
```

配额语义（每分钟）：

| 计数器 | 键 | 上限 | 位置 |
| --- | --- | --- | --- |
| `publicIp` | `${ip}:${path}` | 15 | 公开 SSO 路径（除 `/status`、支付通知） |
| `account` | `${path}:${账号键}` | 10 | 公开 POST 路径 |
| `totp` | `ip:${ip}:${path}` / `user:${userId}:${path}` | 10 | `/account/totp/*` |
| `payNotify` | `${ip}` | 300 | `GET/POST /pay/ezpay/notify` |
| `userWrite` | `${userId}` / `pay:${userId}` | 60 / 10 | 已认证非 GET 请求 / `POST /pay/create` |
| `oidcIp` | `${ip}:${path}` / `basic:${ip}:${path}` | 60 / 1200 | `/oidc/token`、`/revoke`、`/introspect`，按是否带 Basic 头区分 |
| `oidcClient` | `${clientId}:${path}` | 1200 / 1200 / 6000 | 认证成功后的机密客户端：token / revoke / introspect |
| `gatewayIp` | `${ip}` | 3000 | `/v1` 防洪 |
| `gatewayAuthFailure` | `${ip}` | 600 | `/v1` 鉴权失败计数（未通过鉴权的请求不会解析请求体，此桶只限制验签开销，取较宽上限，避免 NAT 出口或工作台 BFF 因令牌集中过期被整体拒绝） |
| `gatewayUser` | `${sub}` | 300 | `/v1` 鉴权成功后按用户 |

所有 `ip` 一律经过 `normalizeClientIp(req.ip)`。

### W1.3 重写 `ssoMiddleware`（`utils/sso/index.ts:85-142`）

替换为以下逻辑（保留 `runWithClientIp` 传入原始 `req.ip`，供 Turnstile `remoteip` 使用）：

```ts
const cookieOnlyPrefixes = ["/admin/", "/account/totp/"];

function checkAccountRateLimit(req: Request) {
  const body = (req.body ?? {}) as Record<string, unknown>;
  const username = typeof body.username === "string" ? body.username.trim().toLowerCase().slice(0, 256) : undefined;
  const email = typeof body.email === "string" ? body.email.trim().toLowerCase().slice(0, 256) : undefined;
  const accountKey = username || email || http.tryReadToken(req, true);
  if (accountKey) limiters.account.hit(`${req.path}:${accountKey}`, rateQuotas.accountPerPath);
}

const ssoMiddleware: RequestHandler = (req, res, next) => {
  runWithClientIp(req.ip || "unknown", () => {
    try {
      http.assertHost(req);
      res.set({ "Cache-Control": "no-store", Pragma: "no-cache", "X-Content-Type-Options": "nosniff" });
      const ip = normalizeClientIp(req.ip);
      const key = `${req.method} ${req.path}`;
      if (req.path === "/pay/ezpay/notify") {
        limiters.payNotify.hit(ip, rateQuotas.payNotifyPerIp);
        next();
        return;
      }
      const isPublic = publicSsoPaths.has(key);
      const isWrite = !["GET", "HEAD", "OPTIONS"].includes(req.method);
      if (isWrite) http.assertOrigin(req);
      if (isPublic && req.path !== "/status") {
        limiters.publicIp.hit(`${ip}:${req.path}`, rateQuotas.publicIpPerPath);
        if (req.method === "POST") checkAccountRateLimit(req);
      }
      if (req.path.startsWith("/account/totp/")) limiters.totp.hit(`ip:${ip}:${req.path}`, rateQuotas.totpPerPath);
      if (isPublic || key === "POST /auth/logout") {
        next();
        return;
      }
      const finishAuth = (authenticated: SsoAuthenticatedSession) => {
        if (req.path.startsWith("/account/totp/")) limiters.totp.hit(`user:${authenticated.userId}:${req.path}`, rateQuotas.totpPerPath);
        if (isWrite) limiters.userWrite.hit(authenticated.userId, rateQuotas.userWrite);
        if (key === "POST /pay/create") limiters.userWrite.hit(`pay:${authenticated.userId}`, rateQuotas.payCreate);
        res.locals.identity = authenticated;
        next();
      };
      const authHeader = req.get("authorization");
      if (authHeader?.startsWith("Bearer ")) {
        if (cookieOnlyPrefixes.some(prefix => req.path.startsWith(prefix))) {
          throw Object.assign(new Error("该操作仅允许在 SSO 页面登录会话中执行"), { status: 403, code: "cookie_session_required" });
        }
        const token = authHeader.slice("Bearer ".length).trim();
        void oidc.verifyAccessToken(token, "codaWorkbench", { requireScope: "coda.workbench", liveCheck: true }).then(async claims => {
          if (!["codaWorkbench", "codaDesktop"].includes(claims.azp)) throw Object.assign(new Error("客户端权限无效"), { status: 403 });
          finishAuth(await identity.authenticateAccessSession(claims));
        }).catch(next);
        return;
      }
      http.authenticate(req, res, (err?: unknown) => {
        if (err) {
          next(err);
          return;
        }
        try {
          finishAuth(res.locals.identity as SsoAuthenticatedSession);
        } catch (limitErr) {
          next(limitErr);
        }
      });
    } catch (error) {
      next(error);
    }
  });
};
```

- 行为变化：
  1. 支付通知只进 `payNotify` 桶（300/分钟/IP），不再与公开路径共用 15 次配额；支付通知仍不做 Origin 校验。
  2. 路径比较统一规范化为小写（`req.path.toLowerCase()`）；`/admin/*`、`/account/totp/*` 携带任何非空 `Authorization` 头（含大小写变体 `Bearer`/`bearer`）一律返回 `403 cookie_session_required`（对应审查发现 7），绝不回退到 Cookie。其余接口携带非 `Bearer` 格式的 `Authorization` 头直接返回 401，不回退到 Cookie。
  3. `/auth/login` 不在密码校验前触发 `checkAccountRateLimit` 账号硬限流（由 `codaProvider.login` 内部按 Turnstile + 渐进延迟处理，避免他人用错误密码触发 429 锁号）。
  4. 已认证写请求按用户限流。
- 不变量：Host 与 Origin 校验顺序和语义不变；公开路径集合 `publicSsoPaths` 不变；普通 401 不清除 Cookie。

### W1.4 OIDC 端点限流：按 IP 预检 + 按已认证机密客户端

1. `oidcMiddleware`（`utils/sso/index.ts:156-158`）替换限流段：

```ts
if (req.path === "/token" || req.path === "/revoke" || req.path === "/introspect") {
  const ip = normalizeClientIp(req.ip);
  if (req.get("authorization")?.startsWith("Basic ")) limiters.oidcIp.hit(`basic:${ip}:${req.path}`, rateQuotas.oidcBasicPerPath);
  else limiters.oidcIp.hit(`${ip}:${req.path}`, rateQuotas.oidcPublicPerPath);
}
```

2. 在 runtime 中新增并导出：

```ts
function limitOidcClient(client: OidcClientRecord, path: "/token" | "/revoke" | "/introspect") {
  // 公开客户端（codaDesktop）由全部用户共用，只按 IP 限流，不按客户端计数。
  if (client.clientType !== "confidential") return;
  const max = path === "/introspect" ? rateQuotas.oidcClientIntrospect : path === "/token" ? rateQuotas.oidcClientToken : rateQuotas.oidcClientRevoke;
  limiters.oidcClient.hit(`${client.clientId}:${path}`, max);
}
```

3. 路由调用（只改这三个文件，不新增路由）：
   - `routes/oidc/token.ts`：`const { oidc } = u.sso.runtime(req);` 改为 `const runtime = u.sso.runtime(req); const { oidc } = runtime;`；在 `const client = await oidc.authenticateClient(...)` 之后加 `runtime.limitOidcClient(client, "/token");`。
   - `routes/oidc/revoke.ts`：同上，参数 `"/revoke"`。
   - `routes/oidc/introspect.ts`：同上，参数 `"/introspect"`。
4. `app.ts` 的 OIDC 错误分支（非 `OidcError`、status < 500 处）把 `error` 字段改为 `status === 401 ? "invalid_token" : status === 429 ? "temporarily_unavailable" : "invalid_request"`。

- 不变量：客户端认证（`authenticateClient`）仍在任何令牌处理之前完成；限流不改变 OAuth 错误格式（`error`、`error_description`）。

### W1.5 `/v1`：先鉴权与限流，再解析 40MB 请求体

1. `app.ts:81` 改为：

```ts
app.use("/v1", runtime.gatewayMiddleware, express.json({ limit: "40mb" }));
```

2. `createSsoGateway` 新增依赖参数 `rateLimit`（`gateway.ts:621-635` 的参数与类型）：

```ts
rateLimit: {
  beforeAuth(ip: string): void;
  authFailed(ip: string): void;
  authenticated(sub: string): void;
};
```

   `utils/sso/index.ts:39` 改为：

```ts
const gateway = createSsoGateway({
  database, sites, identity, oidc, billing, env,
  rateLimit: {
    beforeAuth: ip => limiters.gatewayAuthFailure.assertBelow(ip, rateQuotas.gatewayAuthFailurePerIp),
    authFailed: ip => { limiters.gatewayAuthFailure.add(ip); },
    authenticated: sub => limiters.gatewayUser.hit(sub, rateQuotas.gatewayPerUser),
  },
});
```

3. `gateway.ts:642-652` 的 `authenticateRequest` 改为带请求级记忆的版本（`normalizeClientIp` 从 `@/utils/sso/rateLimit` 导入）：

```ts
async function authenticateRequest(req: Request): Promise<OidcAccessTokenClaims> {
  const known = req.res?.locals.gatewayClaims as OidcAccessTokenClaims | undefined;
  if (known) return known;
  const ip = normalizeClientIp(req.ip);
  rateLimit.beforeAuth(ip);
  const match = /^Bearer\s+(.+)$/i.exec(req.get("authorization") ?? "");
  if (!match?.[1]) {
    rateLimit.authFailed(ip);
    throw Object.assign(new Error("缺少 Bearer 访问令牌"), { status: 401, code: "invalid_api_key" });
  }
  let claims: OidcAccessTokenClaims;
  try {
    claims = await oidc.verifyAccessToken(match[1].trim(), "codaGateway", { requireScope: "coda.gateway", liveCheck: true });
  } catch (error) {
    const status = (error as { status?: number })?.status;
    if (status === 401 || status === 403) rateLimit.authFailed(ip);
    throw error;
  }
  rateLimit.authenticated(claims.sub);
  if (req.res) req.res.locals.gatewayClaims = claims;
  return claims;
}
```

4. `gatewayMiddleware`（`utils/sso/index.ts:165-180`）改为：

```ts
const gatewayMiddleware: RequestHandler = (req, res, next) => {
  try {
    http.assertHost(req);
    res.set({ "Cache-Control": "no-store", Pragma: "no-cache", "X-Content-Type-Options": "nosniff" });
    const originHeader = req.get("origin");
    if (originHeader !== undefined || req.get("sec-fetch-site") === "cross-site") {
      if (originHeader !== sites.ssoOrigin || req.get("sec-fetch-site") === "cross-site") {
        throw Object.assign(new Error("请求来源无效"), { status: 403, code: "invalid_origin" });
      }
    }
    limiters.gatewayIp.hit(normalizeClientIp(req.ip), rateQuotas.gatewayFloodPerIp);
  } catch (error) {
    next(error);
    return;
  }
  gateway.authenticateRequest(req).then(() => next(), next);
};
```

- 依据：已核实所有 `/v1` 路由（`routes/v1/**`，含 `models.ts`）都调用 `gateway.authenticateRequest`，前移鉴权不会改变任何接口的权限语义；各 handler 中已有的 `authenticateRequest(req)` 调用命中请求级记忆，不重复查库。
- `ACT:` 注释写在 `rateQuotas` 上方：「进程内单实例配额；工作台 BFF 单 IP 超过 3000 次/分钟时需改为可信出口豁免或共享限流」。
- 不变量：每个 `/v1` 请求仍实时执行 `verifyAccessToken(..., { liveCheck: true })`；记忆只在同一个请求对象内有效，不跨请求缓存。

### W1.6 统一 `Retry-After`

- 文件：`app.ts` 错误处理中间件，`if (res.headersSent) return next(cause);` 之后紧接：

```ts
const retryAfter = (cause as { retryAfterSeconds?: unknown })?.retryAfterSeconds;
if (typeof retryAfter === "number" && Number.isSafeInteger(retryAfter) && retryAfter > 0) res.set("Retry-After", String(retryAfter));
```

### W1.7 每用户待支付订单上限

- 文件：`apps/sso/server/src/utils/sso/pay.ts`
- 在常量区（约 55-60 行）新增 `const maxPendingOrdersPerUser = 5;`。
- 在 `createOrder` 事务内、幂等返回分支（`if (existingRows[0]) { ... }`，约 414-424 行）之后、`resolveActiveMerchant(tx)`（约 426 行）之前插入：

```ts
const pendingRows = await tx`
  SELECT COUNT(*)::int AS "count"
  FROM "orders"
  WHERE "userId" = ${session.userId}::uuid AND "state" = 'pending' AND "expiresAt" > now()
` as { count: number }[];
if ((pendingRows[0]?.count ?? 0) >= maxPendingOrdersPerUser) {
  throw Object.assign(new Error("待支付订单过多，请先完成支付或等待订单过期"), { status: 429, code: "too_many_pending_orders" });
}
```

- 不变量：计数在已持有的用户行锁（约 381-386 行 `FOR UPDATE`）下执行，同一用户并发下单不会超限；同一 `requestId` 的幂等重试仍返回原订单，不受上限影响。索引见 W4.3 的 `ordersUserPendingIdx`。

### W1.8 后台任务解耦

- 文件：`utils/sso/index.ts:182-192`（cleanup）与 `212-218`（close）
- 替换为：

```ts
const backgroundTasks: { name: string; run: () => Promise<unknown> }[] = [
  { name: "oidcCleanup", run: () => oidc.cleanup() },
  { name: "musicPartnerCleanup", run: () => musicPartner.cleanup() },
  { name: "paymentReconcile", run: () => payments.reconcilePendingOrders() },
  { name: "gatewayReconcile", run: () => gateway.reconcile() },
  { name: "pointExpiry", run: () => billing.expirePoints() },
];
const runningTasks = new Map<string, Promise<void>>();

function runBackgroundTask(task: (typeof backgroundTasks)[number]) {
  if (runningTasks.has(task.name)) return;
  const running = task.run()
    .then(() => {}, error => console.error("SSO 后台任务失败", task.name, formatSafeErrorSummary(error)))
    .finally(() => runningTasks.delete(task.name));
  runningTasks.set(task.name, running);
}

const timer = setInterval(() => backgroundTasks.forEach(runBackgroundTask), 60_000);
timer.unref();
backgroundTasks.forEach(runBackgroundTask);
```

  `close` 改为：

```ts
close: async () => {
  clearInterval(timer);
  await Promise.all([payments.stopReconcileLoop(), gateway.stop()]);
  await Promise.allSettled([...runningTasks.values()]);
  await musicPartner.stop();
  for (const limiter of Object.values(limiters)) limiter.close();
  await database.close();
},
```

  runtime 对象中删除 `checkRateLimit`，新增 `limitOidcClient`。
- 删除死代码（审查确认死代码在 `pay.ts` 而不是 gateway）：`pay.ts:142` 的 `let reconcileTimer ...`、`1271-1278` 的 `startReconcileLoop`、`stopReconcileLoop` 中清理 `reconcileTimer` 的 `if` 块（约 1282-1285 行）、返回对象中的 `startReconcileLoop`（约 1301 行）。`stopReconcileLoop` 保留 `stopped = true` 与等待 `activeReconcilePromise`。实施前用 `grep -rn "startReconcileLoop" apps packages` 复核无其他调用方。
- 不变量：每个任务独立守护，一个任务慢或失败不阻塞其他任务；任务内部已有的重入保护（`activeReconcilePromise`、`activeReconcile`）保留。

### W1 验证

```bash
bun run --cwd apps/sso/server routes
bun run --cwd apps/sso/server typecheck
bun run build:cloudSso
```

隔离环境手动 HTTP 检查（各执行一次）：

1. 同一 IP 在一分钟内连续 601 次无令牌 `GET /v1/models`：前 600 次返回 401，第 601 次返回 429 并带 `Retry-After`；带 40MB 请求体的无令牌 `POST /v1/chat/completions` 在读取请求体前即返回 401。
2. 同一 IP 连续 16 次 `POST /api/sso/auth/login`（Origin 正确）：第 16 次返回 429。
3. 带工作台或桌面 Bearer 令牌访问 `GET /api/sso/admin/read?section=users`：返回 403，`data.code` 为 `cookie_session_required`。
4. 同一 Coda 用户以不同 `requestId` 连续创建 6 个充值订单（测试库配置任意 HTTPS 网关地址；下单不发出站请求）：第 6 次返回 429 `too_many_pending_orders`。
5. 启动日志中没有「SSO 后台对账未完成」，故障时日志带任务名。

---

## 3. W2：认证、会话、Turnstile 与管理权限边界

### W2.1 管理与 TOTP 接口只接受 Cookie 会话

已在 W1.3 实现（`cookieOnlyPrefixes`）。本条不再改代码，只核对：`/api/sso/admin/read`、`/api/sso/admin/save`、`/api/sso/account/totp/setup|enable|disable` 带 Bearer 时均为 403。

### W2.2 Turnstile 的“已配置”必须同时“已启用”

- 文件：`apps/sso/server/src/utils/sso/turnstile.ts:44-107`
- 改动：

```ts
function isActive(config: TurnstileConfig | null): config is TurnstileConfig & { sealedSecretKey: string } {
  return Boolean(config?.enabled && config.siteKey && config.sealedSecretKey);
}

async function isConfiguredAndActive(): Promise<boolean> {
  return isActive(await readConfig());
}

async function verify(token: string | undefined, remoteIp?: string, options: { requireConfigured?: boolean } = {}): Promise<void> {
  const config = await readConfig();
  if (!isActive(config)) {
    if (options.requireConfigured) {
      throw Object.assign(new Error("人机验证未启用，当前操作暂不可用"), { status: 403, code: "turnstile_required" });
    }
    return;
  }
  if (!token) throw Object.assign(new Error("请完成人机验证"), { status: 400 });
  const secret = database.unseal<string>(config.sealedSecretKey, "ssoConfig:turnstile:secret");
  // 以下 siteverify 请求与结果判定逐字保持原实现
}
```

  删除 `thresholdTriggered` 选项及其两个分支。
- 行为变化：
  1. `registrationEnabled()`（`codaProvider.ts:71-77`）依赖 `isConfiguredAndActive()`，Turnstile 关闭时注册、注册发码自动关闭（返回 403「当前暂未开放注册」）。
  2. `sendResetCode`（`codaProvider.ts:374`）在 Turnstile 未启用时返回 `403 turnstile_required`。这是审查结论要求的严格语义，需在 `docs/cloudSso.md` §4.1 写明（见 W5.5）。
- 不变量：siteverify 出站仍经 `createSafeOutboundFetch`、15 秒超时、`redirect: "error"`；密钥不写日志。

### W2.3 登录失败阈值：Turnstile 未启用时只渐进延迟，不返回 429

- 文件：`codaProvider.ts:262-273`
- 替换阈值段：

```ts
if (priorAcctFailures >= 3 || priorIpFailures >= 5) {
  if (await turnstile.isConfiguredAndActive()) {
    await turnstile.verify(input.turnstileToken, ip);
    await new Promise(resolve => setTimeout(resolve, Math.min(2000, maxPrior * 200)));
  } else {
    // ACT: 未启用 Turnstile 时只做渐进延迟（最长 5 秒），不返回 429，避免他人用错误密码锁定账号；每 IP 公开路径 15 次/分钟上限约束连接占用。
    await new Promise(resolve => setTimeout(resolve, Math.min(5000, maxPrior * 500)));
  }
}
```

- 不变量：不永久锁定账号；密码比较仍用 `Bun.password.verify` 与 dummy hash 保持恒定耗时。

### W2.4 失败计数改用有界计数器

- 文件：`codaProvider.ts`
- 删除第 18-19 行模块级 `loginFailures`、`totpDisableFailures`，以及第 156-169 行 `getFailureCount`、`recordFailure`。
- 在 `createCodaIdentityProvider` 函数体开头（`lockedBootstrapEmail` 之后）新增：

```ts
const loginFailures = createWindowCounter({ windowMs: 15 * 60_000, maxEntries: 20_000 });
const totpLoginFailures = createWindowCounter({ windowMs: 15 * 60_000, maxEntries: 20_000 });
const totpDisableFailures = createWindowCounter({ windowMs: 15 * 60_000, maxEntries: 10_000 });
```

- 替换调用：
  - `login`：`const ipKey = \`coda:ip:${normalizeClientIp(ip)}\`;`；`getFailureCount(loginFailures, k)` → `loginFailures.count(k)`；`recordFailure(loginFailures, k)` → `loginFailures.add(k).count`；`loginFailures.delete(acctKey)` → `loginFailures.remove(acctKey)`。
  - `disableTotp`：`getFailureCount(totpDisableFailures, failKey)` → `totpDisableFailures.count(failKey)`；`recordFailure(...)` → `totpDisableFailures.add(failKey)`；`totpDisableFailures.delete(failKey)` → `totpDisableFailures.remove(failKey)`。
- 导入：`import { createWindowCounter, normalizeClientIp } from "@/utils/sso/rateLimit";`。
- 结果：计数表满时淘汰最旧条目，不再停止计数（审查发现 11）。

### W2.5 TOTP 第二步按用户累计失败

- 文件：`codaProvider.ts:306-348`（`verify`）
- 改为：

```ts
async verify(challenge: IdentityChallenge, input: { method: string; code: string }): Promise<IdentityLoginResult> {
  const match = /^([0-9a-f-]{36}):(\d+)$/.exec(challenge.token);
  if (!match) throw Object.assign(new Error("登录验证已失效，请重新登录"), { status: 401 });
  const userId = match[1]!;
  const expectedVersion = match[2]!;
  const failKey = `totpLogin:${userId}`;
  if (totpLoginFailures.count(failKey) >= 5) {
    throw Object.assign(new Error("双重验证失败次数过多，请 15 分钟后重新登录"), { status: 429, code: "totp_locked" });
  }
  const outcome = await database.sql.begin(async tx => {
    // 原 SELECT ... FOR UPDATE 与“登录验证已失效”“不支持此验证方式”两类 throw 保持不变
    if (input.method === "totp") {
      // 原 verifyTotpCode 调用不变
      if (!totpRes.matched) return { ok: false as const, message: "验证码错误" };
      // 原 UPDATE lastTotpStep 不变
    } else if (input.method === "recovery") {
      const remaining = (row.recoveryCodeHashes ?? []).filter(item => !matchesRecoveryHash(item, input.code));
      if (remaining.length === (row.recoveryCodeHashes ?? []).length) return { ok: false as const, message: "恢复码无效" };
      // 原 UPDATE recoveryCodeHashes 不变
    } else {
      throw Object.assign(new Error("不支持此验证方式"), { status: 400 });
    }
    return { ok: true as const, result: { kind: "authenticated" as const, credentials: credentialsOf(row.id, row.authVersion), profile: profileOf(row) } };
  });
  if (!outcome.ok) {
    const failures = totpLoginFailures.add(failKey).count;
    await new Promise(resolve => setTimeout(resolve, Math.min(2000, failures * 400)));
    throw Object.assign(new Error(outcome.message), { status: 401 });
  }
  totpLoginFailures.remove(failKey);
  await maybeGrantBootstrapAdmin(userId);
  return outcome.result;
},
```

- 不变量：同一时间窗的 TOTP 码只能用一次（`lastTotpStep` 逻辑不变）；恢复码一次性；挑战级 5 次上限（`packages/identity/src/service.ts:52-60`）保留，用户级计数是在它之上的额外限制。`packages/identity/src/service.ts` 不需要改动。

### W2.6 恢复码与邮箱验证码改为 HMAC-SHA256（兼容旧哈希）

1. `apps/sso/server/src/utils/sso/totp.ts:84-99` 替换为：

```ts
export function normalizeRecoveryCode(code: string): string {
  return code.trim().toUpperCase().replace(/[^A-Z0-9]/g, "");
}

// ACT: 仅用于校验 m015 上线前生成的恢复码；数据库中不再存在无前缀哈希后可删除。
export function legacyRecoveryCodeHash(code: string): string {
  return createHash("sha256").update(`recovery:${normalizeRecoveryCode(code)}`).digest("hex");
}

export function generateRecoveryCodes(count: number, hashCode: (code: string) => string): { codes: string[]; hashes: string[] } {
  const codes: string[] = [];
  const hashes: string[] = [];
  for (let i = 0; i < count; i++) {
    const raw = randomBytes(5).toString("hex").toUpperCase();
    const formatted = `${raw.slice(0, 5)}-${raw.slice(5, 10)}`;
    codes.push(formatted);
    hashes.push(hashCode(formatted));
  }
  return { codes, hashes };
}
```

   删除旧的 `hashRecoveryCode` 导出（实施前 `grep -rn "hashRecoveryCode" apps packages` 复核只有 `codaProvider.ts` 使用）。
2. `codaProvider.ts`：
   - 第 15 行导入改为 `import { buildOtpAuthUri, generateRecoveryCodes, generateTotpSecret, legacyRecoveryCodeHash, normalizeRecoveryCode, verifyTotpCode } from "@/utils/sso/totp";`。
   - 第 34-36 行模块级 `codeHash` 重命名为 `legacyEmailCodeHash`（函数体不变，加 `ACT:` 注释「旧格式验证码最长 10 分钟有效，m015 上线 1 天后可删除」）。
   - 在工厂函数内（W2.4 计数器之后）新增：

```ts
function emailCodeHash(email: string, purpose: string, code: string): string {
  return `h1:${database.keyedHash("emailCode", `${purpose}:${email}:${code}`)}`;
}

function matchesEmailCode(stored: string, email: string, purpose: string, code: string): boolean {
  return stored.startsWith("h1:") ? sameHash(stored, emailCodeHash(email, purpose, code)) : sameHash(stored, legacyEmailCodeHash(email, purpose, code));
}

function recoveryCodeHash(code: string): string {
  return `h1:${database.keyedHash("recoveryCode", normalizeRecoveryCode(code))}`;
}

function matchesRecoveryHash(stored: string, code: string): boolean {
  return stored.startsWith("h1:") ? sameHash(stored, recoveryCodeHash(code)) : sameHash(stored, legacyRecoveryCodeHash(code));
}
```

   - 替换调用：
     - `issueEmailCode`（约 91 行）：插入值改为 `emailCodeHash(email, purpose, code)`。
     - `verifyEmailCodeAttempt`（约 115 行）：`!sameHash(row.codeHash, codeHash(...))` → `!matchesEmailCode(row.codeHash, email, purpose, code)`。
     - `markEmailCodeConsumed`（约 138 行）：同上。
     - `verify`：恢复码比较改用 `matchesRecoveryHash`（W2.5 已体现）。
     - `enableTotp`（约 457 行）：`generateRecoveryCodes(10)` → `generateRecoveryCodes(10, recoveryCodeHash)`。
     - `disableTotp`（约 533-534 行）：`(row.recoveryCodeHashes ?? []).some(item => matchesRecoveryHash(item, input.code))`。
- 不变量：存储仍只有哈希，不落明文；比较用 `timingSafeEqual`（`sameHash`）；`recoveryCodeHashes` 列结构不变（JSONB 字符串数组），不需要迁移；已部署实例中的旧恢复码继续可用。

### W2 验证

```bash
bun run --cwd apps/sso/server typecheck
bun run build:cloudSso
```

隔离环境手动检查：

1. 关闭 Turnstile 后 `POST /api/sso/auth/sendCode` 返回 403「当前暂未开放注册」；`POST /api/sso/auth/sendResetCode` 返回 403 `turnstile_required`。
2. Turnstile 关闭时同一账号连续 4 次错误密码：不出现 429，第 4 次起响应有可感知的延迟。
3. 启用 TOTP 的测试账号在两次登录挑战中累计 5 次错误验证码后，第 6 次返回 429 `totp_locked`。
4. 新启用 TOTP 后执行 `SELECT "recoveryCodeHashes" FROM "users" WHERE "id" = ...`：每项以 `h1:` 开头。改动前生成的恢复码（隔离库中预先准备）仍能登录。
5. 新发出的注册验证码在 `emailCodes.codeHash` 中以 `h1:` 开头，注册流程可完成。

---

## 4. W3：网关计费、上游切换、状态码与“未知”预扣

### W3.1 安全出站 fetch 标记“确定未发出”的错误

- 文件：`packages/identity/src/oidc.ts`，`createSafeOutboundFetch`（337 行起）
- 新增（模块级，放在函数前）：

```ts
// 只收录连接或 TLS 握手阶段失败的错误码，这类错误下上游不可能收到请求；其他错误一律按“可能已送达”处理。
const notDispatchedErrorCodes = new Set([
  "ECONNREFUSED", "ConnectionRefused", "ENOTFOUND", "EAI_AGAIN", "EHOSTUNREACH", "ENETUNREACH", "FailedToOpenSocket",
  "CERT_HAS_EXPIRED", "DEPTH_ZERO_SELF_SIGNED_CERT", "SELF_SIGNED_CERT_IN_CHAIN", "UNABLE_TO_VERIFY_LEAF_SIGNATURE",
  "UNABLE_TO_GET_ISSUER_CERT_LOCALLY", "ERR_TLS_CERT_ALTNAME_INVALID",
]);

function markNotDispatched<T extends object>(error: T): T & { upstreamNotAccepted: true } {
  return Object.assign(error, { upstreamNotAccepted: true as const });
}
```

- 修改点：
  1. 349、352、373、377、390 行的 `throw Object.assign(new Error(rejectMsg), { status: rejectStatus })` 统一改为 `{ status: rejectStatus, upstreamNotAccepted: true }`。
  2. 359 行与 427 行的 `new Error("出站请求已中止")`（请求尚未创建）用 `markNotDispatched(...)` 包裹。
  3. 382-389 行 DNS `lookup` 的 `Promise.race`：外包 `try { ... } catch (error) { throw markNotDispatched(error instanceof Error ? error : new Error("出站请求 DNS 解析失败")); }`。
  4. 548 行 `req.on("error", err => { if (!settled) { ... rejectPromise(err); } ... })` 中的 `rejectPromise(err)` 改为：

```ts
rejectPromise(notDispatchedErrorCodes.has(String((err as { code?: unknown }).code)) ? markNotDispatched(err) : err);
```

  5. `onAbort`（请求已创建后的超时或中止）不加标记。
- 不变量：白名单、HTTPS、私网与 loopback 拦截、DNS 固定解析、禁止 3xx、响应体上限全部不变；新增属性只是附加字段，`apps/desktop/server` 桌面与工作台媒体下载、`packages/dshHarness` 的调用方不受影响。

### W3.2 `dispatchUpstream` 对“未受理”错误切换渠道

- 文件：`apps/sso/server/src/utils/sso/gateway.ts:759-919`
- 在 `parseBodyOrThrow` 附近新增模块级函数：

```ts
function upstreamUnavailable(status = 503) {
  return Object.assign(new Error("服务暂时不可用，请稍后再试"), { status, code: "upstream_unavailable", upstreamNotAccepted: true });
}
```

- 站点租户分支（816-830 行）的 catch 改为：

```ts
} catch (error) {
  if ((error as { upstreamNotAccepted?: boolean })?.upstreamNotAccepted === true) throw upstreamUnavailable();
  if ((error as { status?: number })?.status === 502) throw error;
  throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503 });
}
```

- coda 渠道循环（850-916 行）改为：

```ts
for (let i = 0; i < channels.length; i++) {
  const channel = channels[i]!;
  const isLast = i + 1 === channels.length;
  let originUrl: URL;
  let channelOrigins: string[];
  let apiKey: string;
  try {
    originUrl = assertHttpsOrLoopbackOrigin(channel.baseUrl, `渠道 ${channel.name}`);
    channelOrigins = (channel.downloadOrigins ?? []).map(o => assertHttpsOrLoopbackOrigin(o, "渠道下载白名单").origin);
    apiKey = database.unseal<string>(channel.sealedApiKey, `channel:${channel.id}`);
  } catch (error) {
    console.error("上游渠道配置无效", { channelId: channel.id, ...formatSafeErrorSummary(error) });
    lastStatus = 503;
    if (!isLast) continue;
    throw upstreamUnavailable(lastStatus);
  }
  // 原 preTask / prepareDispatch / setReconciliation 段保持不变
  const safeFetch = createSafeOutboundFetch([originUrl.origin], input.maxResponseBytes ?? 2 * 1024 * 1024, { timeoutMs: input.timeoutMs });
  let response: Response;
  try {
    response = await safeFetch(/* 原参数不变 */);
  } catch (error) {
    if ((error as { upstreamNotAccepted?: boolean })?.upstreamNotAccepted === true) {
      lastStatus = 503;
      if (!isLast) continue;
      throw upstreamUnavailable(lastStatus);
    }
    if ((error as { status?: number })?.status === 502) throw error;
    throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503 });
  }
  // 原 429/401/403 切换段与 return 保持不变
}
```

  `formatSafeErrorSummary` 从 `@/lib/responseFormat` 导入。
- 结果：所有调用方已有 `notAccepted ? "failed" : "unknown"` 判断（1001-1002、1303-1304、1436-1437、1640-1644、1894-1898、2158-2162 行），全部渠道均未受理时自动走 `failed` 并全额释放预扣，无需改动调用方。
- 不变量（规范 §7）：只有确定上游未受理才换渠道；请求已写出后的超时、`ECONNRESET`、中断仍按 unknown 处理，不重试、不重发；媒体任务每次换渠道前重新 `prepareDispatch`，绑定到实际受理的渠道。

### W3.3 流式聊天：客户端断开后继续读完上游再按真实用量结算

- 文件：`gateway.ts:1045-1196`（`handleChatCompletions` 流式分支）
- 改动：
  1. `onClientClose` 只置标记，不再 `reader.cancel()`：

```ts
const onClientClose = () => { clientClosed = true; };
```

  2. `writeChunkBounded` 在客户端已关闭或写入超时时静默丢弃，不抛错：

```ts
const writeChunkBounded = async (chunk: string) => {
  if (clientClosed || res.writableEnded || res.destroyed) {
    clientClosed = true;
    return;
  }
  if (res.write(chunk)) return;
  await new Promise<void>(resolve => {
    const timer = setTimeout(() => {
      cleanup();
      clientClosed = true;
      res.destroy();
      resolve();
    }, 15000);
    const onDrain = () => {
      cleanup();
      resolve();
    };
    const onAbort = () => {
      cleanup();
      clientClosed = true;
      resolve();
    };
    const cleanup = () => {
      clearTimeout(timer);
      res.off("drain", onDrain);
      res.off("close", onAbort);
      res.off("error", onAbort);
    };
    res.on("drain", onDrain);
    res.on("close", onAbort);
    res.on("error", onAbort);
  });
};
```

  3. 读循环删除 `if (clientClosed) throw ... 499`（1146-1148 行）。
  4. 完整性判定（1166 行）去掉 `clientClosed ||`：

```ts
if (!sawDone || !sawFinishReason || (claims.tenant === "coda" && !sawValidUsage)) {
  throw Object.assign(new Error("上游流式响应未完整结束或缺少权威用量"), { status: 502 });
}
```

  5. 成功结算的 `receipt` 增加 `clientDisconnected: clientClosed`，随后 `await writeChunkBounded("data: [DONE]\n\n"); if (!res.writableEnded) res.end();`。
- 不变量：继续读取受原 120 秒出站超时与 16 MiB 上限约束；仍以上游权威 usage 结算，补扣不超过预扣上限；不重发请求。

### W3.4 同步请求“未知”结果的统一原因码

- 文件：`gateway.ts`
- 在 `createSsoGateway` 内新增：

```ts
type SyncUnknownReason = "sync_dispatch_unknown" | "sync_upstream_5xx" | "sync_stream_incomplete" | "sync_response_invalid";

async function settleSyncUnknown(claims: OidcAccessTokenClaims, requestId: string, channelId: string | null, reason: SyncUnknownReason) {
  await billing.settleRequest({ userId: claims.sub, requestId, state: "unknown", channelId, reconcileReason: reason, nextCheckAt: null });
}
```

- 替换点（只改同步文本、图片、语音；异步视频、音乐、Seed 语音已有原因码，不改）：

| 位置 | 原代码 | 新代码 |
| --- | --- | --- |
| 1002、1304、1437 | `settleRequest({ ..., state: notAccepted ? "failed" : "unknown" })` | `notAccepted ? settleRequest({ ..., state: "failed" }) : settleSyncUnknown(claims, requestId, null, "sync_dispatch_unknown")` |
| 1010-1015、1312-1316、1444-1448 | `state: rejected ? "failed" : "unknown"` | `rejected ? settleRequest({ ..., state: "failed", channelId }) : settleSyncUnknown(claims, requestId, channelId, "sync_upstream_5xx")` |
| 1025、1189 | `state: "unknown"` | `settleSyncUnknown(claims, requestId, channelId, "sync_stream_incomplete")` |
| 1235、1388、1538 | `state: "unknown"` | `settleSyncUnknown(claims, requestId, channelId, "sync_response_invalid")` |

- 不变量：unknown 保持预扣，不自动扣费也不自动释放；`nextCheckAt: null` 表示没有可查询的上游任务，只能由 W3.6 人工处置。

### W3.5 账务：抽出事务内结算并新增人工处置

- 文件：`apps/sso/server/src/utils/sso/billing.ts:425-595`
- 改动：
  1. 把 `settleRequest` 的入参类型提为 `type SettleRequestInput`，并增加两个可选字段：`forceChargeHeld?: boolean`、`requireResolvable?: boolean`。
  2. 把 `sql.begin(async tx => { ...原 441-593 行... })` 的回调体原样移入：

```ts
async function settleRequestInTx(tx: SsoDatabase["sql"], input: SettleRequestInput): Promise<UsageRecord | undefined> {
  // 原 441-593 行逻辑
}

function settleRequest(input: SettleRequestInput): Promise<UsageRecord | undefined> {
  return sql.begin(tx => settleRequestInTx(tx, input));
}
```

  3. 在 `settleRequestInTx` 中，`reconcileVersion` 校验（456-458 行）之后、终态直接返回（459-461 行）之前插入：

```ts
const isSyncResolvable =
  usage.state === "unknown" &&
  usage.sealedTask === null &&
  usage.nextCheckAt === null &&
  (usage.mediaType === "text" || usage.mediaType === "image" || usage.mediaType === "audio") &&
  (usage.reconcileReason === null || syncResolvableReasons.has(usage.reconcileReason));
if (input.requireResolvable && !isSyncResolvable) {
  throw Object.assign(new Error("该用量正在自动对账或已结束，不能人工处置"), { status: 409, code: "usage_not_resolvable" });
}
```

  4. `succeeded` 分支（526-570 行）：当 `input.forceChargeHeld === true` 时跳过三个 `markUnknown()` 校验（528-540 行），并令 `rawActual = heldPoints`；其余代码不变（`chargedPoints = heldPoints`、退款 0、写 `settle` 账本 delta 0、hold 置为 `settled`）。
  5. 新增并在返回对象中导出：

```ts
async function resolveUnknownUsageInTx(tx: SsoDatabase["sql"], input: { usageId: string; decision: "release" | "charge" }): Promise<UsageRecord> {
  const rows = await tx`SELECT "userId", "requestId" FROM "usage" WHERE "id" = ${input.usageId}::uuid` as { userId: string; requestId: string }[];
  const row = rows[0];
  if (!row) throw Object.assign(new Error("用量记录不存在"), { status: 404 });
  const updated = await settleRequestInTx(tx, {
    userId: row.userId,
    requestId: row.requestId,
    state: input.decision === "release" ? "failed" : "succeeded",
    forceChargeHeld: input.decision === "charge",
    requireResolvable: true,
    reconcileReason: input.decision === "release" ? "admin_released" : "admin_charged",
  });
  if (!updated) throw Object.assign(new Error("用量记录不存在"), { status: 404 });
  return updated;
}
```

- 账务正确性说明（实施时不得改动触发器）：
  - `release`：沿用原 `failed` 分支，写 `release` 账本、delta 等于预扣额，触发器 `ssoSyncPointLotsFromLedger` 要求 delta 等于 `pointHoldLots` 总和，批次原路退回。
  - `charge`：写 `settle` 账本、delta 为 0，触发器按到期先后扣除全部占用份额；钱包余额不变（预扣时已扣）。
  - 两者都在 `settleRequestInTx` 已有的用户行与钱包行锁下执行，随后调用 `ssoExpireUserAvailablePoints`（原 571 行）。
- 不变量：账本只追加；不出现负余额；终态记录不可再次结算（原 459-461 行逻辑保留）。

### W3.6 管理后台：人工处置未知用量

**后端** `apps/sso/server/src/utils/sso/admin.ts`：

1. `createSsoAdmin` 参数（353-361 行）增加 `billing: SsoBilling`（`import type { SsoBilling } from "@/utils/sso/billing";`）；`utils/sso/index.ts:42` 改为 `createSsoAdmin({ database, sites, payments, billing })`。
2. 新增 schema：

```ts
const usageResolveSchema = z.strictObject({
  action: z.literal("resolve"),
  usageId: uuidSchema,
  decision: z.enum(["release", "charge"]),
  note: z.string().trim().min(1).max(200),
});
const usageStateFilterSchema = z.enum(["running", "succeeded", "failed", "cancelled", "unknown"]).optional();
```

3. `save` 的只读守卫（1282-1290 行）中删除 `section === "usage" ||`，其余只读模块不变。
4. `save` 的 `switch` 中新增：

```ts
case "usage": {
  const input = usageResolveSchema.parse(rawInput);
  const beforeRows = await tx`
    SELECT u."state", u."reconcileReason", h."heldPoints"::text AS "heldPoints"
    FROM "usage" u
    LEFT JOIN "holds" h ON h."userId" = u."userId" AND h."requestId" = u."requestId"
    WHERE u."id" = ${input.usageId}::uuid
  ` as { state: string; reconcileReason: string | null; heldPoints: string | null }[];
  const before = beforeRows[0];
  if (!before) throw Object.assign(new Error("用量记录不存在"), { status: 404 });
  const updated = await billing.resolveUnknownUsageInTx(tx, { usageId: input.usageId, decision: input.decision });
  await writeAudit(tx, {
    actorId,
    targetType: "usage",
    targetId: input.usageId,
    beforeSummary: { state: before.state, reconcileReason: before.reconcileReason, heldPoints: before.heldPoints ?? "0" },
    afterSummary: { state: updated.state, decision: input.decision, pointsCharged: String(updated.pointsCharged), note: input.note },
    ip,
  });
  return { id: input.usageId, state: updated.state, pointsCharged: String(updated.pointsCharged) };
}
```

5. `read` 的 `case "usage"`（1088-1145 行）合并为一条查询，并增加 `resolvable` 与状态筛选：

```ts
const usageState = usageStateFilterSchema.parse(rawQuery.state === "" ? undefined : rawQuery.state);
const rows = await sql`
  SELECT "id", "userId", "tenant", "requestId", "modelId", "mediaType", "channelId",
         "inputTokens", "outputTokens", "pointsCharged"::text AS "pointsCharged",
         "platformSubsidyPoints"::text AS "platformSubsidyPoints",
         "state", "reconcileReason", "createdAt", "updatedAt",
         ("state" = 'unknown' AND ("sealedTask" IS NULL OR "nextCheckAt" IS NULL)) AS "resolvable"
  FROM "usage"
  WHERE (${query.userId ?? null}::uuid IS NULL OR "userId" = ${query.userId ?? null}::uuid)
    AND (${usageState ?? null}::text IS NULL OR "state" = ${usageState ?? null})
  ORDER BY "createdAt" DESC, "id" DESC
  LIMIT ${query.limit} OFFSET ${query.offset}
` as { /* 原字段 */ resolvable: boolean }[];
```

   返回映射中增加 `resolvable: Boolean(r.resolvable)`。

- 加锁顺序说明：`save` 先取 `ssoAdmin:write` 咨询锁与操作者用户行锁，`settleRequestInTx` 再严格按 `m013P4WalletLockOrder.sql` 顺序锁目标用户行、钱包、holds、usage 并在锁内采集 `beforeSummary`；网关事务只锁自身用户，不会形成环。
- 不变量：所有处置写入只追加的 `adminAudit`，不记录密钥；仅同步请求（`state='unknown'`、`sealedTask IS NULL`、`nextCheckAt IS NULL`、`mediaType IN ('text','image','audio')` 且 `reconcileReason` 为空或属于同步未知原因）可人工处置，任何含 `sealedTask` 或属于 `video`/`music` 异步任务的记录一律排除。

**前端** `apps/sso/web/src`：

1. `adminApi.ts:212` 的 `SsoAdminUsageItem` 增加 `resolvable: boolean;`。
2. `adminPanel.vue`：
   - `sectionMetaMap.usage.description`（约 775 行）改为「审阅网关模型调用计量；结果未知且不在自动对账中的记录可人工处置」。
   - 用量模块筛选区（约 107 行的筛选 `label` 旁）增加原生 `<select>` 状态筛选：全部 / running / succeeded / failed / cancelled / unknown，取值作为 `state` 查询参数，随现有分页参数一起提交（约 1545 行构造查询处）。
   - 用量表格行：仅 `row.resolvable === true` 时可点击（键盘可聚焦、`Enter` 触发），打开新的 `usageResolveModalOpen` 弹层；`isReadOnlySection` 保持包含 `usage`，不复用通用编辑弹层的保存逻辑。
   - `usageResolveModal` 复制现有编辑弹层（约 189 行起）的结构、焦点管理（`openEditorModal`/`closeEditorModal` 同样的 `lastEditorTrigger` 还原方式）与样式类；内容只包含：记录摘要（模型、用户 ID、`reconcileReason`、请求 ID）、处置方式单选（「释放预扣（退回积分）」/「按预扣扣费」）、必填备注 `<textarea>`（最多 200 字），以及「确认处置」与「取消」按钮。「确认处置」使用危险按钮样式（不实心、带图标），提交中 `aria-busy="true"` 并禁用；成功后关闭弹层并重新加载当前页；失败时在 `role="alert"` 区域显示服务端 `message`。
   - 调用：`ssoAdminApi.save("usage", { action: "resolve", usageId, decision, note })`。
   - 不新增路由、依赖或占位文案；遵守 0.1 第 7 条。

### W3.7 请求体转发白名单与未计价字段拒绝

- 文件：`gateway.ts`
- 在 `forbiddenMultipliersShape`（50-59 行）之后新增：

```ts
const unpricedOptionShape = {
  service_tier: z.undefined({ error: "service_tier 会产生未计价费用，网关不支持" }).optional(),
  extra_body: z.undefined({ error: "extra_body 不受网关支持" }).optional(),
};

const unpricedChatOptionShape = {
  ...unpricedOptionShape,
  modalities: z.undefined({ error: "modalities 会产生未计价费用，网关不支持" }).optional(),
  audio: z.undefined({ error: "audio 输出会产生未计价费用，网关不支持" }).optional(),
  web_search_options: z.undefined({ error: "web_search_options 会产生未计价费用，网关不支持" }).optional(),
  prediction: z.undefined({ error: "prediction 不受网关支持" }).optional(),
};

const chatForwardKeys = new Set([
  "messages", "temperature", "top_p", "stop", "presence_penalty", "frequency_penalty", "logit_bias", "logprobs",
  "top_logprobs", "seed", "user", "tools", "tool_choice", "parallel_tool_calls", "functions", "function_call",
  "response_format", "reasoning_effort",
]);
```

- schema 修改：`chatCompletionBodySchema`（85-98 行）展开 `...unpricedChatOptionShape`；`imageGenerationBodySchema`（119-128 行）与 `audioSpeechBodySchema`（139-147 行）展开 `...unpricedOptionShape`。三处都保留 `.passthrough()`（图片与语音仍按规范 §6 允许 `metadata`、`options`）。
- 聊天上游请求体（972-986 行）替换为：

```ts
const upstreamBody: Record<string, unknown> = Object.fromEntries(
  Object.entries(body).filter(([key, value]) => chatForwardKeys.has(key) && value !== undefined),
);
upstreamBody.model = modelId;
upstreamBody.n = 1;
if (isStream) {
  upstreamBody.stream = true;
  upstreamBody.stream_options = { include_usage: true };
}
upstreamBody[usesCompletionTokensAlias ? "max_completion_tokens" : "max_tokens"] = hold.effectiveMaxTokens;
```

- 依据：已核实仓库内客户端（`packages/providers/src/chat.ts`、`apps/desktop/server/src/utils/ai/index.ts` 的 OpenAI 兼容配置 `supportsStore: false`、`supportsReasoningEffort: false`）只发送白名单内字段，不受影响。`reasoning_effort` 产生的推理 token 计入 `completion_tokens`，受 `max_completion_tokens` 与预扣上限约束，所以允许转发。
- 不变量：`computeRequestHash` 仍对原始请求体计算（幂等语义不变）；`n` 固定为 1；流式强制 `include_usage`。

### W3.8 上游 HTTP 状态语义化

- 文件：`gateway.ts`，新增模块级函数：

```ts
function upstreamResponseError(status: number, rejectedMessage: string) {
  if (status === 401) return Object.assign(new Error("上游账号登录状态已失效，请重新登录"), { status: 401, code: "invalid_api_key" });
  if (status === 403) return Object.assign(new Error("上游账号无权执行该请求"), { status: 403, code: "upstream_forbidden" });
  if (status === 429) return Object.assign(new Error("上游请求过于频繁，请稍后再试"), { status: 429, code: "rate_limited" });
  if (status >= 400 && status < 500) return Object.assign(new Error(rejectedMessage), { status: 400, code: "upstream_rejected" });
  return Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 502, code: "upstream_error" });
}
```

- 替换 6 处 `throw Object.assign(new Error(rejected ? A : B), { status: ... })`：1016-1018（A=「上游拒绝了本次模型请求」）、1318-1320（「上游拒绝了图片生成请求」）、1450-1452（「上游拒绝了语音生成请求」）、1661-1663（「上游拒绝了语音生成请求」）、1921-1923（「上游拒绝了音乐生成请求」）、2179-2181（「上游拒绝了生成任务请求」），统一改为 `throw upstreamResponseError(response.status, A);`。
- 不变量：计费判定不变（4xx → `failed` 释放，5xx → unknown 保持预扣）。coda 渠道的 401/403/429 已在 `dispatchUpstream` 内切换渠道，到不了这里；实际影响只有 siteA/siteB 的上游响应，以及所有租户的 5xx 由 503 改为 502（符合 §10「上游响应无法解析 502、不可达 503」）。

### W3.9 积分到期任务按用户隔离失败

- 文件：`billing.ts:790-814`（`expirePoints`）
- 在 `createSsoBilling` 闭包内新增 `const expiryFailedUntil = new Map<string, number>();`，`expirePoints` 改为：

```ts
async function expirePoints(limit = 50): Promise<{ expiredUsers: number; expiredPoints: string }> {
  const safeLimit = Math.max(1, Math.min(Math.floor(limit), 200));
  const now = Date.now();
  for (const [userId, until] of expiryFailedUntil) if (until <= now) expiryFailedUntil.delete(userId);
  const dueUsers = await sql`
    SELECT DISTINCT "userId"
    FROM "pointLots"
    WHERE "available" > 0 AND "expiresAt" IS NOT NULL AND "expiresAt" <= now()
    ORDER BY "userId" ASC
    LIMIT ${safeLimit + expiryFailedUntil.size}
  ` as { userId: string }[];
  let expiredUsers = 0;
  let totalExpired = 0n;
  for (const row of dueUsers.filter(item => !expiryFailedUntil.has(item.userId)).slice(0, safeLimit)) {
    try {
      const expired = await sql.begin(async tx => {
        const res = await tx`SELECT "ssoExpireUserAvailablePoints"(${row.userId}::uuid)::text AS "expired"` as { expired: string }[];
        return BigInt(res[0]?.expired ?? "0");
      });
      if (expired > 0n) {
        expiredUsers += 1;
        totalExpired += expired;
      }
    } catch (error) {
      // ACT: 单个用户失败时冷却 1 小时后重试，避免阻塞其他用户；冷却表只在进程内。
      expiryFailedUntil.set(row.userId, now + 60 * 60 * 1000);
      console.error("积分到期处理失败", { userId: row.userId, ...formatSafeErrorSummary(error) });
    }
  }
  return { expiredUsers, expiredPoints: totalExpired.toString() };
}
```

  `formatSafeErrorSummary` 从 `@/lib/responseFormat` 导入。
- 不变量：到期仍只由数据库函数在钱包行锁下执行；不吞掉写入失败（失败有日志、有重试）。

### W3.10 输入 token 估算按已声明的上下文窗口封顶

- 文件：`gateway.ts:532-548` 与 `942-952`
- `estimatePromptTokens` 增加第三个参数 `contextDeclared = false`：

```ts
function estimatePromptTokens(body: Record<string, unknown>, contextBudgetTokens = 32768, contextDeclared = false): number {
  // 原 delete 段不变
  const rawBytes = Buffer.byteLength(JSON.stringify(clone), "utf8");
  const estimate = hasRemoteMultimodalInput(clone.messages) ? Math.max(rawBytes, contextBudgetTokens) : Math.max(1, rawBytes);
  return Math.min(maxSafeInt32, contextDeclared ? Math.min(estimate, contextBudgetTokens) : estimate);
}
```

- 调用处：`let contextDeclared = false;`，在 `declaredCtx > 0` 分支内置为 `true`，然后调用 `estimatePromptTokens(body as Record<string, unknown>, contextBudget, contextDeclared)`。
- 不变量：只有管理员在 `modelPrices.specs` 显式声明 `contextWindow`/`context_window`/`maxInputTokens` 时才封顶；未声明时保持按字节数估算（字节数不小于 token 数，不会少扣）。

### W3 验证

```bash
bun run --cwd packages/identity typecheck
bun run --cwd apps/sso/server typecheck
bun run --cwd apps/sso/web typecheck
bun run --cwd apps/desktop/server typecheck
bun run build:cloudSso
bun run build:cloudSsoWeb
```

隔离环境手动检查：

1. 测试库只配置一个渠道，`baseUrl=http://127.0.0.1:9`（关闭端口，非生产允许 loopback），为测试模型定价并给测试用户充值：`POST /v1/chat/completions` 返回 503，`usage.state='failed'`，`holds.state='released'`，账本有 `release` 记录。此项同时确认 Bun 运行时实际产生的错误码命中 W3.1 白名单；若结果为 `unknown`，记录实际 `code` 并停止，不自行扩充白名单。
2. 请求体带 `service_tier` 的聊天请求返回 400，且没有创建预扣。
3. 在测试库把一条 `unknown` 记录（`sealedTask IS NULL`）分别用 `release`、`charge` 处置：账本分别新增 `release`（delta=预扣额）或 `settle`（delta=0）记录，`adminAudit` 新增记录；对同一记录再次处置返回 409 `usage_not_resolvable`。
4. 管理后台用量模块按 `unknown` 筛选，点击可处置行打开弹层，完成一次处置（浏览器验证，窄屏下为底部弹层）。
5. 流式断连（W3.3）与站点状态映射（W3.8）需要真实上游，隔离环境不具备时记为「未验证：缺少真实上游」。

---

## 5. W4：并发、性能与数据库索引

### W4.1 用客户端行共享锁替换按客户端的全局咨询锁

- 文件：`apps/sso/server/src/utils/sso/oidc.ts`、`apps/sso/server/src/utils/sso/admin.ts`
- `getClientFromSql`（163-173 行）增加可选参数：

```ts
async function getClientFromSql(sqlOrTx: SsoDatabase["sql"], clientId: string, lock?: "share"): Promise<OidcClientRecord | undefined> {
  if (!/^[A-Za-z0-9_.-]{1,128}$/.test(clientId)) return undefined;
  const rows = await (lock === "share"
    ? sqlOrTx`
        SELECT "clientId", "name", "clientType", "secretHash", "redirectUris", "postLogoutRedirectUris",
               "allowedTenants", "allowedScopes", "defaultAudience", "allowedAudiences", "requireConsent", "enabled"
        FROM "oidcClients"
        WHERE "clientId" = ${clientId}
        FOR SHARE
      `
    : sqlOrTx`
        SELECT "clientId", "name", "clientType", "secretHash", "redirectUris", "postLogoutRedirectUris",
               "allowedTenants", "allowedScopes", "defaultAudience", "allowedAudiences", "requireConsent", "enabled"
        FROM "oidcClients"
        WHERE "clientId" = ${clientId}
      `) as OidcClientRecord[];
  const row = rows[0];
  return row?.enabled ? enforceClientPolicy(row) : undefined;
}
```

- 替换点（删除咨询锁那一行，并让紧随其后的客户端读取带 `"share"`）：

| 位置 | 函数 | 改法 |
| --- | --- | --- |
| 393-394 | `issueAuthorizationCode` | 删除 `pg_advisory_xact_lock`；`getClientFromSql(tx, id, "share")` |
| 533-534 | `exchangeAuthorizationCode` | 同上 |
| 645-646 | `rotateRefreshToken` 预检事务 | 同上 |
| 698 | `rotateRefreshToken` upstreamCheck 事务 | 把咨询锁行替换为 `await getClientFromSql(tx, input.client.clientId, "share");` |
| 726-727 | `rotateRefreshToken` 最终事务 | 同 393 |
| 983-984 | `revokeRefreshToken` | 同 393 |

- 管理端 `admin.ts:1302`：

```ts
if (preParsedClient) {
  await tx`SELECT "clientId" FROM "oidcClients" WHERE "clientId" = ${preParsedClient.clientId} FOR UPDATE`;
}
```

  位置必须保持在 `ssoAdmin:write` 咨询锁之后、`verifyAdminActor(tx, session, true)` 之前。
- 死锁约束（必须写进代码注释）：令牌路径的顺序是客户端行 FOR SHARE → sessions → 授权码 → 刷新令牌；管理端修改客户端时必须在锁操作者用户行与会话行之前取得客户端行 FOR UPDATE，否则会与同一管理员 `sid` 的令牌刷新互相等待。新客户端（行不存在）由 `ssoAdmin:write` 串行化。
- 不变量：管理员轮换密钥或作废令牌（`UPDATE ... SET "invalidated" = true`）仍与进行中的令牌事务互斥；不同用户的令牌刷新不再互相串行。

### W4.2 抽出 `lockSessionGraph` / `lockUserGraph`

- 文件：`apps/sso/server/src/utils/sso/database.ts`，在 `assertHttpsOrLoopbackOrigin` 之后新增顶层导出：

```ts
// 固定加锁顺序：sessions → oidcAuthCodes → oidcRefreshTokens，各表按主键升序，调用方须已持有所需的用户行锁。
export async function lockSessionGraph(tx: SQL, sessionId: string): Promise<void> {
  await tx`SELECT "id" FROM "sessions" WHERE "id" = ${sessionId} FOR UPDATE`;
  await tx`SELECT "codeHash" FROM "oidcAuthCodes" WHERE "sessionId" = ${sessionId} ORDER BY "codeHash" ASC FOR UPDATE`;
  await tx`SELECT "tokenHash" FROM "oidcRefreshTokens" WHERE "sessionId" = ${sessionId} ORDER BY "tokenHash" ASC FOR UPDATE`;
}

export async function lockUserGraph(tx: SQL, userId: string): Promise<void> {
  await tx`SELECT "id" FROM "sessions" WHERE "userId" = ${userId}::uuid ORDER BY "id" ASC FOR UPDATE`;
  await tx`SELECT "codeHash" FROM "oidcAuthCodes" WHERE "userId" = ${userId}::uuid ORDER BY "codeHash" ASC FOR UPDATE`;
  await tx`SELECT "tokenHash" FROM "oidcRefreshTokens" WHERE "userId" = ${userId}::uuid ORDER BY "tokenHash" ASC FOR UPDATE`;
}
```

- 替换点：

| 文件:行 | 原代码 | 新代码 |
| --- | --- | --- |
| `oidc.ts:544-551` | session SELECT `FOR UPDATE OF s` + 两条锁 SELECT | `await lockSessionGraph(tx, lookup.sessionId);` + 原 session SELECT 去掉 `FOR UPDATE OF s` |
| `oidc.ts:659-666` | 三条锁 SELECT | `await lockSessionGraph(tx, lookup.sessionId);` |
| `oidc.ts:699-701` | 三条锁 SELECT | `await lockSessionGraph(tx, precheck.sessionId);` |
| `oidc.ts:739-755` | session SELECT `FOR UPDATE OF s` + 两条锁 SELECT | `await lockSessionGraph(tx, lookup.sessionId);` + 原 session SELECT 去掉 `FOR UPDATE OF s` |
| `oidc.ts:993-995` | 三条锁 SELECT | `await lockSessionGraph(tx, lookup.sessionId);` |
| `oidc.ts:1010-1012` | 三条锁 SELECT | `await lockSessionGraph(tx, sessionId);` |
| `database.ts:455-457` | 三条锁 SELECT | `await lockSessionGraph(tx, id);` |
| `codaProvider.ts:416-418` | 三条锁 SELECT | `await lockUserGraph(tx, user.id);` |
| `codaProvider.ts:483-485` | 三条锁 SELECT | `await lockUserGraph(tx, userId);` |
| `codaProvider.ts:552-554` | 三条锁 SELECT | `await lockUserGraph(tx, userId);` |
| `admin.ts:669-675` | sessions SELECT + 逐会话循环（N+1） | `await lockUserGraph(tx, userId);` |

  `oidc.ts`、`codaProvider.ts`、`admin.ts` 从 `@/utils/sso/database` 导入这两个函数。`issueAuthorizationCode`（406-411 行）只锁会话行，保持不变。
- 不变量：被替换的语句与原语句锁定的行集合和顺序完全一致；`admin.ts` 原逐会话循环改为按用户分组加锁，因为调用方已先锁 sessions 全集，不会产生新的死锁。重用撤销仍在同一事务内提交。

### W4.3 新增迁移 `m015SsoIndexes.sql`

- 新建 `apps/sso/server/src/migrations/m015SsoIndexes.sql`（迁移在 `database.ts:87-107` 的单个事务内执行，因此不能使用 `CONCURRENTLY`）：

```sql
CREATE INDEX IF NOT EXISTS "sessionsUserIdx" ON "sessions" ("userId");
CREATE INDEX IF NOT EXISTS "oidcAuthCodesUserIdx" ON "oidcAuthCodes" ("userId");
CREATE INDEX IF NOT EXISTS "oidcRefreshTokensUserIdx" ON "oidcRefreshTokens" ("userId");
CREATE INDEX IF NOT EXISTS "emailCodesActiveLookupIdx" ON "emailCodes" ("email", "purpose", "createdAt" DESC) WHERE "consumed" = false;
CREATE INDEX IF NOT EXISTS "usageOrphanRunningIdx" ON "usage" ("updatedAt" ASC) WHERE "state" = 'running' AND "sealedTask" IS NULL;
CREATE INDEX IF NOT EXISTS "holdsUserHeldIdx" ON "holds" ("userId") WHERE "state" = 'held';
CREATE INDEX IF NOT EXISTS "ordersUserPendingIdx" ON "orders" ("userId") WHERE "state" = 'pending';
```

- 文件名满足 `database.ts:37` 的 `/^m(\d{3})[A-Za-z0-9]+\.sql$/`；构建脚本会把 `migrations/*.sql` 拷入 `build/cloudSso/migrations/`，实施后核对构建产物中包含该文件。
- 不变量：只前进不回滚；不修改已发布迁移文件 m001-m014。

### W4.4 拆分 `dueForReconciliation` 查询以命中部分索引

- 文件：`billing.ts:688-722`
- 事务内的单条 OR 查询替换为两条：

```ts
const dueRows = await tx`
  SELECT * FROM "usage"
  WHERE "state" IN ('running', 'unknown') AND "sealedTask" IS NOT NULL AND "nextCheckAt" IS NOT NULL AND "nextCheckAt" <= now()
  ORDER BY "nextCheckAt" ASC
  LIMIT ${safeLimit}
  FOR UPDATE SKIP LOCKED
` as UsageRecord[];
const orphanRows = await tx`
  SELECT * FROM "usage"
  WHERE "state" = 'running' AND "sealedTask" IS NULL AND "updatedAt" <= now() - interval '3 minutes'
    AND ("nextCheckAt" IS NULL OR "nextCheckAt" <= now())
  ORDER BY "updatedAt" ASC
  LIMIT ${safeLimit}
  FOR UPDATE SKIP LOCKED
` as UsageRecord[];
const rows = [...dueRows, ...orphanRows]
  .sort((left, right) => (left.nextCheckAt ?? left.updatedAt).getTime() - (right.nextCheckAt ?? right.updatedAt).getTime())
  .slice(0, safeLimit);
```

  后续租约 UPDATE 逻辑不变。第一条命中已有的 `usageReconcileDueIdx`，第二条命中 W4.3 的 `usageOrphanRunningIdx`。
- 不变量：排序语义与原 `ORDER BY COALESCE("nextCheckAt", "updatedAt")` 一致；`SKIP LOCKED` 领取语义不变。

### W4.5 站点租户网关热路径：合并上游调用（不缓存）

**设计决定**：`/api/pricing` 与 `/api/user/self/groups` 的结果会经 `resolveModelMetadata` 过滤可用模型（`packages/identity/src/newApi.ts:253-264`，`coda_usable_groups` 与倍率 999 规则会剔除模型），属于授权输入。按规范 §5.4，这些结果**不缓存**；只做去重与并行，把每次请求约 5 次串行上游调用降为 4 次并行（约 1 个往返）。

1. `packages/identity/src/newApi.ts`：
   - 把 `resolveModelMetadata`（206 行起）中 `Promise.all([send("/api/pricing"...), send("/api/user/self/groups"...)])` 段抽成：

```ts
async function fetchModelMetadataSources(credentials: IdentityCredentials) {
  const [pricingResult, groupsResult] = await Promise.all([
    send("/api/pricing", { credentials }).catch(() => null),
    send("/api/user/self/groups", { credentials }).catch(() => null),
  ]);
  return { pricingResult, groupsResult };
}
```

   - `resolveModelMetadata` 签名改为 `(sources: Awaited<ReturnType<typeof fetchModelMetadataSources>>, userGroup: string | undefined, modelIds: readonly string[])`，函数体去掉原取数段、直接使用 `sources.pricingResult`、`sources.groupsResult`，其余逻辑与外层 `try/catch` 逐字不变。
   - `entitlement`（693-710 行）改为并行：

```ts
async entitlement(credentials) {
  const [selfReply, modelsReply, sources] = await Promise.all([
    request("/api/user/self", { credentials }),
    request("/api/user/models", { credentials }),
    fetchModelMetadataSources(credentials),
  ]);
  return buildEntitlement(parse(selfSchema, selfReply.data), parse(userModelsSchema, modelsReply.data), sources);
},
```

     其中 `buildEntitlement(self, models, sources)` 为新内部函数，内容即原 696-709 行（`modelIds` 去重、`resolveModelMetadata(sources, self.group, modelIds)`、组装 `SiteEntitlement`）。
   - 新增方法：

```ts
async entitlementWithProfile(credentials) {
  const [selfReply, modelsReply, sources] = await Promise.all([
    request("/api/user/self", { credentials }),
    request("/api/user/models", { credentials }),
    fetchModelMetadataSources(credentials),
  ]);
  return {
    profile: profile(selfReply.data),
    entitlement: await buildEntitlement(parse(selfSchema, selfReply.data), parse(userModelsSchema, modelsReply.data), sources),
  };
},
```

   - `readCatalog`（711 行起）改为 `const sources = await fetchModelMetadataSources(credentials); const resolved = await resolveModelMetadata(sources, undefined, [...new Set(models)]);`。
2. `packages/identity/src/types.ts:110` 之后为 `IdentityProvider` 增加可选方法：

```ts
entitlementWithProfile?(credentials: IdentityCredentials): Promise<{ profile: IdentityProfile; entitlement: SiteEntitlement }>;
```

3. `packages/identity/src/service.ts` 的 `authenticateStoredSession(id)` 增加选项 `options: { verifyProfile?: boolean } = {}`：
   - 记忆键由 `id` 改为 `` `${id}:${options.verifyProfile === false ? "skipProfile" : "profile"}` ``（`checks` Map 的 get/set/delete 三处一起改）。
   - `verifyProfile === false` 时跳过 `provider.profile(...)` 与 `sameIdentity`，直接 `return { ...session };`，刷新逻辑与 401 删除会话逻辑不变。
   - 返回对象（138 行）签名同步。
4. `apps/sso/server/src/utils/sso/identity.ts`：
   - 把 `entitlement()` 中站点分支（233-271 行）抽成 `function shapeSiteEntitlement(entry: SsoSites["sites"][number], raw: SiteEntitlement): SiteEntitlement`，原 `entitlement()` 调用它，行为不变。
   - 新增并导出：

```ts
async function authorizeSiteAccess(claims: OidcAccessTokenClaims): Promise<{ session: IdentitySession & { tenant: TenantId }; entitlement: SiteEntitlement }> {
  const entry = sites.sites.find(item => item.id === claims.tenant);
  if (!entry) throw Object.assign(new Error("登录站点未配置，请重新登录"), { status: 401 });
  if (!entry.identityProvider.entitlementWithProfile) {
    const session = await authenticateAccessSession(claims);
    return { session, entitlement: await entitlement(session) };
  }
  const stored = await serviceByIssuer(entry.origin).authenticateStoredSession(claims.sid, { verifyProfile: false });
  if (stored.userId !== claims.sub || resolveTenantByIssuer(stored.profile.issuer) !== claims.tenant) {
    throw Object.assign(new Error("登录已失效，请重新登录"), { status: 401 });
  }
  let live: { profile: IdentityProfile; entitlement: SiteEntitlement };
  try {
    live = await entry.identityProvider.entitlementWithProfile(stored.credentials);
  } catch (error) {
    if ((error as { status?: number })?.status === 401) await store.deleteSession(claims.sid);
    throw error;
  }
  if (live.profile.issuer !== stored.profile.issuer || live.profile.subject !== stored.profile.subject) {
    await store.deleteSession(claims.sid);
    throw Object.assign(new Error("登录身份不一致，请重新登录"), { status: 401 });
  }
  return { session: { ...stored, profile: live.profile, tenant: claims.tenant }, entitlement: shapeSiteEntitlement(entry, live.entitlement) };
}
```

5. `gateway.ts`：
   - `resolveSiteTarget`（664-691 行）：把 `authenticateAccessSession` + `entitlement` 两步替换为 `const { session, entitlement: ent } = await identity.authorizeSiteAccess(claims);`，401 映射与 `model_not_entitled` 判定保持不变。
   - `listModels`（726-737 行）：`claims.tenant !== "coda"` 时同样改用 `authorizeSiteAccess`；coda 分支不变。
- 不变量：每个站点请求仍实时校验站点会话（`/api/user/self`）、用户状态与模型列表（`/api/user/models`）；会话失效（401）时仍删除本地会话；issuer 与 subject 不一致时拒绝；`CODA_SITE_*_MODELS` 声明交集规则不变。

### W4.6 签名材料短缓存（JWKS、`KeyObject`、签名私钥）

1. `packages/identity/src/oidc.ts`：
   - 导入增加 `type KeyObject`：`import { ..., type KeyObject } from "node:crypto";`。
   - 新增模块级缓存：

```ts
const keyObjectCacheLimit = 16;
const publicKeyObjects = new Map<string, KeyObject>();
const privateKeyObjects = new Map<string, KeyObject>();

function cachedKeyObject(cache: Map<string, KeyObject>, id: string, create: () => KeyObject): KeyObject {
  const hit = cache.get(id);
  if (hit) return hit;
  const created = create();
  if (cache.size >= keyObjectCacheLimit) {
    const oldest = cache.keys().next().value;
    if (oldest !== undefined) cache.delete(oldest);
  }
  cache.set(id, created);
  return created;
}
```

   - 158 行改为 `const key = cachedKeyObject(privateKeyObjects, \`${privateJwk.kid}.${privateJwk.x}.${privateJwk.y}\`, () => createPrivateKey({ key: privateJwk, format: "jwk" }));`。
   - 224 行中的 `createPublicKey({ key: jwk, format: "jwk" })` 改为 `cachedKeyObject(publicKeyObjects, \`${jwk.kid}.${jwk.x}.${jwk.y}\`, () => createPublicKey({ key: jwk, format: "jwk" }))`。
2. `apps/sso/server/src/utils/sso/oidc.ts`（导入 `readJwtKid` 与 `type OidcPublicJwk`）：

```ts
const jwksCacheTtlMs = 30_000;
const jwksRefreshCooldownMs = 5_000;
let jwksCache: { keys: OidcPublicJwk[]; expiresAtMs: number; loadedAtMs: number } | undefined;
let jwksLoading: Promise<OidcPublicJwk[]> | undefined;

function loadVerificationKeys(force: boolean): Promise<OidcPublicJwk[]> {
  if (!force && jwksCache && jwksCache.expiresAtMs > Date.now()) return Promise.resolve(jwksCache.keys);
  if (jwksLoading) return jwksLoading;
  const loading = database.publicJwks().then(keys => {
    jwksCache = { keys, expiresAtMs: Date.now() + jwksCacheTtlMs, loadedAtMs: Date.now() };
    return keys;
  }).finally(() => {
    if (jwksLoading === loading) jwksLoading = undefined;
  });
  jwksLoading = loading;
  return loading;
}

// 只有令牌 kid 不在缓存中、且距上次加载超过冷却时间时才强制刷新，防止无效令牌放大数据库读取。
async function keysForToken(token: string): Promise<OidcPublicJwk[]> {
  const keys = await loadVerificationKeys(false);
  const kid = readJwtKid(token);
  if (!kid || keys.some(key => key.kid === kid)) return keys;
  if (jwksCache && Date.now() - jwksCache.loadedAtMs < jwksRefreshCooldownMs) return keys;
  return loadVerificationKeys(true);
}
```

   `verifyAccessToken`（868 行）与 `verifyIdTokenHint`（1035 行）中的 `await database.publicJwks()` 改为 `await keysForToken(token)` / `await keysForToken(idTokenHint)`。`/oidc/jwks` 路由仍直接读库，不改。
3. `apps/sso/server/src/utils/sso/database.ts:247-264`（`activeSigningKey`）：

```ts
let signingKeyCache: { value: { kid: string; publicJwk: OidcPublicJwk; privateJwk: OidcPrivateJwk }; expiresAtMs: number } | undefined;

async function activeSigningKey() {
  if (signingKeyCache && signingKeyCache.expiresAtMs > Date.now()) return signingKeyCache.value;
  // 原查询与 unseal 不变，得到 value
  signingKeyCache = { value, expiresAtMs: Date.now() + 30_000 };
  return value;
}
```

   `activateStagedSigningKey`（287-299 行）在 `sql.begin(...)` 完成后加 `signingKeyCache = undefined;`。
- `ACT:` 注释写在缓存定义处：「签名材料进程内缓存 30 秒；密钥轮换须先发布新公钥、至少 60 秒后再启用（当前仓库没有调用方）；多实例时改为共享失效通知」。
- 不变量：缓存只包含公钥、`KeyObject` 与签名私钥，**不缓存** sid、用户状态、客户端配置或权益；验签算法与 kid 锁定不变；`publicJwks()` 的 10 分钟宽限窗口不变。

### W4.7 `verifyAccessToken` 实时校验合并查询

- 文件：`oidc.ts:878-944`
- 把 `getClient` 与会话、刷新族的三次串行查询改为两次并行：

```ts
const familyId = claims.familyId ?? null;
const [client, rows] = await Promise.all([
  getClient(claims.azp),
  sql`
    SELECT s."revoked", s."expiresAt", s."tenant", s."sealed", s."userId",
           u."status", u."tenant" AS "userTenant", u."authVersion",
           (${familyId}::uuid IS NULL OR EXISTS (
             SELECT 1 FROM "oidcRefreshTokens" rt
             WHERE rt."familyId" = ${familyId}::uuid
               AND rt."clientId" = ${claims.azp}
               AND rt."userId" = s."userId"
               AND rt."sessionId" = s."id"
               AND rt."tenant" = ${claims.tenant}
               AND rt."state" = 'active'
               AND rt."invalidated" = false
               AND rt."idleExpiresAt" > now()
               AND rt."absoluteExpiresAt" > now()
           )) AS "familyActive"
    FROM "sessions" s JOIN "users" u ON u."id" = s."userId"
    WHERE s."id" = ${claims.sid} AND s."userId" = ${claims.sub}::uuid
  ` as { revoked: boolean; expiresAt: Date; tenant: TenantId; sealed: string; userId: string; status: string; userTenant: TenantId; authVersion: string; familyActive: boolean }[],
]);
```

  客户端校验（880-887 行）、会话校验（903-922 行）、`offline_access` 必须带 `familyId`（923-925 行）逐条保留；原刷新族查询（926-944 行）改为 `if (claims.familyId && !row.familyActive) throw new OidcError("invalid_token", "登录会话已失效", 401, "Bearer");`。
- 不变量：每个请求仍实时查库；判定条件与原实现逐项等价。

### W4.8 删除预扣前多余的幂等预查

- 文件：`billing.ts:247-251`
- 删除 `const preExisting = await getUsageByRequest(...)` 及其 `if` 块。两条事务路径（254-276 行站点、278-408 行 coda）内部都已在 `FOR UPDATE` 下重复检查，幂等语义不变。

### W4.9 权益读取不再执行带写锁的到期函数

- 文件：`identity.ts:190-192`
- 删除 `await database.sql\`SELECT "ssoExpireUserAvailablePoints"(...)\`;`，`walletRows` 查询改为只读计算：

```ts
database.sql`
  SELECT GREATEST(0, w."balance" - COALESCE((
    SELECT SUM(pl."available") FROM "pointLots" pl
    WHERE pl."userId" = w."userId" AND pl."available" > 0 AND pl."expiresAt" IS NOT NULL AND pl."expiresAt" <= now()
  ), 0))::text AS "balance"
  FROM "wallets" w
  WHERE w."userId" = ${session.userId}::uuid
` as Promise<{ balance: string }[]>,
```

- 范围：只改 `identity.entitlement`（`/account/entitlement` 与 `/v1/models` 使用）；`routes/sso/account/wallet.ts:11` 需要账本与余额一致展示，保留到期调用。
- 不变量：展示余额等于“到期清理后的余额”；实际到期仍由后台任务与写路径在钱包行锁下执行。

### W4 验证

```bash
bun run --cwd packages/identity typecheck
bun run --cwd apps/sso/server typecheck
bun run --cwd apps/desktop/server typecheck
bun run build:cloudSso
```

隔离环境手动检查：

1. 新库启动后 `SELECT "name" FROM "schemaMigrations" ORDER BY "id"` 末项为 `m015SsoIndexes`；`\di` 中可见 W4.3 的 7 个索引；`build/cloudSso/migrations/` 中有该文件。
2. `EXPLAIN` W4.4 的两条查询：分别使用 `usageReconcileDueIdx` 与 `usageOrphanRunningIdx`（数据量过小导致规划器选顺序扫描时，记录实际计划，不视为失败）。
3. 桌面客户端授权码 + PKCE 换取令牌、刷新轮换、重放旧刷新令牌返回 400 后网关访问返回 401：行为与改动前一致。
4. 两个不同测试用户并行刷新令牌均成功。
5. 站点租户（W4.5）需要真实站点测试账号，不具备时记为「未验证：缺少站点账号」。

---

## 6. W5：错误卫生、BFF JWKS 冷却与规范对齐

### W5.1 `/v1` 错误码白名单

- 文件：`app.ts:120-129`（`/v1` 分支）
- 替换 `code` 计算：

```ts
const rawCode = (cause as { code?: unknown })?.code;
const fallbackCode = status === 402 ? "insufficient_points" : status === 401 ? "invalid_api_key" : status === 429 ? "rate_limited" : status >= 500 ? "server_error" : "request_error";
const code = typeof rawCode === "string" && /^[a-z][a-z0-9_]{2,63}$/.test(rawCode) ? rawCode : fallbackCode;
```

- 依据：网关自定义错误码都是小写蛇形（`no_available_channel`、`upstream_redirect_rejected`、`media_origin_not_allowed` 等），PostgreSQL 错误码（如 `23505`）与 Node/Bun 错误码（如 `ECONNREFUSED`、`ERR_POSTGRES_*`）不匹配，会被替换为兜底码。
- 不变量：5xx 文案仍为「服务暂时不可用，请稍后再试」；日志仍只输出 `formatSafeErrorSummary`。

### W5.2 音乐授权回调不再静默吞错

- 文件：`apps/sso/server/src/routes/sso/music/connection/callback.ts:41`
- `} catch {}` 改为：

```ts
} catch (error) {
  if (((error as { status?: number })?.status ?? 500) >= 500) {
    console.error("音乐授权回调处理失败", formatSafeErrorSummary(error));
  }
}
```

  导入 `import { formatSafeErrorSummary } from "@/lib/responseFormat";`。对外响应（纯文本、400、安全头）不变；4xx（state 失效等预期情况）不记日志。

### W5.3 工作台 BFF：JWKS 强制刷新加 kid 判定与冷却

- 文件：`apps/lite/server/src/utils/cloud/identity.ts:99-135`
- 新增并替换两个验签函数：

```ts
const jwksForcedRefreshCooldownMs = 30_000;
let lastForcedJwksAt = 0;

async function keysForToken(token: string): Promise<OidcPublicJwk[]> {
  const keys = await loadJwks(false);
  const kid = readJwtKid(token);
  if (!kid || keys.some(key => key.kid === kid) || Date.now() - lastForcedJwksAt < jwksForcedRefreshCooldownMs) return keys;
  lastForcedJwksAt = Date.now();
  return loadJwks(true);
}

async function verifyWorkbenchJwt(token: string, audience: "codaWorkbench" | "codaGateway" = "codaWorkbench") {
  return verifyEs256Jwt({ token, keys: await keysForToken(token), issuer: oidcIssuer, audience, expectedTyp: "at+jwt" });
}

async function verifyWorkbenchIdToken(token: string, expectedNonce: string) {
  return verifyEs256Jwt({ token, keys: await keysForToken(token), issuer: oidcIssuer, audience: "codaWorkbench", expectedTyp: "JWT", expectedNonce });
}
```

  `readJwtKid` 从 `@coda/identity/oidc` 导入（P0.2）。
- 范围说明：工作台业务冻结，本条只改身份验签的密钥加载，不改业务逻辑；`apps/desktop/server/src/utils/desktop/account.ts` 不在本次范围。
- 不变量：验签参数（issuer、audience、typ、nonce）不变；写请求仍走 `/oidc/introspect` 实时核验。

### W5.4 钱包地址对齐 `/sso/wallet`

- `apps/sso/server/src/utils/sso/identity.ts:229-230`：`manageUrl` 改为 `` `${sites.ssoOrigin}/sso/` ``，`rechargeUrl` 改为 `` `${sites.ssoOrigin}/sso/wallet` ``。
- `apps/sso/server/src/utils/sso/pay.ts:350`：`returnUrl` 改为 `` `${originUrl.origin}/sso/wallet?order=${order.id}` ``。
- 依据：`apps/sso/web/src/router.ts:29` 已识别 `/sso/wallet`，`walletPanel.vue:337` 读取 `order` 参数；旧地址 `/sso/?tab=wallet&order=` 的兼容跳转（`app.vue:201-204`）保留，已创建订单中保存的旧 `checkoutUrl` 继续可用。

### W5.5 同步 `docs/cloudSso.md`

实施完成后按下表修订（只改所列段落，其余不动）：

| 章节 | 修订内容 |
| --- | --- |
| §4.1 | 增加：「Turnstile 必须同时已配置并已启用才视为可用；未启用时注册、注册发码与找回密码返回 403。登录失败达到阈值时：Turnstile 可用则要求人机验证并延迟，不可用则只渐进延迟（最长 5 秒），不返回 429。TOTP 与恢复码按用户累计失败，15 分钟内 5 次后暂停第二步验证 15 分钟。」 |
| §5.3 | 末尾增加：「签名材料（公钥 JWKS、`KeyObject`、签名私钥）进程内缓存不超过 30 秒，遇到未知 kid 时在冷却后强制刷新；不缓存会话、用户、客户端或权益状态。」 |
| §5.4 | 增加：「站点租户每个网关请求并行读取 `/api/user/self`、`/api/user/models`、`/api/pricing`、`/api/user/self/groups`，后两者参与模型过滤，不缓存。」 |
| §6 | 调用流程第 2 条后增加：「流式请求中客户端断开时，网关继续读取上游至结束，以上游权威 usage 结算。」第 3 条后增加：「同步文本、图片、语音结果未知时保持预扣，`reconcileReason` 为 `sync_dispatch_unknown`、`sync_upstream_5xx`、`sync_stream_incomplete`、`sync_response_invalid` 之一；结果未知且不在自动对账中的记录由管理员人工处置（释放或按预扣扣费），处置写入 `adminAudit`。」 |
| §7 | 渠道切换条目补充：「连接被拒、DNS 失败、TLS 校验失败、白名单或私网拦截、渠道配置或密钥解封失败视为未受理，切换到下一渠道；全部未受理时全额释放预扣。」新增：「聊天请求只转发标准字段白名单；`service_tier`、`extra_body`、`modalities`、`audio`、`web_search_options`、`prediction` 返回 400；图片与语音请求的 `service_tier`、`extra_body` 返回 400。上游 401/403/429 分别映射为 401 `invalid_api_key`、403 `upstream_forbidden`、429 `rate_limited`，其他 4xx 为 400 `upstream_rejected`，5xx 为 502 `upstream_error`。」 |
| §8.1 | 增加：「每个用户同时最多 5 个未过期的待支付订单，超出返回 429 `too_many_pending_orders`；支付通知按来源 IP 300 次/分钟单独限流。」 |
| §9 | ACT 条目改为：「首期单实例部署，限流按用途分桶、进程内有界计数，满额时淘汰最早条目；IPv6 按 /64 聚合；以后多实例时改为 PostgreSQL 或共享缓存。」令牌存储条目改为：「令牌只存 SHA-256 哈希；验证码与恢复码存以数据密钥按用途派生的 HMAC-SHA256（`h1:` 前缀），兼容校验旧哈希。」 |
| §10 | 增加：「429 响应带 `Retry-After`。`/v1` 错误码只透传小写蛇形网关错误码，其他一律使用兜底码。管理与 TOTP 接口只接受 SSO 页面 Cookie 会话，Bearer 令牌返回 403 `cookie_session_required`。」 |
| §11 | 「用量」模块说明改为：「审阅调用计量；可按状态筛选，结果未知且不在自动对账中的记录可人工处置。」 |
| §17.1 | 「`migrations/m001Initial.sql` 至 `m013P4WalletLockOrder.sql`」改为「`m001Initial.sql` 至 `m015SsoIndexes.sql`」。 |
| §18 | 按实际执行结果追加本次验证范围与未验证边界，不把未执行的项写成已通过。 |

### W5 验证

```bash
bun run --cwd apps/sso/server typecheck
bun run --cwd apps/desktop/server typecheck
bun run build:cloudSso
bun run --cwd apps/desktop/server build
```

隔离环境手动检查：

1. `GET /api/sso/account/entitlement`（Coda Cookie 会话）返回的 `rechargeUrl` 为 `${origin}/sso/wallet`。
2. 新创建订单的 `checkoutUrl` 中 `return_url` 指向 `/sso/wallet?order=`；浏览器打开旧地址 `/sso/?tab=wallet&order=<id>` 仍跳转到钱包。
3. 工作台 BFF 的 JWKS 冷却需要运行 cloud 模式工作台；不具备条件时记为「未验证」。

---

## 7. 不在本次范围

- 多实例共享限流与在途合并（保持 `ACT:` 单实例约定）。
- DPoP 发送方绑定（规范 §5.4 既定的后续升级）。
- EZpay 回调 `type` 与下单支付方式不一致时判为 `disputed` 的策略调整（审查发现 26）：需要产品确认是否允许收银台更换支付方式，本次不改。
- 图片与语音请求体的完整字段白名单：规范 §6 允许 `metadata`、`options` 透传，本次只拒绝顶层 `service_tier`、`extra_body`。
- `apps/desktop/server/src/utils/desktop/account.ts` 的 JWKS 加载逻辑。
- 自动按时间释放或扣费“未知”预扣：上游可能已经计费，只提供人工处置出口。

## 8. 最终验收

1. 全仓类型检查与受影响构建（各执行一次，如实记录结果）：

```bash
bun run --cwd apps/sso/server routes
bun run typecheck
bun run build:cloudSso
bun run build:cloudSsoWeb
bun run --cwd apps/desktop/server build
```

2. `git status` 中新增文件只有 `apps/sso/server/src/utils/sso/rateLimit.ts`、`apps/sso/server/src/migrations/m015SsoIndexes.sql`，以及本文和 `docs/cloudSso.md` 的修改；没有任何测试或自检文件；`apps/sso/server/src/router.ts` 无变化。
3. 汇总各工作流手动检查结果：逐项写明已验证、未验证及原因，不以类型检查代替功能验证。
4. 按 `AGENTS.md`“本地测试与桌面落地”执行：本次修改了 `packages/identity` 与 `apps/desktop/server`（桌面端复用），完成后执行桌面 APP 构建、安装与启动流程（macOS 使用 `bun run build:desktop`，构建时设置 `CODA_DESKTOP_ACCOUNT_ORIGIN=https://auth.codabot.app`）。确认有其他会话在同一工作树实时修改时暂不执行，并如实说明。不部署、不修改生产 SSO 及其数据库。
