import { randomBytes } from "node:crypto";
import express from "express";
import { resolve } from "node:path";
import type { Request, Response, NextFunction } from "express";
import { readFile } from "@coda/file";
import { parseTrustedProxies } from "@coda/server-kit/net";
import buildRoute from "@/core";
import { errorFromCause, formatSafeErrorSummary } from "@/lib/responseFormat";
import { languageRequest } from "@/lib/i18n";
import { initialize, isPayNotifyPath } from "@/utils/sso";
import { OidcError } from "@/utils/sso/oidc";

const apiCsp = [
  "default-src 'none'",
  "script-src 'self'",
  "script-src-attr 'none'",
  "style-src 'self' 'unsafe-inline'",
  "img-src 'self' data:",
  "font-src 'self'",
  "connect-src 'self'",
  "frame-ancestors 'none'",
  "object-src 'none'",
  "base-uri 'none'",
  "form-action 'self'",
].join("; ");

function buildHtmlCsp(
  pageCaptcha: { provider: "turnstile" | "cap"; capOrigin: string | null; trustedCapOrigin: string | null },
  nonce: string,
): string {
  if (pageCaptcha.trustedCapOrigin) {
    const capOrigin = pageCaptcha.trustedCapOrigin;
    return [
      "default-src 'none'",
      `script-src 'self' 'nonce-${nonce}' 'wasm-unsafe-eval' ${capOrigin} https://challenges.cloudflare.com`,
      "script-src-attr 'none'",
      "worker-src blob:",
      "style-src 'self' 'unsafe-inline'",
      "img-src 'self' data:",
      "font-src 'self'",
      `connect-src 'self' ${capOrigin} https://challenges.cloudflare.com`,
      "frame-src 'self' https://challenges.cloudflare.com",
      "frame-ancestors 'none'",
      "object-src 'none'",
      "base-uri 'none'",
      "form-action 'self'",
    ].join("; ");
  }
  return [
    "default-src 'none'",
    "script-src 'self' https://challenges.cloudflare.com",
    "script-src-attr 'none'",
    "style-src 'self' 'unsafe-inline'",
    "img-src 'self' data:",
    "font-src 'self'",
    "connect-src 'self' https://challenges.cloudflare.com",
    "frame-src https://challenges.cloudflare.com",
    "frame-ancestors 'none'",
    "object-src 'none'",
    "base-uri 'none'",
    "form-action 'self'",
  ].join("; ");
}

export async function createApp({
  appVersion = "",
  ssoWebRoot,
  env = process.env,
}: {
  appVersion?: string;
  ssoWebRoot?: string;
  env?: NodeJS.ProcessEnv;
} = {}) {
  const app = express();
  app.disable("x-powered-by");
  app.set("trust proxy", parseTrustedProxies(env.CODA_SSO_TRUSTED_PROXIES, "CODA_SSO_TRUSTED_PROXIES"));
  app.locals.appVersion = appVersion;
  const runtime = await initialize(app, env);
  app.use(languageRequest);
  app.use((_req, res, next) => {
    res.set({
      "Content-Security-Policy": apiCsp,
      "X-Frame-Options": "DENY",
      "X-Content-Type-Options": "nosniff",
      "Referrer-Policy": "strict-origin-when-cross-origin",
      "Permissions-Policy": "camera=(), microphone=(), geolocation=(), payment=(), usb=()",
      ...(new URL(runtime.sites.ssoOrigin).protocol === "https:"
        ? { "Strict-Transport-Security": "max-age=31536000" }
        : {}),
    });
    next();
  });
  app.use("/oidc", express.urlencoded({ extended: false, limit: "64kb" }), express.json({ limit: "64kb" }), runtime.oidcMiddleware);
  app.use("/api/sso/pay/ezpay/notify", (req, res, next) => {
    if (req.method === "POST" && !req.is("application/x-www-form-urlencoded")) {
      next();
      return;
    }
    express.urlencoded({ extended: false, limit: "32kb", parameterLimit: 30 })(req, res, next);
  });
  app.use("/api/sso/pay/alipay/notify", express.urlencoded({ extended: false, limit: "64kb", parameterLimit: 60 }));
  // 微信支付与 Stripe 须按原始字节验签，不能先解析成对象。
  app.use(["/api/sso/pay/wechat/notify", "/api/sso/pay/stripe/webhook"], express.raw({ type: "application/json", limit: "256kb" }));
  app.use("/api/sso", (req, res, next) => {
    const lowerSubPath = req.path.toLowerCase().replace(/\/+$/, "") || "/";
    if (isPayNotifyPath(lowerSubPath)) {
      next();
      return;
    }
    express.json({ limit: "1mb" })(req, res, next);
  }, runtime.ssoMiddleware);

  if (process.env.NODE_ENV === "dev") await buildRoute();
  const { default: routes } = await import("@/router");
  routes(app);

  if (ssoWebRoot) {
    app.use("/sso/assets", express.static(resolve(ssoWebRoot, "assets"), { dotfiles: "deny", immutable: true, maxAge: "1y" }));
    const indexPath = resolve(ssoWebRoot, "index.html");
    let indexTemplatePromise: Promise<string> | null = null;
    const readIndexTemplate = () => {
      if (!indexTemplatePromise) {
        indexTemplatePromise = readFile(indexPath, "utf8").catch(cause => {
          indexTemplatePromise = null;
          throw cause;
        });
      }
      return indexTemplatePromise;
    };
    const sendIndex: express.RequestHandler = async (_req, res, next) => {
      try {
        const [template, pageCaptcha] = await Promise.all([
          readIndexTemplate(),
          runtime.turnstile.activePageProvider(),
        ]);
        const nonce = randomBytes(16).toString("base64");
        const preconnectOrigin = pageCaptcha.provider === "cap" && pageCaptcha.capOrigin
          ? pageCaptcha.capOrigin
          : "https://challenges.cloudflare.com";
        const capBootstrapScript = pageCaptcha.trustedCapOrigin
          ? `\n    <script nonce="${nonce}">window.CAP_CSP_ORIGIN=${JSON.stringify(pageCaptcha.trustedCapOrigin)};window.CAP_SCRIPT_NONCE=${JSON.stringify(nonce)};</script>`
          : "";
        const headInjection = `<link rel="preconnect" href="${preconnectOrigin}" />${capBootstrapScript}\n  `;
        res.set({
          "Cache-Control": "no-store",
          "Content-Security-Policy": buildHtmlCsp(pageCaptcha, nonce),
        });
        res.type("html").send(template.replace("</head>", () => `${headInjection}</head>`));
      } catch (cause) {
        next(cause);
      }
    };
    // 账户中心总览直接在域名根路径提供，不跳转；子页面仍在 /sso/ 下。
    app.get("/", sendIndex);
    app.get("/sso", sendIndex);
    app.get("/sso/*splat", sendIndex);
  }

  app.use((cause: unknown, req: Request, res: Response, next: NextFunction) => {
    if (res.headersSent) return next(cause);
    const lowerReqPath = req.path.toLowerCase().replace(/\/+$/, "") || "/";
    const retryAfter = (cause as { retryAfterSeconds?: unknown })?.retryAfterSeconds;
    const rawCauseStatus = (cause as { status?: unknown })?.status;
    if (typeof retryAfter === "number" && Number.isSafeInteger(retryAfter) && retryAfter > 0) {
      res.set("Retry-After", String(retryAfter));
    } else if (rawCauseStatus === 429) {
      res.set("Retry-After", "60");
    }
    if (lowerReqPath === "/oidc" || lowerReqPath.startsWith("/oidc/")) {
      if (cause instanceof OidcError) {
        if (cause.status === 401) {
          const scheme = cause.scheme ?? (cause.oauthError === "invalid_client" ? "Basic" : "Bearer");
          res.set("WWW-Authenticate", scheme === "Basic" ? 'Basic realm="oidc"' : "Bearer");
        }
        res.status(cause.status).json({ error: cause.oauthError, error_description: cause.message });
        return;
      }
      if (
        lowerReqPath === "/oidc/token" &&
        req.method === "POST" &&
        (req.body as { grant_type?: unknown } | undefined)?.grant_type === "refresh_token" &&
        (cause as { refreshUnconsumed?: unknown })?.refreshUnconsumed === true
      ) {
        res.set("X-Coda-Refresh-Unconsumed", "1");
      }
      const status = (cause as { status?: number })?.status ?? 500;
      if (status >= 500) {
        console.error("OIDC 请求失败", req.method, req.path, formatSafeErrorSummary(cause));
        res.status(status).json({ error: "server_error", error_description: "服务暂时不可用，请稍后再试" });
        return;
      }
      res.status(status).json({
        error: status === 401 ? "invalid_token" : status === 429 ? "temporarily_unavailable" : "invalid_request",
        error_description: (cause as Error)?.message || "请求无效",
      });
      return;
    }
    if (lowerReqPath.startsWith("/api/sso/") && isPayNotifyPath(lowerReqPath.slice("/api/sso".length))) {
      const rawStatus = typeof (cause as { status?: unknown })?.status === "number" ? (cause as { status: number }).status : 500;
      const status = rawStatus >= 400 && rawStatus < 600 ? rawStatus : 500;
      const rawType = typeof (cause as { type?: unknown })?.type === "string" ? (cause as { type: string }).type : "";
      const reason =
        status === 429
          ? "rate_limited"
          : rawType === "entity.too.large"
            ? "payload_too_large"
            : rawType === "parameters.too.many"
              ? "too_many_parameters"
              : status >= 500
                ? "internal_error"
                : "middleware_rejected";
      const candidateOrderId =
        (req.body && typeof req.body === "object" && !Array.isArray(req.body)
          ? (req.body as Record<string, unknown>).out_trade_no
          : undefined) ??
        (req.query && typeof req.query === "object" && !Array.isArray(req.query)
          ? (req.query as Record<string, unknown>).out_trade_no
          : undefined);
      void (async () => {
        if (!res.locals.paymentNotificationAudited) {
          try {
            await runtime.payments.auditRejectedNotification({
              ip: req.ip || "unknown",
              method: req.method,
              reason,
              orderId: candidateOrderId,
            });
            res.locals.paymentNotificationAudited = true;
          } catch (auditErr) {
            console.error("支付回调审计写入失败", req.method, req.path, formatSafeErrorSummary(auditErr));
          }
        }
        if (status >= 500) {
          console.error("支付回调处理失败", req.method, req.path, formatSafeErrorSummary(cause));
        }
        if (!res.headersSent) {
          res.status(status).type("text/plain").send("fail");
        }
      })();
      return;
    }
    const body = errorFromCause(cause);
    if (body.code >= 500) {
      console.error("SSO 请求失败", req.method, req.path, formatSafeErrorSummary(cause));
      body.message = "服务暂时不可用，请稍后再试";
      body.data = null;
    }
    res.status(body.code).json(body);
  });

  return app;
}
