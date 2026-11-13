import express from "express";
import type { Request, Response, NextFunction } from "express";
import { formatSafeErrorSummary } from "@coda/server-kit/response";
import { normalizeClientIp, parseTrustedProxies } from "@coda/server-kit/net";
import { bindRequestConcurrencySlot, createConcurrencyLimiter, createWindowCounter, holdConcurrencySlot } from "@coda/server-kit/rateLimit";
import { createSsoDatabase } from "@coda/sso-data/database";
import { createSsoSites } from "@coda/sso-data/sites";
import { createSessionAccess } from "@coda/sso-data/identity";
import { createAccessTokenVerifier } from "@coda/sso-data/accessToken";
import { createSsoBilling } from "@coda/sso-data/billing";
import buildRoute from "./core";
import { createGateway, type Gateway } from "./utils/gateway";

// 网关独立进程：以最小权限角色连接 SSO 已初始化的 PostgreSQL，令牌、会话与积分账本都逐请求实时查库，不经 SSO 进程转发。
export async function createApp(env = process.env) {
  const sites = createSsoSites(env);
  const database = await createSsoDatabase({
    databaseUrl: env.CODA_GATEWAY_DATABASE_URL ?? "",
    secret: env.CODA_SSO_SECRET ?? "",
    ssoOrigin: sites.ssoOrigin,
    poolMax: parsePoolMax(env.CODA_GATEWAY_DATABASE_POOL_MAX),
  });

  try {
    await assertLeastPrivilege(database.sql);
    // ACT: 进程内单实例配额；网关多实例部署时改为共享限流。
    // concurrentPerUser 限制同一用户同时在处理的 /v1 请求（含流式响应），突发时先挡在查库与上游之前。
    const rateQuotas = { floodPerIp: 3000, authFailurePerIp: 600, perUser: 300, concurrentPerUser: 16 } as const;
    const inFlight = createConcurrencyLimiter();
    const limiters = {
      ip: createWindowCounter({ windowMs: 60_000, maxEntries: 20_000 }),
      authFailure: createWindowCounter({ windowMs: 60_000, maxEntries: 20_000 }),
      user: createWindowCounter({ windowMs: 60_000, maxEntries: 20_000 }),
    };
    const issuer = `${sites.ssoOrigin}/oidc`;
    const gateway = createGateway({
      database,
      sites,
      env,
      identity: createSessionAccess({ database, sites, codaIssuer: issuer }),
      oidc: createAccessTokenVerifier({ database, issuer }),
      billing: createSsoBilling(database),
      rateLimit: {
        beforeAuth: ip => limiters.authFailure.assertBelow(ip, rateQuotas.authFailurePerIp),
        authFailed: ip => { limiters.authFailure.add(ip, rateQuotas.authFailurePerIp); },
        authenticated: sub => limiters.user.hit(sub, rateQuotas.perUser),
      },
    });

    const app = express();
    app.disable("x-powered-by");
    app.set("trust proxy", parseTrustedProxies(env.CODA_SSO_TRUSTED_PROXIES, "CODA_SSO_TRUSTED_PROXIES"));
    const requestGateway = withRequestSlots(gateway);
    app.locals.codaGateway = requestGateway;

    const gatewayHost = new URL(sites.gatewayOrigin).host.toLowerCase();
    // 专用网关的所有入口共用安全链，不能依赖 Express 对 /v1 挂载路径的匹配。
    // Caddy 按解码后路径路由、Express 保留转义路径时，编码斜杠也必须先鉴权。
    app.use((req, res, next) => {
      res.set({
        "Content-Security-Policy": "default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
        "X-Frame-Options": "DENY",
        "X-Content-Type-Options": "nosniff",
        "Referrer-Policy": "no-referrer",
        "Permissions-Policy": "camera=(), microphone=(), geolocation=(), payment=(), usb=()",
        "Cache-Control": "no-store",
        Pragma: "no-cache",
      });
      if (sites.gatewayOrigin.startsWith("https:")) {
        res.set("Strict-Transport-Security", "max-age=31536000");
      }
      try {
        if (req.get("host")?.toLowerCase() !== gatewayHost) {
          throw Object.assign(new Error("访问地址不匹配"), { status: 403 });
        }
        const originHeader = req.get("origin");
        if (originHeader !== undefined || req.get("sec-fetch-site") === "cross-site") {
          if (originHeader !== sites.gatewayOrigin || req.get("sec-fetch-site") === "cross-site") {
            throw Object.assign(new Error("请求来源无效"), { status: 403, code: "invalid_origin" });
          }
        }
        limiters.ip.hit(normalizeClientIp(req.ip), rateQuotas.floodPerIp);
      } catch (error) {
        next(error);
        return;
      }
      gateway.authenticateRequest(req).then(claims => {
        let release: () => void;
        try {
          release = inFlight.acquire(claims.sub, rateQuotas.concurrentPerUser);
        } catch (error) {
          next(error);
          return;
        }
        // 鉴权期间客户端可能已经断开；此时 close 不会再次触发，必须在绑定时立即释放，不能进入处理器。
        const slot = bindRequestConcurrencySlot(req, res, release);
        if (slot.ended) return;
        next();
      }).catch(next);
    }, express.json({ limit: "40mb" }));

    if (process.env.NODE_ENV === "dev") await buildRoute();
    const { default: routes } = await import("./router");
    routes(app);
    app.use((_req, _res, next) => {
      next(Object.assign(new Error("接口不存在"), { status: 404, code: "not_found" }));
    });

    app.use((cause: unknown, req: Request, res: Response, next: NextFunction) => {
      if (res.headersSent) return next(cause);
      const retryAfter = (cause as { retryAfterSeconds?: unknown })?.retryAfterSeconds;
      if (typeof retryAfter === "number" && Number.isSafeInteger(retryAfter) && retryAfter > 0) {
        res.set("Retry-After", String(retryAfter));
      } else if ((cause as { status?: unknown })?.status === 429) {
        res.set("Retry-After", "60");
      }
      handleGatewayError(cause, req, res);
    });

    return { app, gateway: requestGateway };
  } catch (error) {
    await database.close();
    throw error;
  }
}

// 处理器在整段异步处理（含上游取消与结算）期间持有用户并发槽位；客户端中途断开时槽位延后释放，
// 不能用“断开后立刻重发”绕过并发上限。鉴权中间件负责绑定与释放，模型列表路由另行持有。
function withRequestSlots(gateway: Gateway): Gateway {
  const wrap = <Args extends [Request, Response, ...unknown[]]>(handler: (...args: Args) => Promise<void>) =>
    async (...args: Args): Promise<void> => {
      await holdConcurrencySlot(args[1], () => handler(...args));
    };
  return {
    ...gateway,
    handleChatCompletions: wrap(gateway.handleChatCompletions),
    handleResponses: wrap(gateway.handleResponses),
    handleEmbeddings: wrap(gateway.handleEmbeddings),
    handleImageGenerations: wrap(gateway.handleImageGenerations),
    handleImageEdits: wrap(gateway.handleImageEdits),
    handleAudioSpeech: wrap(gateway.handleAudioSpeech),
    handleSeedAudioCreate: wrap(gateway.handleSeedAudioCreate),
    handleSeedAudioStatus: wrap(gateway.handleSeedAudioStatus),
    submitMusicTask: wrap(gateway.submitMusicTask),
    getMusicRequestStatus: wrap(gateway.getMusicRequestStatus),
    submitAsyncMediaTask: wrap(gateway.submitAsyncMediaTask),
    queryAsyncMediaTask: wrap(gateway.queryAsyncMediaTask),
    getRequest: wrap(gateway.getRequest),
    getDownloadPolicy: wrap(gateway.getDownloadPolicy),
  };
}

// 连接角色能读到 SSO 的签名私钥、密码、TOTP、恢复码、客户端密钥或渠道 accessToken（含超级用户与表所有者）时拒绝启动，
// 避免网关被攻破后拿到签发任意令牌的能力。授权见迁移 m023GatewayRole。
async function assertLeastPrivilege(sql: Awaited<ReturnType<typeof createSsoDatabase>>["sql"]) {
  const rows = await sql`
    SELECT current_user AS "role",
           has_column_privilege('"signingKeys"', 'sealedPrivateJwk', 'SELECT')
             OR has_column_privilege('"users"', 'passwordHash', 'SELECT')
             OR has_column_privilege('"users"', 'sealedTotpSecret', 'SELECT')
             OR has_column_privilege('"users"', 'sealedPasskey', 'SELECT')
             OR has_column_privilege('"users"', 'recoveryCodeHashes', 'SELECT')
             OR has_column_privilege('"oidcClients"', 'secretHash', 'SELECT')
             OR has_column_privilege('"channels"', 'sealedAccessToken', 'SELECT')
             OR has_table_privilege('"ssoConfig"', 'SELECT') AS "overPrivileged"
  ` as { role: string; overPrivileged: boolean }[];
  if (rows[0]?.overPrivileged !== false) {
    throw new Error(`网关数据库角色 ${rows[0]?.role ?? "未知"} 权限过大，请改用 SSO 迁移创建的 codaGateway 角色连接（CODA_GATEWAY_DATABASE_URL）`);
  }
}

// 网关每个请求要实时核验与预扣，连接池是突发时的首个瓶颈；默认 20，须小于 PostgreSQL max_connections 减去 SSO 占用。
function parsePoolMax(raw: string | undefined): number {
  if (!raw?.trim()) return 20;
  const value = Number(raw);
  if (!Number.isSafeInteger(value) || value < 2 || value > 200) throw new Error("CODA_GATEWAY_DATABASE_POOL_MAX 必须是 2 到 200 的整数");
  return value;
}

// /v1 错误按 OpenAI 兼容格式返回。
function handleGatewayError(cause: unknown, req: Request, res: Response): void {
  const status = (cause as { status?: number })?.status ?? 500;
  const rawCode = (cause as { code?: unknown })?.code;
  const noCharge = status < 500 && (cause as { noCharge?: unknown })?.noCharge === true;
  const fallbackCode = status === 402 ? "insufficient_points" : status === 401 ? "invalid_api_key" : status === 429 ? "rate_limited" : status >= 500 ? "server_error" : "request_error";
  const code = typeof rawCode === "string" && /^[a-z][a-z0-9_]{2,63}$/.test(rawCode) ? rawCode : fallbackCode;
  const message = status >= 500 ? "服务暂时不可用，请稍后再试" : ((cause as Error)?.message || "请求失败");
  if (status >= 500) console.error("网关请求失败", req.method, req.path, {
    ...formatSafeErrorSummary(cause),
    ...(res.locals.gatewayRequestId ? { requestId: res.locals.gatewayRequestId } : {}),
  });
  if (noCharge) res.set("X-Coda-No-Charge", "true");
  res.status(status).json({
    error: {
      type: status >= 500 ? "server_error" : "invalid_request_error",
      code,
      message,
      ...(noCharge ? { no_charge: true } : {}),
    },
  });
}
