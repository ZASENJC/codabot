import { timingSafeEqual } from "node:crypto";
import type { Request, Response } from "express";
import { createOidcRandom, createPkcePair } from "@coda/identity/oidc";
import type { SiteId } from "@coda/identity/types";
import { formatSafeErrorSummary } from "@/lib/responseFormat";
import type { SsoDatabase } from "@/utils/sso/database";
import type { createSsoHttp } from "@/utils/sso/http";
import type { createSsoIdentity } from "@/utils/sso/identity";

const flowTtlMs = 10 * 60 * 1000;
const flowAad = "federationFlow";
// 只属于登录页本身的参数，不带回授权端点。
const pageOnlyKeys = ["mode", "logout_ticket", "federation_error"];
const callbackLimits: Record<string, number> = { state: 512, code: 2048, iss: 512, error: 128, error_description: 1024 };

type Flow = { tenant: SiteId; state: string; nonce: string; verifier: string; returnQuery: string; issuedAtMs: number };
type FederationError = "cancelled" | "expired" | "rejected" | "failed";

function sameValue(left: string, right: string) {
  const a = Buffer.from(left, "utf8");
  const b = Buffer.from(right, "utf8");
  return a.length === b.length && timingSafeEqual(a, b);
}

// 未知参数忽略，已知参数必须是不超长的单值字符串。
function readCallbackQuery(query: Request["query"]): Record<string, string> | undefined {
  const result: Record<string, string> = {};
  for (const [key, value] of Object.entries(query)) {
    const limit = callbackLimits[key];
    if (limit === undefined) continue;
    if (typeof value !== "string" || value.length > limit) return undefined;
    result[key] = value;
  }
  return result;
}

// 站点跳转登录：发起时把 state、nonce、PKCE verifier 与登录页查询串密封进浏览器 Cookie，回调时一次性核销。
export function createSsoFederation({ database, identity, http, ssoOrigin }: {
  database: SsoDatabase;
  identity: ReturnType<typeof createSsoIdentity>;
  http: ReturnType<typeof createSsoHttp>;
  ssoOrigin: string;
}) {
  const redirectUri = `${ssoOrigin}/api/sso/sites/federation/callback`;

  async function start(res: Response, tenant: SiteId, returnQuery: string) {
    const state = createOidcRandom();
    const nonce = createOidcRandom();
    const pkce = createPkcePair();
    const authorizationUrl = await identity.federatedAuthorizationUrl(tenant, { state, nonce, codeChallenge: pkce.challenge, redirectUri });
    const flow: Flow = { tenant, state, nonce, verifier: pkce.verifier, returnQuery, issuedAtMs: Date.now() };
    // ACT: 每个浏览器同时只保留一个跳转登录流程，多个标签页并发发起时只有最后一个能完成。
    http.setFederationFlow(res, database.seal(flow, flowAad), flowTtlMs);
    return { authorizationUrl };
  }

  function takeFlow(req: Request, res: Response): Flow | undefined {
    const sealed = http.takeFederationFlow(req, res);
    if (!sealed) return undefined;
    try {
      const flow = database.unseal<Flow>(sealed, flowAad);
      return Date.now() - flow.issuedAtMs <= flowTtlMs ? flow : undefined;
    } catch {
      return undefined;
    }
  }

  // 成功且登录页带着未完成的授权请求时回到授权端点；失败回登录页并带上错误码，其余回账户中心。
  function continuation(flow: Flow | undefined, error?: FederationError) {
    const params = new URLSearchParams(flow?.returnQuery ?? "");
    for (const key of pageOnlyKeys) params.delete(key);
    if (error) {
      if (flow) params.set("tenant_hint", flow.tenant);
      params.set("federation_error", error);
      return `${ssoOrigin}/sso?${params}`;
    }
    if (!params.get("client_id")) return `${ssoOrigin}/`;
    // 账号已在站点完成选择，继续授权时去掉 select_account。
    const prompt = params.get("prompt")?.split(/\s+/).filter(item => item && item !== "select_account").join(" ");
    if (prompt) params.set("prompt", prompt);
    else params.delete("prompt");
    return `${ssoOrigin}/oidc/authorize?${params}`;
  }

  // 总是返回重定向地址；上游错误只以固定错误码回到登录页，不透传上游文案。
  async function callback(req: Request, res: Response): Promise<string> {
    const flow = takeFlow(req, res);
    const query = readCallbackQuery(req.query);
    if (!flow || !query?.state || !sameValue(query.state, flow.state)) return continuation(flow, "expired");
    if (query.error) return continuation(flow, query.error === "access_denied" ? "cancelled" : "failed");
    if (!query.code || !/^[\x21-\x7e]+$/.test(query.code)) return continuation(flow, "failed");
    try {
      const result = await identity.federatedLogin(flow.tenant, {
        code: query.code,
        codeVerifier: flow.verifier,
        nonce: flow.nonce,
        redirectUri,
        ...(query.iss !== undefined ? { iss: query.iss } : {}),
      });
      if (result.kind !== "authenticated") return continuation(flow, "failed");
      http.replyLogin(res, result);
      return continuation(flow);
    } catch (error) {
      const status = (error as { status?: number })?.status ?? 500;
      if (status >= 500) console.error("站点跳转登录失败", formatSafeErrorSummary(error));
      return continuation(flow, status === 400 ? "expired" : status === 401 ? "rejected" : "failed");
    }
  }

  return { start, callback };
}
