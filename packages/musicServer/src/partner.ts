import { z } from "zod";
import { readResponseTextLimited } from "@coda/identity/oidc";
import type { IdentitySession, SiteId } from "@coda/identity/types";
import type { MusicIdentity } from "./identity";

type Options = { method?: string; body?: unknown | Uint8Array; contentType?: string; requestId?: string; signal?: AbortSignal };

const account = "/api/partner/coda/v1";
const maxResponseBytes = 2 * 1024 * 1024;

const fail = (message: string, status = 503, code?: string) =>
  Object.assign(new Error(message), { status, ...(code ? { code } : {}) });

const statusDataSchema = z.object({
  configured: z.boolean(),
  connected: z.boolean(),
  expiresAt: z.number().int().positive().optional(),
});

const startDataSchema = z.object({
  authorizationUrl: z.string().url(),
});

const disconnectDataSchema = z.object({
  scope: z.literal("session"),
});

const envelopeSchema = <T extends z.ZodTypeAny>(dataSchema: T) =>
  z.object({
    code: z.number().int(),
    data: dataSchema.nullable().optional(),
    message: z.string().optional(),
    errorCode: z.string().optional(),
  });

function parseHistoryPath(path: string, method: string): { canonicalPath: string; isHead: boolean } {
  if (!path.startsWith("/") || path.includes("#") || /[\\\r\n]/.test(path)) {
    throw fail("不支持的音乐请求", 400);
  }
  let url: URL;
  try {
    url = new URL(path, "https://local.invalid");
  } catch {
    throw fail("不支持的音乐请求", 400);
  }
  if (
    url.origin !== "https://local.invalid" ||
    url.pathname !== path.split("?")[0] ||
    /%2f|%5c/i.test(url.pathname) ||
    url.pathname.includes("..")
  ) {
    throw fail("不支持的音乐请求", 400);
  }

  if (
    url.pathname === "/music/v1/tasks" ||
    url.pathname === `${account}/source-uploads` ||
    /^\/api\/partner\/coda\/v1\/source-uploads\/[A-Za-z0-9_-]+(?:\/content)?$/.test(url.pathname) ||
    url.pathname === `${account}/works` ||
    /^\/api\/partner\/coda\/v1\/works\/[A-Za-z0-9_-]+$/.test(url.pathname)
  ) {
    throw fail("音乐生成与素材上传已迁移至统一网关，当前旧接口已停用", 501);
  }

  if (method !== "GET" && method !== "HEAD") {
    throw fail("不支持的音乐请求", 400);
  }

  if (/^\/music\/v1\/tasks\/[A-Za-z0-9_-]+(?:\/artifacts)?$/.test(url.pathname)) {
    if (url.search !== "") throw fail("不支持的音乐请求", 400);
    return { canonicalPath: url.pathname, isHead: method === "HEAD" };
  }

  if (url.pathname === `${account}/tasks`) {
    const params = Array.from(url.searchParams.entries());
    const requestId = url.searchParams.get("idempotency_key") ?? "";
    if (params.length !== 1 || params[0]?.[0] !== "idempotency_key" || !/^[A-Za-z0-9_.:-]{1,256}$/.test(requestId)
      || url.search !== `?idempotency_key=${encodeURIComponent(requestId)}`) {
      throw fail("不支持的音乐请求", 400);
    }
    return {
      canonicalPath: `${account}/tasks?idempotency_key=${encodeURIComponent(requestId)}`,
      isHead: method === "HEAD",
    };
  }

  throw fail("不支持的音乐请求", 400);
}

function parsePublicKind(path: string, method: string): "catalog" | "settings" {
  if (method !== "GET" || !path.startsWith("/") || path.includes("?") || path.includes("#") || /[\\\r\n]/.test(path)) {
    throw fail("不支持的音乐请求", 400);
  }
  if (path === `${account}/catalog`) return "catalog";
  if (path === `${account}/settings/public`) return "settings";
  throw fail("不支持的音乐请求", 400);
}

function buildSafeResponseHeaders(upstream: Headers): Headers {
  const headers = new Headers();
  const contentType = upstream.get("content-type");
  if (contentType && contentType.length <= 200) {
    headers.set("Content-Type", contentType);
  }
  for (const name of ["retry-after", "x-partner-no-charge"]) {
    const value = upstream.get(name);
    if (value && value.length < 100) headers.set(name, value);
  }
  return headers;
}

export function createMusicPartner(identity: MusicIdentity) {
  function resolveSiteTenant(session: Pick<IdentitySession, "profile">): SiteId | null {
    const tenant = identity.sessionTenant(session);
    return tenant === "siteA" || tenant === "siteB" ? tenant : null;
  }

  async function currentSession(session: IdentitySession, requireIntrospect = false): Promise<IdentitySession> {
    if (!session.credentials.refreshToken) {
      identity.sessionTenant(session);
      return session;
    }
    const live = await identity.authenticateStoredSession(session.id, { requireIntrospect });
    if (
      live.userId !== session.userId ||
      live.profile.issuer !== session.profile.issuer ||
      live.profile.subject !== session.profile.subject ||
      identity.sessionTenant(live) !== identity.sessionTenant(session)
    ) {
      throw fail("登录身份已失效，请重新登录", 401);
    }
    return live;
  }

  async function callSsoEnvelope<T extends z.ZodTypeAny>(
    session: IdentitySession,
    endpointPath: string,
    method: "GET" | "POST",
    schema: T,
    options: { requireIntrospect?: boolean; body?: Record<string, unknown>; signal?: AbortSignal } = {},
  ): Promise<z.infer<T>> {
    const live = await currentSession(session, options.requireIntrospect ?? method !== "GET");
    const headers = new Headers({
      Authorization: `Bearer ${live.credentials.accessToken}`,
      Accept: "application/json",
    });
    if (method === "POST") {
      headers.set("Origin", identity.ssoOrigin);
      headers.set("Content-Type", "application/json");
    }
    let response: Response;
    try {
      response = await identity.fetchRequest(`${identity.ssoOrigin}${endpointPath}`, {
        method,
        headers,
        body: method === "POST" ? JSON.stringify(options.body ?? {}) : undefined,
        redirect: "error",
        ...(options.signal ? { signal: options.signal } : {}),
      });
    } catch {
      throw fail("音乐服务暂时不可用，请稍后再试", 503);
    }
    const raw = await readResponseTextLimited(response, maxResponseBytes);
    let parsed: z.infer<ReturnType<typeof envelopeSchema<T>>>;
    try {
      parsed = envelopeSchema(schema).parse(JSON.parse(raw));
    } catch {
      throw fail("音乐服务响应无效", 502);
    }
    if (!response.ok || parsed.code !== 200 || !parsed.data) {
      const status = response.status >= 400 ? response.status : parsed.code >= 400 ? parsed.code : 502;
      const code = parsed.errorCode ?? (status === 409 ? "MUSIC_CONNECTION_REQUIRED" : undefined);
      throw fail(parsed.message || (status === 409 ? "请重新连接音乐服务" : "音乐服务暂时不可用，请稍后再试"), status, code);
    }
    return parsed.data;
  }

  async function disconnectSession(session: IdentitySession): Promise<void> {
    await callSsoEnvelope(
      session,
      "/api/sso/music/connection/disconnect",
      "POST",
      disconnectDataSchema,
      { requireIntrospect: true },
    );
  }

  return {
    configured: (session: Pick<IdentitySession, "profile">) => resolveSiteTenant(session) !== null,
    async status(session: IdentitySession) {
      const live = await currentSession(session, false);
      if (!resolveSiteTenant(live)) {
        return { configured: false, connected: false };
      }
      return callSsoEnvelope(
        live,
        "/api/sso/music/connection/status",
        "GET",
        statusDataSchema,
        { requireIntrospect: false },
      );
    },
    async start(session: IdentitySession) {
      const live = await currentSession(session, true);
      if (!resolveSiteTenant(live)) {
        throw fail("音乐服务尚未配置", 503);
      }
      return callSsoEnvelope(
        live,
        "/api/sso/music/connection/start",
        "POST",
        startDataSchema,
        { requireIntrospect: true },
      );
    },
    async disconnect(session: IdentitySession) {
      const live = await currentSession(session, true);
      if (!resolveSiteTenant(live)) {
        return;
      }
      await disconnectSession(live);
    },
    async disconnectBySessionId(id: string) {
      if (!/^[a-f0-9]{64}$/.test(id)) throw fail("登录会话无效", 400);
      const live = await identity.authenticateStoredSession(id, { requireIntrospect: true });
      if (!resolveSiteTenant(live)) return;
      await disconnectSession(live);
    },
    async invalidateSession(id: string) {
      if (!/^[a-f0-9]{64}$/.test(id)) throw fail("登录会话无效", 400);
      const live = await identity.authenticateStoredSession(id, { requireIntrospect: true });
      if (!resolveSiteTenant(live)) return;
      await disconnectSession(live);
    },
    async publicRequest(session: IdentitySession, path: string, options: Options = {}) {
      const live = await currentSession(session, false);
      const tenant = resolveSiteTenant(live);
      if (!tenant) throw fail("音乐服务尚未配置", 503);
      const kind = parsePublicKind(path, (options.method ?? "GET").toUpperCase());
      const url = new URL("/api/sso/music/public", identity.ssoOrigin);
      url.search = new URLSearchParams({ tenant_hint: tenant, kind }).toString();
      let response: Response;
      try {
        response = await identity.fetchRequest(url, {
          method: "GET",
          headers: { Accept: "application/json" },
          redirect: "error",
          ...(options.signal ? { signal: options.signal } : {}),
        });
      } catch {
        throw fail("音乐服务暂时不可用，请稍后再试", 503);
      }
      const bodyText = await readResponseTextLimited(response, maxResponseBytes);
      return new Response(bodyText, {
        status: response.status,
        headers: buildSafeResponseHeaders(response.headers),
      });
    },
    async request(session: IdentitySession, path: string, options: Options = {}) {
      const { canonicalPath, isHead } = parseHistoryPath(path, (options.method ?? "GET").toUpperCase());
      const live = await currentSession(session, true);
      if (!resolveSiteTenant(live)) {
        throw fail("音乐服务尚未配置", 503);
      }
      let response: Response;
      try {
        response = await identity.fetchRequest(`${identity.ssoOrigin}/api/sso/music/history`, {
          method: "POST",
          headers: {
            Authorization: `Bearer ${live.credentials.accessToken}`,
            Origin: identity.ssoOrigin,
            "Content-Type": "application/json",
            Accept: "application/json",
          },
          body: JSON.stringify({ path: canonicalPath }),
          redirect: "error",
          ...(options.signal ? { signal: options.signal } : {}),
        });
      } catch {
        throw fail("音乐服务暂时不可用，请稍后再试", 503);
      }
      const bodyText = await readResponseTextLimited(response, maxResponseBytes);
      return new Response(isHead ? null : bodyText, {
        status: response.status,
        headers: buildSafeResponseHeaders(response.headers),
      });
    },
  };
}
