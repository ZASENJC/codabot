import type { Application, Request, RequestHandler } from "express";
import { formatSafeErrorSummary } from "@/lib/responseFormat";
import { createSsoDatabase } from "@/utils/sso/database";
import { readRelayRoute } from "@/utils/sso/relayRoute";
import { createSsoSites } from "@coda/sso-data/sites";
import { createSsoMailer } from "@/utils/sso/mail";
import { createSsoTurnstile } from "@/utils/sso/turnstile";
import { createCodaIdentityProvider, runWithClientIp } from "@/utils/sso/codaProvider";
import { createSsoIdentity } from "@/utils/sso/identity";
import type { SsoAuthenticatedSession } from "@/utils/sso/identity";
import { createSsoHttp } from "@/utils/sso/http";
import { createSsoFederation } from "@/utils/sso/federation";
import { createSsoOidc } from "@/utils/sso/oidc";
import type { OidcClientRecord } from "@/utils/sso/oidc";
import { createSsoBilling } from "@coda/sso-data/billing";
import { createSsoMusicPartner } from "@/utils/sso/musicPartner";
import { createSsoPayments } from "@/utils/sso/pay";
import { createSsoAdmin } from "@/utils/sso/admin";
import { createAdminTelemetry } from "@/utils/sso/adminTelemetry";
import { createSiteRebates } from "@/utils/sso/siteRebates";
import { normalizeClientIp } from "@coda/server-kit/net";
import { createWindowCounter } from "@coda/server-kit/rateLimit";

export async function initialize(app: Application, env = process.env) {
  const sites = createSsoSites(env);
  const database = await createSsoDatabase({
    databaseUrl: env.CODA_SSO_DATABASE_URL ?? "",
    secret: env.CODA_SSO_SECRET ?? "",
    ssoOrigin: sites.ssoOrigin,
  });

  try {
    // ACT: 进程内单实例配额；工作台 BFF 单 IP 超过 3000 次/分钟时需改为可信出口豁免或共享限流。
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
    } as const;

    const limiters = {
      publicIp: createWindowCounter({ windowMs: 60_000, maxEntries: 20_000 }),
      account: createWindowCounter({ windowMs: 60_000, maxEntries: 20_000 }),
      totp: createWindowCounter({ windowMs: 60_000, maxEntries: 10_000 }),
      payNotify: createWindowCounter({ windowMs: 60_000, maxEntries: 2_000 }),
      userWrite: createWindowCounter({ windowMs: 60_000, maxEntries: 20_000 }),
      oidcIp: createWindowCounter({ windowMs: 60_000, maxEntries: 20_000 }),
      oidcClient: createWindowCounter({ windowMs: 60_000, maxEntries: 1_000 }),
    };

    const mailer = createSsoMailer(database);
    const turnstile = createSsoTurnstile(database, sites.ssoOrigin);
    const codaProvider = createCodaIdentityProvider({
      database,
      issuer: `${sites.ssoOrigin}/oidc`,
      mailer,
      turnstile,
      bootstrapAdminEmail: env.CODA_SSO_BOOTSTRAP_ADMIN_EMAIL,
    });
    const identity = createSsoIdentity({ database, sites, codaProvider });
    const siteRebates = createSiteRebates({
      database,
      codaProvider,
      turnstile,
      registrationEnabled: async () => (await codaProvider.options()).registration,
    });
    const http = createSsoHttp(identity, sites.ssoOrigin);
    const federation = createSsoFederation({ database, identity, http, ssoOrigin: sites.ssoOrigin });
    const oidc = createSsoOidc({ database, ssoOrigin: sites.ssoOrigin, identity });
    const billing = createSsoBilling(database);
    const musicPartner = createSsoMusicPartner({ database, identity, sites, env });
    const payments = createSsoPayments({ database, ssoOrigin: sites.ssoOrigin });
    const admin = createSsoAdmin({ database, sites, payments, billing, siteRebates });
    const adminTelemetry = createAdminTelemetry({ database, env });

    const publicSsoPaths = new Set([
      "GET /status",
      "GET /sites/list",
      "POST /sites/federation/start",
      "GET /sites/federation/callback",
      "GET /auth/options",
      "POST /auth/login",
      "POST /auth/verify",
      "POST /auth/register",
      "POST /auth/sendcode",
      "POST /auth/sendresetcode",
      "POST /auth/resetpassword",
      "GET /music/connection/callback",
      "GET /music/public",
      "GET /pay/ezpay/notify",
      "POST /pay/ezpay/notify",
      "POST /pay/alipay/notify",
      "POST /pay/wechat/notify",
      "POST /pay/stripe/webhook",
    ]);

    const isCookieOnlyPath = (lowerPath: string) =>
      lowerPath === "/admin" ||
      lowerPath.startsWith("/admin/") ||
      lowerPath === "/oidc" ||
      lowerPath.startsWith("/oidc/") ||
      lowerPath === "/account/password" ||
      lowerPath === "/account/totp" ||
      lowerPath.startsWith("/account/totp/") ||
      lowerPath === "/account/passkey" ||
      lowerPath.startsWith("/account/passkey/") ||
      lowerPath === "/account/siterebate" ||
      lowerPath.startsWith("/account/siterebate/");

    function checkAccountRateLimit(req: Request, lowerPath: string) {
      const body = (req.body ?? {}) as Record<string, unknown>;
      const username = typeof body.username === "string" ? body.username.trim().toLowerCase().slice(0, 256) : undefined;
      const email = typeof body.email === "string" ? body.email.trim().toLowerCase().slice(0, 256) : undefined;
      const accountKey = username || email || http.tryReadToken(req, true);
      if (accountKey) limiters.account.hit(`${lowerPath}:${accountKey}`, rateQuotas.accountPerPath);
    }

    const ssoMiddleware: RequestHandler = (req, res, next) => {
      runWithClientIp(req.ip || "unknown", () => {
        try {
          http.assertHost(req);
          res.set({ "Cache-Control": "no-store", Pragma: "no-cache", "X-Content-Type-Options": "nosniff" });
          const ip = normalizeClientIp(req.ip);
          const lowerPath = req.path.toLowerCase().replace(/\/+$/, "") || "/";
          const key = `${req.method} ${lowerPath}`;
          if (isPayNotifyPath(lowerPath)) {
            limiters.payNotify.hit(ip, rateQuotas.payNotifyPerIp);
            next();
            return;
          }
          const isPublic = publicSsoPaths.has(key);
          const isWrite = !["GET", "HEAD", "OPTIONS"].includes(req.method);
          if (isWrite) http.assertOrigin(req);
          if (isPublic && lowerPath !== "/status") {
            limiters.publicIp.hit(`${ip}:${lowerPath}`, rateQuotas.publicIpPerPath);
            // /auth/login 账号级防暴力由 codaProvider 内部（Turnstile + 渐进延迟）处理，不在密码校验前按目标邮箱返回 429 造成他人锁号。
            if (req.method === "POST" && lowerPath !== "/auth/login") checkAccountRateLimit(req, lowerPath);
          }
          const isTotpPath =
            lowerPath === "/account/password" ||
            lowerPath === "/account/totp" ||
            lowerPath.startsWith("/account/totp/") ||
            lowerPath === "/account/passkey" ||
            lowerPath.startsWith("/account/passkey/") ||
            lowerPath === "/account/siterebate/createcoda" ||
            lowerPath === "/account/siterebate/bindcoda";
          if (isTotpPath) limiters.totp.hit(`ip:${ip}:${lowerPath}`, rateQuotas.totpPerPath);
          if (isPublic || key === "POST /auth/logout") {
            next();
            return;
          }
          const finishAuth = (authenticated: SsoAuthenticatedSession) => {
            if (isTotpPath) limiters.totp.hit(`user:${authenticated.userId}:${lowerPath}`, rateQuotas.totpPerPath);
            if (isWrite) limiters.userWrite.hit(authenticated.userId, rateQuotas.userWrite);
            if (key === "POST /pay/create") limiters.userWrite.hit(`pay:${authenticated.userId}`, rateQuotas.payCreate);
            res.locals.identity = authenticated;
            next();
          };
          const authHeader = req.get("authorization");
          if (authHeader !== undefined && authHeader.trim() !== "") {
            if (isCookieOnlyPath(lowerPath)) {
              throw Object.assign(new Error("该操作仅允许在 SSO 页面登录会话中执行"), { status: 403, code: "cookie_session_required" });
            }
            const bearerMatch = /^Bearer\s+(.+)$/i.exec(authHeader.trim());
            if (!bearerMatch?.[1]) {
              throw Object.assign(new Error("认证头格式无效"), { status: 401 });
            }
            const token = bearerMatch[1].trim();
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

    const oidcMiddleware: RequestHandler = (req, res, next) => {
      try {
        http.assertHost(req);
        res.set({ "Cache-Control": "no-store", Pragma: "no-cache", "X-Content-Type-Options": "nosniff" });
        if (!["GET", "HEAD", "OPTIONS"].includes(req.method)) {
          const originHeader = req.get("origin");
          if (originHeader !== undefined || req.get("sec-fetch-site") === "cross-site") {
            if (originHeader !== sites.ssoOrigin || req.get("sec-fetch-site") === "cross-site") {
              throw Object.assign(new Error("请求来源无效"), { status: 403 });
            }
          }
        }
        const lowerPath = req.path.toLowerCase().replace(/\/+$/, "") || "/";
        if (lowerPath === "/token" || lowerPath === "/revoke" || lowerPath === "/introspect") {
          const ip = normalizeClientIp(req.ip);
          if (/^Basic\s+/i.test(req.get("authorization") ?? "")) {
            limiters.oidcIp.hit(`basic:${ip}:${lowerPath}`, rateQuotas.oidcBasicPerPath);
          } else {
            limiters.oidcIp.hit(`${ip}:${lowerPath}`, rateQuotas.oidcPublicPerPath);
          }
        }
        next();
      } catch (error) {
        next(error);
      }
    };

    function limitOidcClient(client: OidcClientRecord, path: "/token" | "/revoke" | "/introspect") {
      // 公开客户端（codaDesktop）由全部用户共用，只按 IP 限流，不按客户端计数。
      if (client.clientType !== "confidential") return;
      const max = path === "/introspect" ? rateQuotas.oidcClientIntrospect : path === "/token" ? rateQuotas.oidcClientToken : rateQuotas.oidcClientRevoke;
      limiters.oidcClient.hit(`${client.clientId}:${path}`, max);
    }

    const backgroundTasks: { name: string; run: () => Promise<unknown> }[] = [
      { name: "oidcCleanup", run: () => oidc.cleanup() },
      { name: "musicPartnerCleanup", run: () => musicPartner.cleanup() },
      { name: "paymentReconcile", run: () => payments.reconcilePendingOrders() },
      { name: "pointExpiry", run: () => billing.expirePoints() },
      { name: "pricingSync", run: () => admin.runPricingSyncIfDue() },
      { name: "siteRebate", run: () => siteRebates.reconcilePendingSiteRebates() },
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

    const runtime = {
      sites,
      database,
      relayRoute: () => readRelayRoute(database.sql),
      mailer,
      turnstile,
      codaProvider,
      identity,
      http,
      federation,
      oidc,
      billing,
      musicPartner,
      payments,
      admin,
      adminTelemetry,
      siteRebates,
      ssoMiddleware,
      oidcMiddleware,
      limitOidcClient,
      close: async () => {
        clearInterval(timer);
        await payments.stopReconcileLoop();
        await Promise.allSettled([...runningTasks.values()]);
        await musicPartner.stop();
        for (const limiter of Object.values(limiters)) limiter.close();
        await database.close();
      },
    };
    app.locals.ssoRuntime = runtime;
    return runtime;
  } catch (error) {
    await database.close();
    throw error;
  }
}

export type SsoRuntime = Awaited<ReturnType<typeof initialize>>;

// 支付渠道的异步通知与 Webhook 地址：不校验页面来源，按 IP 单独限流，由各自的签名验签。
export const payNotifyPaths = ["/pay/ezpay/notify", "/pay/alipay/notify", "/pay/wechat/notify", "/pay/stripe/webhook"] as const;

export function isPayNotifyPath(lowerPath: string): boolean {
  return (payNotifyPaths as readonly string[]).includes(lowerPath);
}

// 表单通知只接受扁平的字符串参数，避免嵌套对象或超长字段进入验签。
export function flatParams(source: unknown): Record<string, string> | null {
  if (!source || typeof source !== "object" || Array.isArray(source)) return null;
  const entries = Object.entries(source as Record<string, unknown>);
  if (entries.length === 0 || entries.length > 60) return null;
  const out: Record<string, string> = {};
  for (const [key, value] of entries) {
    if (key.length === 0 || key.length > 64) return null;
    if (typeof value !== "string" || value.length > 4096) return null;
    out[key] = value;
  }
  return out;
}

// 微信支付与 Stripe 按原始报文验签，app.ts 对这两个地址以 Buffer 读取请求体。
export function rawBodyText(req: Request): string | null {
  return Buffer.isBuffer(req.body) && req.body.length > 0 ? req.body.toString("utf8") : null;
}

export function runtime(req: Request): SsoRuntime {
  const value = req.app.locals.ssoRuntime as SsoRuntime | undefined;
  if (!value) throw Object.assign(new Error("SSO 服务未初始化"), { status: 503 });
  return value;
}

export function session(req: Request): SsoAuthenticatedSession {
  const current = req.res?.locals.identity as SsoAuthenticatedSession | undefined;
  if (!current) throw Object.assign(new Error("请先登录"), { status: 401 });
  return current;
}
