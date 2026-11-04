import { createHash, createHmac, randomBytes } from "node:crypto";
import type { TransactionSQL } from "bun";
import type { IdentityCredentials, IdentityProfile, IdentitySession, SiteId, TenantId } from "@coda/identity/types";
import { createSafeOutboundFetch, isPrivateOrReservedIp, type SsoDatabase } from "@/utils/sso/database";
import type { SsoIdentity } from "@/utils/sso/identity";
import type { SsoSites } from "@coda/sso-data/sites";

type SendOptions = { method?: "GET" | "POST" | "DELETE"; body?: unknown; signal?: AbortSignal };
type Flow = {
  sessionId: string;
  userId: string;
  issuer: string;
  subject: string;
  verifier: string;
  requestId: string;
  redirect: string;
  code?: string;
  cancelled?: boolean;
  exchangeStartedAt?: number;
};
type Binding = {
  userId: string;
  issuer: string;
  subject: string;
  token: string;
  expiresAt: number;
  refreshing?: boolean;
};
type RevocationRecord = {
  issuer: string;
  token: string;
  sessionId?: string;
};
type StoredSessionPayload = {
  profile: IdentityProfile;
  credentials: IdentityCredentials;
};
type LockedFlow = {
  id: string;
  sessionId: string;
  flow: Flow;
  expiresAt: number;
};
type LockedLiveSession = {
  id: string;
  userId: string;
  tenant: TenantId;
  issuer: string;
  subject: string;
  expiresAt: number;
};
type LockedContext = {
  closed: boolean;
  live?: LockedLiveSession;
  flows: LockedFlow[];
  binding?: Binding;
};
type InternalReply = {
  status: number;
  headers: Headers;
  data: unknown;
};

const accountPrefix = "/api/partner/tone/v1";
const maxResponseBytes = 2 * 1024 * 1024;
const requestTimeoutMs = 15000;
const defaultRevocationTtlMs = 7 * 24 * 3600 * 1000;
const flowTtlMs = 10 * 60 * 1000;
const maxExchangeRecoveryAgeMs = 23 * 3600 * 1000;
const refreshWindowMs = 30 * 1000;

const fail = (message: string, status = 503) => Object.assign(new Error(message), { status });
const connectionRequired = () => Object.assign(new Error("请重新连接音乐服务"), { status: 409, code: "MUSIC_CONNECTION_REQUIRED" });
const randomToken = () => randomBytes(32).toString("base64url");
const sha256Hex = (value: string | Uint8Array) => createHash("sha256").update(value).digest("hex");

function normalizeExpiresAt(value: unknown, fallbackMs = Date.now() + defaultRevocationTtlMs): number {
  const num = typeof value === "number" ? value : Number(value);
  if (!Number.isFinite(num) || num <= Date.now()) return fallbackMs;
  return Math.min(Math.floor(num), Date.now() + 365 * 24 * 3600 * 1000);
}

function normalizeSubjectId(value: unknown): string | undefined {
  if (typeof value === "string") {
    const trimmed = value.trim();
    return trimmed && trimmed === value ? trimmed : undefined;
  }
  if (typeof value === "number" && Number.isSafeInteger(value) && value >= 0) {
    return String(value);
  }
  return undefined;
}

function isSensitiveKey(key: string, parentKey?: string): boolean {
  const lower = key.toLowerCase();
  if (lower === "code" && parentKey?.toLowerCase() === "error") return false;
  const normalized = key
    .replace(/([a-z0-9])([A-Z])/g, "$1_$2")
    .toLowerCase();
  if (
    lower === "token" ||
    lower === "access_token" ||
    lower === "refresh_token" ||
    lower === "session" ||
    lower === "session_token" ||
    lower === "partner_session" ||
    lower === "secret" ||
    lower === "client_secret" ||
    lower === "api_key" ||
    lower === "apikey" ||
    lower === "private_key" ||
    lower === "privatekey" ||
    lower === "password" ||
    lower === "passwd" ||
    lower === "credential" ||
    lower === "credentials" ||
    lower === "verifier" ||
    lower === "code_verifier" ||
    lower === "authorization" ||
    lower === "cookie" ||
    lower === "set-cookie" ||
    lower === "signature"
  ) {
    return true;
  }
  return /(?:^|_)(?:token|secret|verifier|session_id|partner_session|auth_code|api_key|private_key|password|credential|credentials)(?:$|_)/.test(
    normalized,
  );
}

function parseAllowedDownloadOrigins(raw?: string): Set<string> {
  const allowed = new Set<string>();
  if (!raw) return allowed;
  for (const part of raw.split(",")) {
    const trimmed = part.trim();
    if (!trimmed) continue;
    try {
      const url = new URL(trimmed);
      if (
        url.protocol === "https:" &&
        url.origin === trimmed &&
        !url.username &&
        !url.password &&
        !url.search &&
        !url.hash &&
        url.pathname === "/" &&
        !isPrivateOrReservedIp(url.hostname)
      ) {
        allowed.add(url.origin);
      }
    } catch {
      continue;
    }
  }
  return allowed;
}

function isUrlFieldKey(key?: string): boolean {
  if (!key) return false;
  const normalized = key.replace(/([a-z0-9])([A-Z])/g, "$1_$2").toLowerCase();
  return (
    normalized === "url" ||
    normalized === "uri" ||
    normalized === "href" ||
    normalized.endsWith("_url") ||
    normalized.endsWith("_uri") ||
    normalized.endsWith("_href")
  );
}

function checkHistoryMediaUrls(value: unknown, allowedOrigins: Set<string>, parentKey?: string, depth = 0): void {
  if (depth > 24) throw fail("音乐服务暂时不可用，请稍后再试", 502);
  if (value === null || value === undefined || typeof value === "boolean" || typeof value === "number") return;
  if (typeof value === "string") {
    const trimmed = value.trim();
    const looksLikeUrl = /^https?:\/\//i.test(trimmed) || isUrlFieldKey(parentKey);
    if (!looksLikeUrl) return;
    let parsed: URL;
    try {
      parsed = new URL(trimmed);
    } catch {
      throw fail("音乐服务暂时不可用，请稍后再试", 502);
    }
    if (
      parsed.protocol !== "https:" ||
      Boolean(parsed.username) ||
      Boolean(parsed.password) ||
      isPrivateOrReservedIp(parsed.hostname) ||
      !allowedOrigins.has(parsed.origin)
    ) {
      throw fail("音乐服务暂时不可用，请稍后再试", 502);
    }
    return;
  }
  if (Array.isArray(value)) {
    for (const item of value) {
      checkHistoryMediaUrls(item, allowedOrigins, parentKey, depth + 1);
    }
    return;
  }
  if (typeof value === "object") {
    for (const [key, item] of Object.entries(value as Record<string, unknown>)) {
      checkHistoryMediaUrls(item, allowedOrigins, key, depth + 1);
    }
  }
}

function sanitizeJsonValue(value: unknown, secrets: string[], parentKey?: string, depth = 0): unknown {
  if (depth > 24) throw fail("音乐服务暂时不可用，请稍后再试", 502);
  if (value === null || value === undefined || typeof value === "boolean" || typeof value === "number") return value;
  if (typeof value === "string") {
    if (value.startsWith("pts_") || secrets.some(secret => secret && value.includes(secret))) return "[REDACTED]";
    return value;
  }
  if (Array.isArray(value)) {
    return value.map(item => sanitizeJsonValue(item, secrets, parentKey, depth + 1));
  }
  if (typeof value === "object") {
    const record = value as Record<string, unknown>;
    const output: Record<string, unknown> = {};
    for (const [key, item] of Object.entries(record)) {
      if (isSensitiveKey(key, parentKey)) continue;
      const lower = key.toLowerCase();
      if ((lower === "fail_reason" || lower === "failreason" || lower === "error_message" || lower === "errormessage") && item) {
        output[key] = "音乐任务处理失败，请稍后重试";
        continue;
      }
      if (lower === "error" && item !== null && item !== undefined) {
        if (typeof item === "string") {
          output[key] = "音乐任务处理失败，请稍后重试";
        } else if (typeof item === "object" && !Array.isArray(item)) {
          const errObj = item as Record<string, unknown>;
          const rawCode = typeof errObj.code === "string" && /^[A-Za-z0-9_.-]{1,80}$/.test(errObj.code) ? errObj.code : "task_failed";
          const noCharge = rawCode !== "idempotency_key_reused" && errObj.no_charge === true;
          output[key] = {
            code: rawCode,
            message: "音乐服务请求失败，请稍后再试",
            ...(noCharge ? { no_charge: true } : {}),
          };
        }
        continue;
      }
      output[key] = sanitizeJsonValue(item, secrets, key, depth + 1);
    }
    return output;
  }
  return undefined;
}

function buildSafeHeaders(source: Headers, forceNoChargeFalse = false): Headers {
  const safe = new Headers({ "Content-Type": "application/json; charset=utf-8" });
  const cacheControl = source.get("cache-control");
  if (cacheControl && cacheControl.length <= 120 && /^[\x20-\x7e]+$/.test(cacheControl)) {
    safe.set("Cache-Control", cacheControl);
  }
  const retryAfter = source.get("retry-after")?.trim();
  if (retryAfter && /^[0-9]{1,6}$/.test(retryAfter)) {
    safe.set("retry-after", retryAfter);
  }
  if (!forceNoChargeFalse && source.get("x-partner-no-charge")?.trim() === "true") {
    safe.set("x-partner-no-charge", "true");
  }
  return safe;
}

function validateHistoryPath(path: string): string | undefined {
  if (typeof path !== "string" || !path.startsWith("/") || path.length > 512) return undefined;
  if (path.includes("#") || path.includes("\\") || /[\x00-\x20\x7f]/.test(path) || /%(?:2f|5c|2e|00)/i.test(path) || path.includes("..")) {
    return undefined;
  }
  let url: URL;
  try {
    url = new URL(path, "https://local.invalid");
  } catch {
    return undefined;
  }
  if (url.origin !== "https://local.invalid") return undefined;
  const rawQuestionIndex = path.indexOf("?");
  const rawPathname = rawQuestionIndex === -1 ? path : path.slice(0, rawQuestionIndex);
  const rawSearch = rawQuestionIndex === -1 ? "" : path.slice(rawQuestionIndex);
  if (url.pathname !== rawPathname || url.search !== rawSearch) return undefined;

  if (/^\/music\/v1\/tasks\/[A-Za-z0-9_-]{1,256}(?:\/artifacts)?$/.test(rawPathname)) {
    return rawSearch === "" ? rawPathname : undefined;
  }
  if (rawPathname === `${accountPrefix}/tasks`) {
    if (!rawSearch.startsWith("?idempotency_key=") || rawSearch.includes("&")) return undefined;
    const params = new URLSearchParams(rawSearch);
    const keys = [...params.keys()];
    if (keys.length !== 1 || keys[0] !== "idempotency_key") return undefined;
    const requestId = params.get("idempotency_key") ?? "";
    const rawValue = rawSearch.slice("?idempotency_key=".length);
    if (!/^[A-Za-z0-9_.:-]{1,256}$/.test(requestId) || rawValue !== encodeURIComponent(requestId)) return undefined;
    return `${rawPathname}?idempotency_key=${encodeURIComponent(requestId)}`;
  }
  return undefined;
}

export function createSsoMusicPartner({
  database,
  identity,
  sites,
  env = process.env,
}: {
  database: SsoDatabase;
  identity: SsoIdentity;
  sites: SsoSites;
  env?: Record<string, string | undefined>;
}) {
  const { sql, seal, unseal } = database;
  const outbound = createSafeOutboundFetch(
    sites.sites.map(site => site.origin),
    maxResponseBytes,
  );
  const redirectUri = `${sites.ssoOrigin}/api/sso/music/connection/callback`;
  const allowedDownloadOrigins = parseAllowedDownloadOrigins(env.CODA_CLOUD_DOWNLOAD_ORIGINS);
  const queues = new Map<string, Promise<unknown>>();
  const pendingRevocations = new Map<string, RevocationRecord & { expiresAt: number }>();
  const active = new Set<Promise<unknown>>();
  let cleanupPending: Promise<void> | undefined;
  let stopped = false;
  let flowCursor = "";
  let bindingCursor = "";
  let revokeCursor = "";

  function track<A extends unknown[], T>(fn: (...args: A) => Promise<T>) {
    return (...args: A): Promise<T> => {
      if (stopped) return Promise.reject(fail("音乐服务正在关闭", 503));
      const promise = fn(...args);
      active.add(promise);
      void promise.then(
        () => active.delete(promise),
        () => active.delete(promise),
      );
      return promise;
    };
  }

  function serialize<T>(key: string, fn: () => Promise<T>): Promise<T> {
    const previous = queues.get(key) ?? Promise.resolve();
    const next = previous.then(fn, fn);
    const settled = next.catch(() => {});
    queues.set(key, settled);
    void settled.then(() => {
      if (queues.get(key) === settled) queues.delete(key);
    });
    return next;
  }

  function configBySiteId(siteId: SiteId) {
    const site = sites.sites.find(item => item.id === siteId);
    if (!site) return undefined;
    const prefix = site.id === "siteA" ? "CODA_SITE_A_MUSIC_" : "CODA_SITE_B_MUSIC_";
    const clientId = env[`${prefix}CLIENT_ID`]?.trim();
    const secret = env[`${prefix}CLIENT_SECRET`];
    if (!clientId || !secret || !secret.trim()) return undefined;
    return {
      siteId: site.id,
      origin: site.origin,
      clientId,
      secret,
      redirect: redirectUri,
    };
  }

  function config(issuer: string) {
    const site = sites.sites.find(item => item.origin === issuer);
    if (!site) return undefined;
    return configBySiteId(site.id);
  }

  function requireConfig(issuer: string) {
    const entry = config(issuer);
    if (!entry) throw fail("音乐服务尚未配置", 503);
    return entry;
  }

  function retainPendingRevocation(record: RevocationRecord, expiresAt: number) {
    const id = sha256Hex(record.token);
    pendingRevocations.set(id, {
      issuer: record.issuer,
      token: record.token,
      ...(record.sessionId ? { sessionId: record.sessionId } : {}),
      expiresAt: normalizeExpiresAt(expiresAt),
    });
    return id;
  }

  async function insertRevocationRow(tx: TransactionSQL | typeof sql, record: RevocationRecord, expiresAt: number) {
    const id = sha256Hex(record.token);
    const safeExpiresAt = new Date(normalizeExpiresAt(expiresAt));
    const sealed = seal(
      { issuer: record.issuer, token: record.token, ...(record.sessionId ? { sessionId: record.sessionId } : {}) },
      `musicPartnerRevocations:${id}`,
    );
    await tx`
      INSERT INTO "musicPartnerRevocations" ("id", "sealed", "expiresAt")
      VALUES (${id}, ${sealed}, ${safeExpiresAt})
      ON CONFLICT ("id") DO NOTHING
    `;
    pendingRevocations.delete(id);
    return id;
  }

  async function queueRevocationDurable(record: RevocationRecord, expiresAt: number) {
    retainPendingRevocation(record, expiresAt);
    await insertRevocationRow(sql, record, expiresAt);
  }

  async function flushPendingRevocations() {
    for (const [id, item] of [...pendingRevocations.entries()]) {
      await insertRevocationRow(sql, item, item.expiresAt);
      pendingRevocations.delete(id);
    }
  }

  async function lockContext(tx: TransactionSQL, sessionId: string): Promise<LockedContext> {
    const locator = (await tx`
      SELECT "userId"
      FROM "sessions"
      WHERE "id" = ${sessionId}
    `) as { userId: string }[];
    const locatedUserId = locator[0]?.userId;
    let userRow: { id: string; tenant: TenantId; subject: string; status: string; authVersion: number } | undefined;
    if (locatedUserId) {
      const users = (await tx`
        SELECT "id", "tenant", "subject", "status", "authVersion"
        FROM "users"
        WHERE "id" = ${locatedUserId}::uuid
        FOR UPDATE
      `) as { id: string; tenant: TenantId; subject: string; status: string; authVersion: number }[];
      userRow = users[0];
    }

    const sessionRows = (await tx`
      SELECT "id", "userId", "tenant", "sealed", "revoked", "expiresAt"
      FROM "sessions"
      WHERE "id" = ${sessionId}
      FOR UPDATE
    `) as { id: string; userId: string; tenant: TenantId; sealed: string; revoked: boolean; expiresAt: Date | string }[];
    const sessionRow = sessionRows[0];
    if (sessionRow && (!userRow || userRow.id !== sessionRow.userId)) {
      const users = (await tx`
        SELECT "id", "tenant", "subject", "status", "authVersion"
        FROM "users"
        WHERE "id" = ${sessionRow.userId}::uuid
        FOR UPDATE
      `) as { id: string; tenant: TenantId; subject: string; status: string; authVersion: number }[];
      userRow = users[0];
    }

    const closedRows = (await tx`
      SELECT "id"
      FROM "musicPartnerClosedSessions"
      WHERE "id" = ${sessionId}
    `) as { id: string }[];
    const closed = closedRows.length > 0;

    const flowRows = (await tx`
      SELECT "id", "sessionId", "sealed", "expiresAt"
      FROM "musicPartnerFlows"
      WHERE "sessionId" = ${sessionId}
      ORDER BY "id" ASC
      FOR UPDATE
    `) as { id: string; sessionId: string; sealed: string; expiresAt: Date | string }[];

    const bindingRows = (await tx`
      SELECT "id", "sealed", "expiresAt"
      FROM "musicPartnerBindings"
      WHERE "id" = ${sessionId}
      FOR UPDATE
    `) as { id: string; sealed: string; expiresAt: Date | string }[];

    const flows: LockedFlow[] = [];
    for (const row of flowRows) {
      try {
        const flow = unseal<Flow>(row.sealed, `musicPartnerFlows:${row.id}`);
        flows.push({
          id: row.id,
          sessionId: row.sessionId,
          flow,
          expiresAt: new Date(row.expiresAt).getTime(),
        });
      } catch {
        await tx`DELETE FROM "musicPartnerFlows" WHERE "id" = ${row.id}`;
      }
    }

    let binding: Binding | undefined;
    const bindingRow = bindingRows[0];
    if (bindingRow) {
      try {
        binding = unseal<Binding>(bindingRow.sealed, `musicPartnerBindings:${bindingRow.id}`);
      } catch {
        await tx`DELETE FROM "musicPartnerBindings" WHERE "id" = ${bindingRow.id}`;
      }
    }

    let live: LockedLiveSession | undefined;
    const sessionExpiresAt = sessionRow ? new Date(sessionRow.expiresAt).getTime() : 0;
    if (
      !closed &&
      sessionRow &&
      !sessionRow.revoked &&
      sessionExpiresAt > Date.now() &&
      userRow &&
      userRow.status === "active" &&
      userRow.id === sessionRow.userId &&
      userRow.tenant === sessionRow.tenant
    ) {
      try {
        const payload = unseal<StoredSessionPayload>(
          sessionRow.sealed,
          `session:${sessionRow.id}:${sessionRow.userId}:${sessionRow.tenant}`,
        );
        const profile = payload?.profile;
        if (profile && typeof profile.issuer === "string" && typeof profile.subject === "string") {
          if (sessionRow.tenant === "coda") {
            const validCodaIssuer =
              profile.issuer === `${sites.ssoOrigin}/oidc` || profile.issuer === sites.ssoOrigin;
            const validCodaToken =
              payload.credentials?.accessToken === `coda:${sessionRow.userId}:${userRow.authVersion}`;
            if (userRow.subject === profile.subject && validCodaIssuer && validCodaToken) {
              live = {
                id: sessionRow.id,
                userId: sessionRow.userId,
                tenant: "coda",
                issuer: profile.issuer,
                subject: profile.subject,
                expiresAt: sessionExpiresAt,
              };
            }
          } else {
            const site = sites.sites.find(item => item.id === sessionRow.tenant);
            if (
              site &&
              profile.issuer === site.origin &&
              userRow.subject === JSON.stringify([site.origin, profile.subject])
            ) {
              live = {
                id: sessionRow.id,
                userId: sessionRow.userId,
                tenant: site.id,
                issuer: site.origin,
                subject: profile.subject,
                expiresAt: sessionExpiresAt,
              };
            }
          }
        }
      } catch {
        live = undefined;
      }
    }

    return { closed, live, flows, binding };
  }

  async function saveBindingTx(tx: TransactionSQL, sessionId: string, binding: Binding) {
    const sealed = seal(binding, `musicPartnerBindings:${sessionId}`);
    const expiresAt = new Date(normalizeExpiresAt(binding.expiresAt));
    await tx`
      INSERT INTO "musicPartnerBindings" ("id", "sealed", "expiresAt")
      VALUES (${sessionId}, ${sealed}, ${expiresAt})
      ON CONFLICT ("id") DO UPDATE
      SET "sealed" = EXCLUDED."sealed", "expiresAt" = EXCLUDED."expiresAt"
    `;
  }

  async function cancelContextTx(tx: TransactionSQL, sessionId: string, ctx: LockedContext) {
    for (const item of ctx.flows) {
      if (item.flow.exchangeStartedAt) {
        if (!item.flow.cancelled) {
          const updated: Flow = { ...item.flow, cancelled: true };
          await tx`
            UPDATE "musicPartnerFlows"
            SET "sealed" = ${seal(updated, `musicPartnerFlows:${item.id}`)}
            WHERE "id" = ${item.id}
          `;
        }
      } else {
        await tx`DELETE FROM "musicPartnerFlows" WHERE "id" = ${item.id}`;
      }
    }
    if (ctx.binding) {
      await insertRevocationRow(
        tx,
        { issuer: ctx.binding.issuer, token: ctx.binding.token, sessionId },
        ctx.binding.expiresAt,
      );
      await tx`DELETE FROM "musicPartnerBindings" WHERE "id" = ${sessionId}`;
    }
  }

  function assertMatchingLiveSession(
    live: LockedLiveSession | undefined,
    closed: boolean,
    expected: { id: string; userId: string; issuer: string; subject: string; tenant?: TenantId },
  ): LockedLiveSession {
    if (closed || !live) throw fail("登录已失效，请重新登录", 401);
    if (
      live.id !== expected.id ||
      live.userId !== expected.userId ||
      live.issuer !== expected.issuer ||
      live.subject !== expected.subject ||
      (expected.tenant && live.tenant !== expected.tenant)
    ) {
      throw fail("登录身份已失效，请重新登录", 401);
    }
    return live;
  }

  async function authenticateOutsideTransaction(session: IdentitySession) {
    const closedRows = (await sql`
      SELECT "id"
      FROM "musicPartnerClosedSessions"
      WHERE "id" = ${session.id}
    `) as { id: string }[];
    if (closedRows.length > 0) throw fail("登录已失效，请重新登录", 401);
    const verified = await identity.authenticateStoredSession(session.id);
    if (
      verified.id !== session.id ||
      verified.userId !== session.userId ||
      verified.profile.issuer !== session.profile.issuer ||
      verified.profile.subject !== session.profile.subject
    ) {
      throw fail("登录身份已失效，请重新登录", 401);
    }
    return verified;
  }

  async function readBodyBytes(response: Response, signal: AbortSignal): Promise<Uint8Array> {
    if (!response.body) return new Uint8Array();
    const reader = response.body.getReader();
    const chunks: Uint8Array[] = [];
    let total = 0;
    const onAbort = () => {
      void reader.cancel().catch(() => {});
    };
    signal.addEventListener("abort", onAbort, { once: true });
    try {
      while (true) {
        if (signal.aborted) throw fail("音乐服务暂时不可用，请稍后再试", 503);
        const { done, value } = await reader.read();
        if (done) break;
        if (!value) continue;
        total += value.byteLength;
        if (total > maxResponseBytes) {
          throw fail("音乐服务暂时不可用，请稍后再试", 502);
        }
        chunks.push(value);
      }
    } finally {
      signal.removeEventListener("abort", onAbort);
      await reader.cancel().catch(() => {});
    }
    const merged = new Uint8Array(total);
    let offset = 0;
    for (const chunk of chunks) {
      merged.set(chunk, offset);
      offset += chunk.byteLength;
    }
    return merged;
  }

  async function sendInternal(issuer: string, path: string, options: SendOptions = {}, token?: string): Promise<InternalReply> {
    const cfg = requireConfig(issuer);
    const method = (options.method ?? "GET").toUpperCase();
    const bodyBytes =
      options.body === undefined ? new Uint8Array() : new TextEncoder().encode(JSON.stringify(options.body));
    const ts = String(Math.floor(Date.now() / 1000));
    const nonce = randomToken();
    const bodyHash = sha256Hex(bodyBytes);
    const signature = createHmac("sha256", cfg.secret)
      .update([method, path, ts, nonce, bodyHash].join("\n"))
      .digest("hex");

    const headers = new Headers({
      Accept: "application/json",
      "X-Tone-Client": cfg.clientId,
      "X-Tone-Timestamp": ts,
      "X-Tone-Nonce": nonce,
      "X-Tone-Signature": `v1=${signature}`,
    });
    if (token) headers.set("X-Partner-Session", token);
    if (options.body !== undefined) headers.set("Content-Type", "application/json");

    const timeoutSignal = AbortSignal.timeout(requestTimeoutMs);
    const signal = options.signal ? AbortSignal.any([timeoutSignal, options.signal]) : timeoutSignal;

    let response: Response;
    try {
      response = await outbound(`${cfg.origin}${path}`, {
        method,
        headers,
        body: options.body === undefined ? undefined : bodyBytes,
        redirect: "manual",
        signal,
      });
    } catch {
      throw fail("音乐服务暂时不可用，请稍后再试", 503);
    }

    if ((response.status >= 300 && response.status < 400) || response.headers.has("location")) {
      void response.body?.cancel().catch(() => {});
      throw fail("音乐服务暂时不可用，请稍后再试", 502);
    }

    let rawBytes: Uint8Array;
    try {
      rawBytes = await readBodyBytes(response, signal);
    } catch (error) {
      if ((error as { status?: number })?.status === 502) throw error;
      throw fail("音乐服务暂时不可用，请稍后再试", 503);
    }

    if (rawBytes.byteLength === 0) {
      if (response.status === 204) {
        return { status: 204, headers: response.headers, data: null };
      }
      if (!response.ok) {
        return { status: response.status, headers: response.headers, data: null };
      }
      throw fail("音乐服务暂时不可用，请稍后再试", 502);
    }

    const text = new TextDecoder().decode(rawBytes);
    let parsed: unknown;
    try {
      parsed = JSON.parse(text);
    } catch {
      if (!response.ok) {
        return { status: response.status, headers: response.headers, data: null };
      }
      throw fail("音乐服务暂时不可用，请稍后再试", 502);
    }

    return {
      status: response.status,
      headers: response.headers,
      data: parsed,
    };
  }

  function extractErrorCode(data: unknown): { code: string; noCharge: boolean } {
    if (data && typeof data === "object" && !Array.isArray(data)) {
      const err = (data as { error?: unknown }).error;
      if (err && typeof err === "object" && !Array.isArray(err)) {
        const rawCode = (err as { code?: unknown }).code;
        const code = typeof rawCode === "string" && /^[a-z0-9_]{1,80}$/.test(rawCode) ? rawCode : "request_failed";
        const noCharge = code !== "idempotency_key_reused" && (err as { no_charge?: unknown }).no_charge === true;
        return { code, noCharge };
      }
    }
    return { code: "request_failed", noCharge: false };
  }

  function toSanitizedResponse(reply: InternalReply, secrets: string[], statusOverride?: number): Response {
    const status = statusOverride ?? reply.status;
    if (status >= 200 && status < 300) {
      if (reply.data === null || typeof reply.data !== "object") {
        throw fail("音乐服务暂时不可用，请稍后再试", 502);
      }
      const sanitized = sanitizeJsonValue(reply.data, secrets);
      return new Response(JSON.stringify(sanitized), {
        status,
        headers: buildSafeHeaders(reply.headers),
      });
    }
    const { code, noCharge } = extractErrorCode(reply.data);
    const forceNoChargeFalse = code === "idempotency_key_reused";
    const safeHeaders = buildSafeHeaders(reply.headers, forceNoChargeFalse);
    const message = status === 502 || status === 503 ? "音乐服务暂时不可用，请稍后再试" : "音乐服务请求失败，请稍后再试";
    return new Response(
      JSON.stringify({
        error: {
          code,
          message,
          ...(noCharge ? { no_charge: true } : {}),
        },
      }),
      {
        status: status >= 400 ? status : 502,
        headers: safeHeaders,
      },
    );
  }

  async function parsePartnerTokenReply(
    reply: InternalReply,
    issuer: string,
    sessionId: string,
    requireUser = true,
  ) {
    if (reply.status < 200 || reply.status >= 300) {
      const { code } = extractErrorCode(reply.data);
      if (code === "invalid_session" || code === "invalid_grant") throw connectionRequired();
      if (code === "invalid_signature") {
        throw Object.assign(fail("音乐服务暂时不可用，请稍后再试", 503), { partnerConfiguration: true });
      }
      throw fail("音乐服务暂时不可用，请稍后再试", reply.status === 502 ? 502 : 503);
    }

    const record = reply.data && typeof reply.data === "object" ? (reply.data as Record<string, unknown>) : undefined;
    const rawToken = typeof record?.session === "string" ? record.session : undefined;
    const rawSeconds = typeof record?.session_expires_at === "number" ? record.session_expires_at : undefined;
    const fallbackExpiresAt =
      rawSeconds && Number.isFinite(rawSeconds) && rawSeconds * 1000 > Date.now()
        ? Math.floor(rawSeconds * 1000)
        : Date.now() + defaultRevocationTtlMs;

    if (!rawToken || !rawToken.startsWith("pts_")) {
      throw fail("音乐服务暂时不可用，请稍后再试", 502);
    }

    const revocationId = await queueRevocationDurable({ issuer, token: rawToken, sessionId }, fallbackExpiresAt);

    if (
      !rawSeconds ||
      !Number.isSafeInteger(rawSeconds) ||
      rawSeconds * 1000 <= Date.now()
    ) {
      throw Object.assign(fail("音乐服务暂时不可用，请稍后再试", 502), { revocationQueued: true });
    }

    let userId: string | undefined;
    if (record?.user !== undefined || requireUser) {
      const userObj = record?.user && typeof record.user === "object" ? (record.user as Record<string, unknown>) : undefined;
      userId = normalizeSubjectId(userObj?.id);
      if (!userId) {
        throw Object.assign(fail("音乐服务暂时不可用，请稍后再试", 502), { revocationQueued: true });
      }
    }

    return {
      token: rawToken,
      expiresAt: rawSeconds * 1000,
      userId,
      revocationId,
    };
  }

  async function revokeRemoteToken(issuer: string, token: string) {
    const reply = await sendInternal(issuer, `${accountPrefix}/sessions/current`, { method: "DELETE" }, token);
    if (reply.status >= 200 && reply.status < 300) return;
    const { code } = extractErrorCode(reply.data);
    if (reply.status === 401 && code === "invalid_session") return;
    throw fail("音乐连接撤销未确认", 503);
  }

  async function ensureSessionToken(session: IdentitySession): Promise<{
    issuer: string;
    token: string;
    secret: string;
  }> {
    const verified = await authenticateOutsideTransaction(session);
    if (verified.tenant === "coda") throw fail("当前账号不支持音乐服务", 403);
    const cfg = requireConfig(verified.profile.issuer);

    const state = await sql.begin(async tx => {
      const ctx = await lockContext(tx, verified.id);
      const live = assertMatchingLiveSession(ctx.live, ctx.closed, {
        id: verified.id,
        userId: verified.userId,
        issuer: verified.profile.issuer,
        subject: verified.profile.subject,
        tenant: verified.tenant,
      });
      const binding = ctx.binding;
      if (
        !binding ||
        binding.userId !== live.userId ||
        binding.issuer !== live.issuer ||
        binding.subject !== live.subject
      ) {
        if (binding) {
          await insertRevocationRow(tx, { issuer: binding.issuer, token: binding.token, sessionId: live.id }, binding.expiresAt);
          await tx`DELETE FROM "musicPartnerBindings" WHERE "id" = ${live.id}`;
        }
        return { ok: false as const, error: connectionRequired() };
      }
      // 上游刷新不幂等且旧令牌无法撤销新令牌，到期前要求重新连接。
      if (binding.refreshing || binding.expiresAt <= Date.now() + refreshWindowMs) {
        await insertRevocationRow(tx, { issuer: binding.issuer, token: binding.token, sessionId: live.id }, binding.expiresAt);
        await tx`DELETE FROM "musicPartnerBindings" WHERE "id" = ${live.id}`;
        return { ok: false as const, error: connectionRequired() };
      }
      return { ok: true as const, binding };
    });

    if (!state.ok) throw state.error;

    return { issuer: state.binding.issuer, token: state.binding.token, secret: cfg.secret };
  }

  async function processSingleFlowCleanup(flowId: string, sessionId: string) {
    await serialize(sessionId, async () => {
      const action = await sql.begin(async tx => {
        const ctx = await lockContext(tx, sessionId);
        const target = ctx.flows.find(item => item.id === flowId);
        if (!target) return { type: "none" as const };
        const { flow, expiresAt } = target;
        const sessionMatching =
          !ctx.closed &&
          ctx.live &&
          ctx.live.userId === flow.userId &&
          ctx.live.issuer === flow.issuer &&
          ctx.live.subject === flow.subject;

        if (!flow.exchangeStartedAt) {
          if (flow.cancelled || expiresAt <= Date.now() || !sessionMatching) {
            await tx`DELETE FROM "musicPartnerFlows" WHERE "id" = ${flowId}`;
          }
          return { type: "none" as const };
        }

        if (!flow.cancelled && expiresAt > Date.now() && sessionMatching) {
          return { type: "none" as const };
        }

        if (!flow.cancelled) {
          const cancelledFlow: Flow = { ...flow, cancelled: true };
          await tx`
            UPDATE "musicPartnerFlows"
            SET "sealed" = ${seal(cancelledFlow, `musicPartnerFlows:${flowId}`)}
            WHERE "id" = ${flowId}
          `;
        }

        const age = Date.now() - flow.exchangeStartedAt;
        if (age >= maxExchangeRecoveryAgeMs || !flow.code) {
          return { type: "none" as const };
        }
        return {
          type: "recover" as const,
          flow: { ...flow, cancelled: true },
        };
      });

      if (action.type !== "recover") return;

      let reply: InternalReply;
      try {
        reply = await sendInternal(action.flow.issuer, `${accountPrefix}/oauth/token`, {
          method: "POST",
          body: {
            request_id: action.flow.requestId,
            grant_type: "authorization_code",
            code: action.flow.code,
            redirect_uri: action.flow.redirect || redirectUri,
            code_verifier: action.flow.verifier,
          },
        });
      } catch {
        return;
      }

      if (reply.status >= 200 && reply.status < 300) {
        try {
          const parsed = await parsePartnerTokenReply(reply, action.flow.issuer, action.flow.sessionId, false);
          await sql.begin(async tx => {
            await insertRevocationRow(
              tx,
              { issuer: action.flow.issuer, token: parsed.token, sessionId: action.flow.sessionId },
              parsed.expiresAt,
            );
            await tx`DELETE FROM "musicPartnerFlows" WHERE "id" = ${flowId}`;
          });
        } catch (err) {
          if (pendingRevocations.size > 0) throw err;
          if ((err as { revocationQueued?: boolean })?.revocationQueued) {
            await sql`DELETE FROM "musicPartnerFlows" WHERE "id" = ${flowId}`;
          }
        }
        return;
      }

      const { code } = extractErrorCode(reply.data);
      if (code === "invalid_grant") {
        await sql`DELETE FROM "musicPartnerFlows" WHERE "id" = ${flowId}`;
      }
    });
  }

  async function processSingleBindingCleanup(sessionId: string) {
    await serialize(sessionId, async () => {
      await sql.begin(async tx => {
        const ctx = await lockContext(tx, sessionId);
        if (!ctx.binding) return;
        const binding = ctx.binding;
        const validLive =
          !ctx.closed &&
          ctx.live &&
          ctx.live.userId === binding.userId &&
          ctx.live.issuer === binding.issuer &&
          ctx.live.subject === binding.subject;
        if (!validLive || binding.refreshing || binding.expiresAt <= Date.now() + refreshWindowMs) {
          await insertRevocationRow(tx, { issuer: binding.issuer, token: binding.token, sessionId }, binding.expiresAt);
          await tx`DELETE FROM "musicPartnerBindings" WHERE "id" = ${sessionId}`;
        }
      });
    });
  }

  async function processSingleRevocationCleanup(row: { id: string; sealed: string; expiresAt: Date | string }) {
    let record: RevocationRecord;
    try {
      record = unseal<RevocationRecord>(row.sealed, `musicPartnerRevocations:${row.id}`);
    } catch {
      await sql`DELETE FROM "musicPartnerRevocations" WHERE "id" = ${row.id}`;
      return;
    }

    const lockKey = record.sessionId ?? `revoke:${row.id}`;
    await serialize(lockKey, async () => {
      if (new Date(row.expiresAt).getTime() <= Date.now()) {
        await sql`DELETE FROM "musicPartnerRevocations" WHERE "id" = ${row.id}`;
        return;
      }

      if (record.sessionId) {
        const state = await sql.begin(async tx => {
          const ctx = await lockContext(tx, record.sessionId!);
          if (ctx.binding?.token === record.token) {
            const liveValid =
              !ctx.closed &&
              ctx.live &&
              ctx.live.userId === ctx.binding.userId &&
              ctx.live.issuer === ctx.binding.issuer &&
              ctx.live.subject === ctx.binding.subject &&
              !ctx.binding.refreshing &&
              ctx.binding.expiresAt > Date.now() + refreshWindowMs;
            if (liveValid) {
              await tx`DELETE FROM "musicPartnerRevocations" WHERE "id" = ${row.id}`;
              return "active_binding" as const;
            }
            await tx`DELETE FROM "musicPartnerBindings" WHERE "id" = ${record.sessionId!}`;
          }
          return "proceed" as const;
        });
        if (state === "active_binding") return;
      }

      try {
        await revokeRemoteToken(record.issuer, record.token);
      } catch {
        return;
      }

      await sql`DELETE FROM "musicPartnerRevocations" WHERE "id" = ${row.id}`;
    });
  }

  function cleanup(limit = 5): Promise<void> {
    if (cleanupPending) return cleanupPending;
    if (stopped) return Promise.resolve();
    const count = Math.max(1, Math.min(10, Math.floor(limit) || 5));

    const task = (async () => {
      await flushPendingRevocations();
      await sql`DELETE FROM "musicPartnerRevocations" WHERE "expiresAt" <= NOW()`;

      let flowRows = (await sql`
        SELECT "id", "sessionId"
        FROM "musicPartnerFlows"
        WHERE "id" > ${flowCursor}
        ORDER BY "id" ASC
        LIMIT ${count}
      `) as { id: string; sessionId: string }[];
      if (flowRows.length === 0 && flowCursor !== "") {
        flowCursor = "";
        flowRows = (await sql`
          SELECT "id", "sessionId"
          FROM "musicPartnerFlows"
          ORDER BY "id" ASC
          LIMIT ${count}
        `) as { id: string; sessionId: string }[];
      }
      for (const row of flowRows) {
        flowCursor = row.id;
        await processSingleFlowCleanup(row.id, row.sessionId);
      }

      let bindingRows = (await sql`
        SELECT "id"
        FROM "musicPartnerBindings"
        WHERE "id" > ${bindingCursor}
        ORDER BY "id" ASC
        LIMIT ${count}
      `) as { id: string }[];
      if (bindingRows.length === 0 && bindingCursor !== "") {
        bindingCursor = "";
        bindingRows = (await sql`
          SELECT "id"
          FROM "musicPartnerBindings"
          ORDER BY "id" ASC
          LIMIT ${count}
        `) as { id: string }[];
      }
      for (const row of bindingRows) {
        bindingCursor = row.id;
        await processSingleBindingCleanup(row.id);
      }

      let revokeRows = (await sql`
        SELECT "id", "sealed", "expiresAt"
        FROM "musicPartnerRevocations"
        WHERE "id" > ${revokeCursor}
        ORDER BY "id" ASC
        LIMIT ${count}
      `) as { id: string; sealed: string; expiresAt: Date | string }[];
      if (revokeRows.length === 0 && revokeCursor !== "") {
        revokeCursor = "";
        revokeRows = (await sql`
          SELECT "id", "sealed", "expiresAt"
          FROM "musicPartnerRevocations"
          ORDER BY "id" ASC
          LIMIT ${count}
        `) as { id: string; sealed: string; expiresAt: Date | string }[];
      }
      for (const row of revokeRows) {
        revokeCursor = row.id;
        await processSingleRevocationCleanup(row);
      }
    })();

    cleanupPending = task;
    void task.then(
      () => {
        if (cleanupPending === task) cleanupPending = undefined;
      },
      () => {
        if (cleanupPending === task) cleanupPending = undefined;
      },
    );
    return task;
  }

  const trackedCleanup = track(cleanup);

  function triggerCleanup() {
    if (!stopped) {
      void trackedCleanup().catch(() => {});
    }
  }

  async function disconnectBySessionId(id: string): Promise<void> {
    if (!/^[a-f0-9]{64}$/.test(id)) throw fail("登录会话无效", 400);
    await serialize(id, async () => {
      await sql.begin(async tx => {
        const ctx = await lockContext(tx, id);
        await cancelContextTx(tx, id, ctx);
      });
    });
    triggerCleanup();
  }

  async function invalidateSession(id: string): Promise<void> {
    if (!/^[a-f0-9]{64}$/.test(id)) throw fail("登录会话无效", 400);
    await serialize(id, async () => {
      await sql.begin(async tx => {
        await tx`
          INSERT INTO "musicPartnerClosedSessions" ("id")
          VALUES (${id})
          ON CONFLICT ("id") DO NOTHING
        `;
        const ctx = await lockContext(tx, id);
        await cancelContextTx(tx, id, ctx);
      });
    });
    triggerCleanup();
  }

  async function status(session: IdentitySession): Promise<{ configured: boolean; connected: boolean; expiresAt?: number }> {
    const verified = await authenticateOutsideTransaction(session);
    const result = await serialize(verified.id, async () => {
      return sql.begin(async tx => {
        const ctx = await lockContext(tx, verified.id);
        const live = assertMatchingLiveSession(ctx.live, ctx.closed, {
          id: verified.id,
          userId: verified.userId,
          issuer: verified.profile.issuer,
          subject: verified.profile.subject,
          tenant: verified.tenant,
        });
        if (live.tenant === "coda") {
          return { configured: false, connected: false };
        }
        const isConfigured = Boolean(config(live.issuer));
        const binding = ctx.binding;
        const connected =
          isConfigured &&
          Boolean(binding) &&
          !binding!.refreshing &&
          binding!.expiresAt > Date.now() + refreshWindowMs &&
          binding!.userId === live.userId &&
          binding!.issuer === live.issuer &&
          binding!.subject === live.subject;
        return {
          configured: isConfigured,
          connected,
          ...(connected && binding ? { expiresAt: binding.expiresAt } : {}),
        };
      });
    });
    triggerCleanup();
    return result;
  }

  async function start(session: IdentitySession): Promise<{ authorizationUrl: string }> {
    const verified = await authenticateOutsideTransaction(session);
    if (verified.tenant === "coda") throw fail("当前账号不支持音乐服务", 403);
    const result = await serialize(verified.id, async () => {
      const cfg = requireConfig(verified.profile.issuer);
      const state = randomToken();
      const verifier = randomToken();
      const requestId = randomToken();
      const flowId = sha256Hex(state);
      const expiresAt = new Date(Date.now() + flowTtlMs);
      const flow: Flow = {
        sessionId: verified.id,
        userId: verified.userId,
        issuer: verified.profile.issuer,
        subject: verified.profile.subject,
        verifier,
        requestId,
        redirect: cfg.redirect,
      };

      await sql.begin(async tx => {
        const ctx = await lockContext(tx, verified.id);
        assertMatchingLiveSession(ctx.live, ctx.closed, {
          id: verified.id,
          userId: verified.userId,
          issuer: verified.profile.issuer,
          subject: verified.profile.subject,
          tenant: verified.tenant,
        });
        await tx`
          INSERT INTO "musicPartnerFlows" ("id", "sessionId", "sealed", "expiresAt")
          VALUES (${flowId}, ${verified.id}, ${seal(flow, `musicPartnerFlows:${flowId}`)}, ${expiresAt})
        `;
      });

      const authorizationUrl = new URL("/oauth/tone/authorize", cfg.origin);
      authorizationUrl.search = new URLSearchParams({
        response_type: "code",
        client_id: cfg.clientId,
        redirect_uri: cfg.redirect,
        scope: "tone.music",
        state,
        code_challenge: createHash("sha256").update(verifier).digest("base64url"),
        code_challenge_method: "S256",
      }).toString();

      return { authorizationUrl: authorizationUrl.toString() };
    });
    triggerCleanup();
    return result;
  }

  async function callback(state: string, code?: string, error?: string): Promise<void> {
    if (!/^[A-Za-z0-9_-]{43}$/.test(state)) throw fail("音乐授权已失效", 400);
    const flowId = sha256Hex(state);
    const initialRows = (await sql`
      SELECT "sessionId"
      FROM "musicPartnerFlows"
      WHERE "id" = ${flowId}
    `) as { sessionId: string }[];
    const sessionId = initialRows[0]?.sessionId;
    if (!sessionId) throw fail("音乐授权已失效，请重新连接", 400);

    await serialize(sessionId, async () => {
      if (error || !code || code.length > 512 || /[\x00-\x20\x7f]/.test(code)) {
        await sql.begin(async tx => {
          const ctx = await lockContext(tx, sessionId);
          const found = ctx.flows.find(item => item.id === flowId);
          if (!found) return;
          if (found.flow.exchangeStartedAt) {
            const updated: Flow = { ...found.flow, cancelled: true };
            await tx`
              UPDATE "musicPartnerFlows"
              SET "sealed" = ${seal(updated, `musicPartnerFlows:${flowId}`)}
              WHERE "id" = ${flowId}
            `;
          } else {
            await tx`DELETE FROM "musicPartnerFlows" WHERE "id" = ${flowId}`;
          }
        });
        throw fail("音乐授权未完成，请重新连接", 400);
      }

      let authenticated: Awaited<ReturnType<typeof identity.authenticateStoredSession>>;
      try {
        authenticated = await identity.authenticateStoredSession(sessionId);
      } catch (authErr) {
        await sql.begin(async tx => {
          const ctx = await lockContext(tx, sessionId);
          const found = ctx.flows.find(item => item.id === flowId);
          if (!found) return;
          if (found.flow.exchangeStartedAt) {
            const updated: Flow = { ...found.flow, cancelled: true };
            await tx`
              UPDATE "musicPartnerFlows"
              SET "sealed" = ${seal(updated, `musicPartnerFlows:${flowId}`)}
              WHERE "id" = ${flowId}
            `;
          } else {
            await tx`DELETE FROM "musicPartnerFlows" WHERE "id" = ${flowId}`;
          }
        });
        throw authErr;
      }

      const prepResult = await sql.begin(async tx => {
        const ctx = await lockContext(tx, sessionId);
        const found = ctx.flows.find(item => item.id === flowId);
        if (!found) {
          return { ok: false as const, error: fail("音乐授权已失效，请重新连接", 400) };
        }
        const { flow, expiresAt } = found;

        if (flow.exchangeStartedAt) {
          const cancelled: Flow = { ...flow, cancelled: true };
          await tx`
            UPDATE "musicPartnerFlows"
            SET "sealed" = ${seal(cancelled, `musicPartnerFlows:${flowId}`)}
            WHERE "id" = ${flowId}
          `;
          return { ok: false as const, error: fail("音乐授权已失效，请重新连接", 400) };
        }

        if (flow.cancelled || expiresAt <= Date.now()) {
          await tx`DELETE FROM "musicPartnerFlows" WHERE "id" = ${flowId}`;
          return { ok: false as const, error: fail("音乐授权已失效，请重新连接", 400) };
        }

        if (
          ctx.closed ||
          !ctx.live ||
          ctx.live.tenant === "coda" ||
          ctx.live.userId !== authenticated.userId ||
          ctx.live.issuer !== authenticated.profile.issuer ||
          ctx.live.subject !== authenticated.profile.subject ||
          flow.userId !== ctx.live.userId ||
          flow.issuer !== ctx.live.issuer ||
          flow.subject !== ctx.live.subject
        ) {
          await tx`DELETE FROM "musicPartnerFlows" WHERE "id" = ${flowId}`;
          return { ok: false as const, error: fail("登录身份已失效，请重新登录", 401) };
        }

        let cfg: ReturnType<typeof requireConfig>;
        try {
          cfg = requireConfig(flow.issuer);
        } catch (cfgErr) {
          return { ok: false as const, error: cfgErr };
        }

        const updatedFlow: Flow = {
          ...flow,
          redirect: cfg.redirect,
          code,
          exchangeStartedAt: Date.now(),
        };
        await tx`
          UPDATE "musicPartnerFlows"
          SET "sealed" = ${seal(updatedFlow, `musicPartnerFlows:${flowId}`)}
          WHERE "id" = ${flowId}
        `;
        return { ok: true as const, flow: updatedFlow };
      });

      if (!prepResult.ok) throw prepResult.error;
      const prepared = prepResult.flow;

      let reply: InternalReply;
      try {
        reply = await sendInternal(prepared.issuer, `${accountPrefix}/oauth/token`, {
          method: "POST",
          body: {
            request_id: prepared.requestId,
            grant_type: "authorization_code",
            code: prepared.code,
            redirect_uri: prepared.redirect,
            code_verifier: prepared.verifier,
          },
        });
      } catch (err) {
        await sql.begin(async tx => {
          const ctx = await lockContext(tx, sessionId);
          const found = ctx.flows.find(item => item.id === flowId);
          if (!found) return;
          const cancelled: Flow = { ...found.flow, cancelled: true };
          await tx`
            UPDATE "musicPartnerFlows"
            SET "sealed" = ${seal(cancelled, `musicPartnerFlows:${flowId}`)}
            WHERE "id" = ${flowId}
          `;
        });
        throw err;
      }

      let parsed: Awaited<ReturnType<typeof parsePartnerTokenReply>>;
      try {
        parsed = await parsePartnerTokenReply(reply, prepared.issuer, sessionId, true);
      } catch (err) {
        const { code: errCode } = extractErrorCode(reply.data);
        const revocationQueued = Boolean((err as { revocationQueued?: boolean })?.revocationQueued);
        await sql.begin(async tx => {
          const ctx = await lockContext(tx, sessionId);
          const found = ctx.flows.find(item => item.id === flowId);
          if (!found) return;
          if (errCode === "invalid_grant" || revocationQueued) {
            await tx`DELETE FROM "musicPartnerFlows" WHERE "id" = ${flowId}`;
          } else {
            const cancelled: Flow = { ...found.flow, cancelled: true };
            await tx`
              UPDATE "musicPartnerFlows"
              SET "sealed" = ${seal(cancelled, `musicPartnerFlows:${flowId}`)}
              WHERE "id" = ${flowId}
            `;
          }
        });
        throw err;
      }

      const saveResult = await sql.begin(async tx => {
        const ctx = await lockContext(tx, sessionId);
        const found = ctx.flows.find(item => item.id === flowId);
        const sessionValid =
          !ctx.closed &&
          ctx.live &&
          ctx.live.tenant !== "coda" &&
          ctx.live.userId === prepared.userId &&
          ctx.live.issuer === prepared.issuer &&
          ctx.live.subject === prepared.subject;
        const flowValid =
          found &&
          !found.flow.cancelled &&
          found.expiresAt > Date.now() &&
          found.flow.requestId === prepared.requestId &&
          found.flow.code === prepared.code;
        const subjectMatches = parsed.userId === prepared.subject;

        if (!sessionValid || !flowValid || !subjectMatches) {
          await insertRevocationRow(tx, { issuer: prepared.issuer, token: parsed.token, sessionId }, parsed.expiresAt);
          if (found) {
            await tx`DELETE FROM "musicPartnerFlows" WHERE "id" = ${flowId}`;
          }
          if (!sessionValid) return { ok: false as const, error: fail("登录已失效，请重新登录", 401) };
          if (!flowValid) return { ok: false as const, error: fail("音乐授权已失效，请重新连接", 401) };
          return { ok: false as const, error: fail("音乐授权账号与当前登录账号不一致", 403) };
        }

        if (ctx.binding && ctx.binding.token !== parsed.token) {
          await insertRevocationRow(
            tx,
            { issuer: ctx.binding.issuer, token: ctx.binding.token, sessionId },
            ctx.binding.expiresAt,
          );
        }

        await tx`DELETE FROM "musicPartnerRevocations" WHERE "id" = ${parsed.revocationId}`;
        await saveBindingTx(tx, sessionId, {
          userId: prepared.userId,
          issuer: prepared.issuer,
          subject: prepared.subject,
          token: parsed.token,
          expiresAt: parsed.expiresAt,
        });
        await tx`DELETE FROM "musicPartnerFlows" WHERE "id" = ${flowId}`;
        return { ok: true as const };
      });

      if (!saveResult.ok) throw saveResult.error;
    });
  }

  async function disconnect(session: IdentitySession): Promise<void> {
    await serialize(session.id, async () => {
      await sql.begin(async tx => {
        const ctx = await lockContext(tx, session.id);
        if (
          ctx.binding &&
          (ctx.binding.userId !== session.userId ||
            ctx.binding.issuer !== session.profile.issuer ||
            ctx.binding.subject !== session.profile.subject)
        ) {
          throw fail("登录身份不一致", 401);
        }
        if (
          ctx.live &&
          (ctx.live.userId !== session.userId ||
            ctx.live.issuer !== session.profile.issuer ||
            ctx.live.subject !== session.profile.subject)
        ) {
          throw fail("登录身份不一致", 401);
        }
        await cancelContextTx(tx, session.id, ctx);
      });
    });
    triggerCleanup();
  }

  async function publicRequest(tenant: SiteId, kind: "catalog" | "settings"): Promise<Response> {
    if (tenant !== "siteA" && tenant !== "siteB") throw fail("不支持的音乐站点", 400);
    if (kind !== "catalog" && kind !== "settings") throw fail("不支持的音乐请求", 400);
    const site = sites.sites.find(item => item.id === tenant);
    if (!site) throw fail("不支持的音乐站点", 400);
    const cfg = requireConfig(site.origin);
    const path = kind === "catalog" ? `${accountPrefix}/catalog` : `${accountPrefix}/settings/public`;
    const reply = await sendInternal(site.origin, path, { method: "GET" });
    return toSanitizedResponse(reply, [cfg.secret]);
  }

  async function request(session: IdentitySession, path: string): Promise<Response> {
    const validatedPath = validateHistoryPath(path);
    if (!validatedPath) throw fail("不支持的音乐请求", 400);
    return serialize(session.id, async () => {
      const { issuer, token, secret } = await ensureSessionToken(session);
      const reply = await sendInternal(issuer, validatedPath, { method: "GET" }, token);
      if (reply.status === 401) {
        const { code } = extractErrorCode(reply.data);
        if (code === "invalid_session") {
          await sql.begin(async tx => {
            const ctx = await lockContext(tx, session.id);
            if (ctx.binding && ctx.binding.token === token) {
              await insertRevocationRow(
                tx,
                { issuer: ctx.binding.issuer, token: ctx.binding.token, sessionId: session.id },
                ctx.binding.expiresAt,
              );
              await tx`DELETE FROM "musicPartnerBindings" WHERE "id" = ${session.id}`;
            }
          });
          return toSanitizedResponse(reply, [secret, token], 409);
        }
        if (code === "invalid_signature") {
          return toSanitizedResponse(reply, [secret, token], 503);
        }
        return toSanitizedResponse(reply, [secret, token], 502);
      }
      if (reply.status >= 200 && reply.status < 300) {
        if (reply.data === null || typeof reply.data !== "object") {
          throw fail("音乐服务暂时不可用，请稍后再试", 502);
        }
        const sanitized = sanitizeJsonValue(reply.data, [secret, token]);
        checkHistoryMediaUrls(sanitized, allowedDownloadOrigins);
        return new Response(JSON.stringify(sanitized), {
          status: reply.status,
          headers: buildSafeHeaders(reply.headers),
        });
      }
      return toSanitizedResponse(reply, [secret, token]);
    });
  }

  return {
    configured: (issuer: string) => Boolean(config(issuer)),
    status: track(status),
    start: track(start),
    callback: track(callback),
    disconnect: track(disconnect),
    disconnectBySessionId: track(disconnectBySessionId),
    invalidateSession: track(invalidateSession),
    request: track(request),
    publicRequest: track(publicRequest),
    cleanup: trackedCleanup,
    async stop() {
      stopped = true;
      await Promise.allSettled([...active, ...(cleanupPending ? [cleanupPending] : [])]);
      if (pendingRevocations.size > 0) {
        await flushPendingRevocations();
      }
    },
  };
}

export type SsoMusicPartner = ReturnType<typeof createSsoMusicPartner>;
