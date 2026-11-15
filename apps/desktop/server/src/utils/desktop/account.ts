import { createCipheriv, createDecipheriv, createHash, randomBytes, timingSafeEqual } from "node:crypto";
import { createServer, type IncomingMessage, type Server, type ServerResponse } from "node:http";
import { dirname, resolve } from "node:path";
import { chmod, lstat, mkdir, readFile, readdir, rename, writeAtomic } from "@coda/file";
import {
  createOidcClient,
  createOidcRandom,
  createPkcePair,
  createSafeOutboundFetch,
  readResponseTextLimited,
  verifyEs256Jwt,
  type OidcAccessTokenClaims,
  type OidcIdTokenClaims,
  type OidcPublicJwk,
} from "@coda/identity/oidc";
import type { SiteEntitlement, TenantId } from "@coda/identity/types";
export type { TenantId };
import { z } from "zod";
import type { Request } from "express";
import { getRuntimePlatform } from "@/lib/platform";
import conf from "@/utils/conf";
import { isCloudRelayRequest, isMobileLinkRequest } from "@/utils/mobileLink";
import { filterHttpsLanAddresses, normalizeLanCertificatePem } from "@/utils/mobileLink/lanTls";
import { isLocalWorkspaceRequest } from "@/utils/workspace";
import { upgradeStoredState } from "@/utils/desktop/storedStateVersion";
import {
  accessRefreshWindowMs,
  accountStateVersion,
  clientId,
  credentialsSchema,
  gatewayAccessClaimsSchema,
  gatewayAccessEntrySchema,
  idClaimsSchema,
  jwksTtlMs,
  pendingRevocationSchema,
  pendingTtlMs,
  priceRatesSchema,
  profileSchema,
  refreshTokenValueSchema,
  serviceUnavailableMessage,
  sessionSchema,
  siteEntitlementSchema,
  siteEntrySchema,
  siteModelMetadataSchema,
  sitePricingSchema,
  stateSchema,
  storedAccountSchema,
  tenantSchema,
  workbenchAccessClaimsSchema,
  workbenchAccessEntrySchema,
  type AccountState,
  type DesktopAccountUser,
  type DesktopSiteEntry,
  type DesktopStoredSession,
  type StoredAccount,
} from "@/utils/desktop/accountSchemas";

export type { DesktopAccountUser, DesktopSiteEntry, DesktopStoredSession };

type AccountStore = Awaited<ReturnType<typeof prepareStorage>>;
type DesktopAudience = "codaGateway" | "codaWorkbench";

type PendingOutcome =
  | { state: "authenticated"; user: DesktopAccountUser; tenant: TenantId; completed: true }
  | { state: "denied"; message: string }
  | { state: "expired" }
  | { state: "failed"; message: string };

type PendingAuthSession = {
  issuer: string;
  origin: string;
  epoch: number;
  state: string;
  nonce: string;
  verifier: string;
  redirectUri: string;
  verificationUri: string;
  expiresAt: number;
  consumed: boolean;
  server: Server;
  timer: NodeJS.Timeout;
  exchangePromise?: Promise<void>;
  exchangeUncertain?: boolean;
  outcome?: PendingOutcome;
};

// 账号记录结构升级：键为"旧版本"，值把该版本的记录转成下一版本。当前只有版本 1，暂无转换。
const accountStateSteps: Parameters<typeof upgradeStoredState>[2] = {};

const storages = new Map<string, Promise<AccountStore>>();
const safeFetchers = new Map<string, typeof fetch>();
const safeAssetFetchers = new Map<string, typeof fetch>();
const jwksCache = new Map<string, { keys: OidcPublicJwk[]; expiresAt: number }>();
const refreshBlockedIssuers = new Set<string>();
const inflightExchanges = new Set<Promise<void>>();
const uncertainExchangeIssuers = new Set<string>();
let activePending: PendingAuthSession | null = null;
let authEpoch = 0;
let signingOutCount = 0;
let stateMutationSeq = 0;
let tail = Promise.resolve();

function blockIssuerRefresh(issuer: string) {
  refreshBlockedIssuers.add(issuer);
  stateMutationSeq += 1;
}

function unblockIssuerRefresh(issuer: string) {
  refreshBlockedIssuers.delete(issuer);
  stateMutationSeq += 1;
}

function serviceUnavailable(cause?: unknown) {
  return Object.assign(new Error(serviceUnavailableMessage, cause !== undefined ? { cause } : undefined), { status: 503 });
}

function unauthorized(message = "登录已失效，请重新登录", cause?: unknown) {
  return Object.assign(new Error(message, cause !== undefined ? { cause } : undefined), { status: 401 });
}

function normalizeClientError(error: unknown, fallbackMessage = "登录凭证校验失败"): Error & { status?: number } {
  const status = (error as { status?: number })?.status;
  if (typeof status === "number" && status >= 500) {
    return serviceUnavailable(error);
  }
  if (error instanceof Error) return error as Error & { status?: number };
  return Object.assign(new Error(fallbackMessage), { status: 401 });
}

export function guard(req: Request) {
  if (!req.app.locals.desktop && !getRuntimePlatform().mobile && getRuntimePlatform().os === "ohos") {
    throw Object.assign(new Error("此接口仅在本机客户端中可用"), { status: 404 });
  }
  // 设备互联与云端接力的请求已由网关或中继核对；账号与供应商管理接口在入口处已拒绝，这里只放行模型与生成。
  if (isMobileLinkRequest(req) || isCloudRelayRequest(req)) return;
  if (
    !["127.0.0.1", "localhost", "[::1]"].includes(req.hostname) ||
    req.get("x-coda-desktop") !== "1" ||
    !isLocalWorkspaceRequest(req)
  ) {
    throw Object.assign(new Error("仅允许本机客户端管理账号"), { status: 403 });
  }
}

export function ssoOrigin(): string {
  const value = (process.env.CODA_DESKTOP_ACCOUNT_ORIGIN ?? process.env.codaAccountOrigin ?? "").trim();
  if (!value) {
    throw new Error("客户端 SSO 服务地址不能为空");
  }
  return readRootOrigin(value);
}

// Web 工作台（云端接力中继、素材上传等 /api/cloud 接口）可部署在独立域名；未配置时与 SSO 同源。
export function workbenchOrigin(): string {
  const value = (process.env.CODA_DESKTOP_WORKBENCH_ORIGIN ?? process.env.codaWorkbenchOrigin ?? "").trim();
  return value ? readRootOrigin(value) : ssoOrigin();
}

// 网关可部署在独立域名；未配置时与 SSO 同源。
export function gatewayOrigin(): string {
  const value = (process.env.CODA_DESKTOP_GATEWAY_ORIGIN ?? process.env.codaGatewayOrigin ?? "").trim();
  return value ? readRootOrigin(value) : ssoOrigin();
}

function readRootOrigin(value: string): string {
  let url: URL;
  try {
    url = new URL(value);
  } catch {
    throw new Error("客户端账号服务地址必须为有效的 HTTPS 站点根地址");
  }
  const isLoopback = ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
  const allowLoopbackHttp = process.env.NODE_ENV !== "production" && isLoopback && url.protocol === "http:";
  if (
    url.username ||
    url.password ||
    url.search ||
    url.hash ||
    url.pathname !== "/" ||
    (url.protocol !== "https:" && !allowLoopbackHttp)
  ) {
    throw new Error("客户端账号服务地址必须为 HTTPS 站点根地址");
  }
  return url.origin;
}

function oidcIssuer(origin = ssoOrigin()): string {
  return `${origin}/oidc`;
}

function outboundFetch(origin: string): typeof fetch {
  let fetcher = safeFetchers.get(origin);
  if (!fetcher) {
    fetcher = createSafeOutboundFetch([origin], 2 * 1024 * 1024, {
      forbiddenStatus: 503,
      forbiddenMessage: serviceUnavailableMessage,
      timeoutMs: 30000,
      connectTimeoutMs: 4000,
      allowFakeIp: true,
    });
    safeFetchers.set(origin, fetcher);
  }
  return fetcher;
}

function outboundAssetFetch(origin: string): typeof fetch {
  let fetcher = safeAssetFetchers.get(origin);
  if (!fetcher) {
    fetcher = createSafeOutboundFetch([origin], 200 * 1024 * 1024, {
      forbiddenStatus: 503,
      forbiddenMessage: serviceUnavailableMessage,
      timeoutMs: 600000,
      allowFakeIp: true,
    });
    safeAssetFetchers.set(origin, fetcher);
  }
  return fetcher;
}

function oidcClient(origin: string, redirectUri?: string) {
  return createOidcClient({
    issuer: oidcIssuer(origin),
    clientId: clientId,
    redirectUri,
    fetchRequest: outboundFetch(origin),
  });
}

function hasRequiredScope(scope: string, required: string): boolean {
  return scope.split(/\s+/).filter(Boolean).includes(required);
}

function expectedScopeForAudience(audience: DesktopAudience): string {
  return audience === "codaGateway" ? "coda.gateway" : "coda.workbench";
}

function extractJwtKid(token: string): string | null {
  const parts = token.split(".");
  if (parts.length !== 3 || !parts[0]) return null;
  try {
    const header = JSON.parse(Buffer.from(parts[0], "base64url").toString("utf8")) as { kid?: unknown };
    return typeof header.kid === "string" && header.kid.length > 0 ? header.kid : null;
  } catch {
    return null;
  }
}

async function getJwks(origin: string, forceReload = false): Promise<OidcPublicJwk[]> {
  const issuer = oidcIssuer(origin);
  const cached = jwksCache.get(issuer);
  if (!forceReload && cached && cached.expiresAt > Date.now()) {
    return cached.keys;
  }
  try {
    const { keys } = await oidcClient(origin).jwks();
    jwksCache.set(issuer, { keys, expiresAt: Date.now() + jwksTtlMs });
    return keys;
  } catch (error) {
    if (!forceReload && cached && cached.keys.length > 0) {
      return cached.keys;
    }
    throw error;
  }
}

async function verifyIdTokenWithJwks({
  origin,
  token,
  expectedNonce,
  ignoreExpiration = false,
}: {
  origin: string;
  token: string;
  expectedNonce?: string;
  ignoreExpiration?: boolean;
}): Promise<z.infer<typeof idClaimsSchema>> {
  const issuer = oidcIssuer(origin);
  const kid = extractJwtKid(token);
  let keys = await getJwks(origin, false);
  if (kid && !keys.some(k => k.kid === kid)) {
    keys = await getJwks(origin, true);
  }
  const rawClaims = verifyEs256Jwt({
    token,
    keys,
    issuer,
    audience: clientId,
    expectedTyp: "JWT",
    expectedNonce,
    ignoreExpiration,
  });
  const parsed = idClaimsSchema.safeParse(rawClaims);
  if (!parsed.success) {
    throw unauthorized("ID 令牌声明无效");
  }
  if (expectedNonce !== undefined && parsed.data.nonce !== expectedNonce) {
    throw unauthorized("ID 令牌 nonce 不匹配");
  }
  return parsed.data;
}

async function verifyAccessTokenWithJwks({
  origin,
  token,
  audience,
  expectedIdentity,
}: {
  origin: string;
  token: string;
  audience: DesktopAudience;
  expectedIdentity: { sub: string; sid: string; tenant: TenantId };
}): Promise<OidcAccessTokenClaims & { sub: string; aud: DesktopAudience; azp: "codaDesktop" }> {
  const issuer = oidcIssuer(origin);
  const kid = extractJwtKid(token);
  let keys = await getJwks(origin, false);
  if (kid && !keys.some(k => k.kid === kid)) {
    keys = await getJwks(origin, true);
  }
  const rawClaims = verifyEs256Jwt({
    token,
    keys,
    issuer,
    audience,
    expectedTyp: "at+jwt",
  });
  const schema = audience === "codaGateway" ? gatewayAccessClaimsSchema : workbenchAccessClaimsSchema;
  const parsed = schema.safeParse(rawClaims);
  if (!parsed.success) {
    throw unauthorized("访问令牌声明无效");
  }
  const claims = parsed.data;
  if (
    claims.sub !== expectedIdentity.sub ||
    claims.sid !== expectedIdentity.sid ||
    claims.tenant !== expectedIdentity.tenant
  ) {
    throw unauthorized("访问令牌与当前登录身份不一致");
  }
  const requiredScope = expectedScopeForAudience(audience);
  if (!hasRequiredScope(claims.scope, requiredScope)) {
    throw unauthorized("访问令牌缺少必要权限范围");
  }
  return claims;
}

function validateStoredAccountConsistency(issuer: string, account: StoredAccount): StoredAccount {
  if (account.issuer !== issuer || account.clientId !== clientId) {
    throw new Error("账号记录签发方不匹配");
  }
  const idClaims = account.idClaims;
  if (
    idClaims.iss !== issuer ||
    idClaims.azp !== clientId ||
    idClaims.sub !== account.userId ||
    idClaims.sid !== account.sid ||
    idClaims.tenant !== account.tenant ||
    idClaims.nonce !== account.nonce
  ) {
    throw new Error("账号身份声明不一致");
  }
  const audMatch = Array.isArray(idClaims.aud) ? idClaims.aud.includes(clientId) : idClaims.aud === clientId;
  if (!audMatch) {
    throw new Error("账号身份受众不匹配");
  }
  for (const audience of ["codaGateway", "codaWorkbench"] as const) {
    const entry = account.accessTokens[audience];
    if (!entry) continue;
    if (
      entry.claims.iss !== issuer ||
      entry.claims.aud !== audience ||
      entry.claims.azp !== clientId ||
      entry.claims.sub !== account.userId ||
      entry.claims.sid !== account.sid ||
      entry.claims.tenant !== account.tenant ||
      !hasRequiredScope(entry.claims.scope, expectedScopeForAudience(audience))
    ) {
      throw new Error("已缓存访问令牌声明不一致");
    }
  }
  return account;
}

// 文件名和 AAD 按 OIDC issuer 区分，不包含 tenantHint，单活动 SSO 会话密封存储。
async function prepareStorage(issuer: string) {
  const directory = resolve(dirname(conf.path), "account");
  await mkdir(directory, { recursive: true, mode: 0o700 });
  if ((await lstat(directory)).isSymbolicLink()) throw new Error("账号存储目录不能为符号链接");
  await chmod(directory, 0o700);
  const keyPath = resolve(directory, "key");
  try {
    await lstat(keyPath);
  } catch (cause) {
    if ((cause as NodeJS.ErrnoException).code !== "ENOENT") throw cause;
    if ((await readdir(directory)).some(name => /^state[a-f0-9]{64}\.json$/.test(name))) {
      throw new Error("账号存储密钥缺失，请恢复备份");
    }
    await writeAtomic(keyPath, randomBytes(32), { exclusive: true, mode: 0o600 }).catch((error: NodeJS.ErrnoException) => {
      if (error.code !== "EEXIST") throw error;
    });
  }
  const info = await lstat(keyPath);
  if (!info.isFile() || info.isSymbolicLink()) throw new Error("账号密钥必须为普通文件");
  await chmod(keyPath, 0o600);
  const key = await readFile(keyPath);
  if (key.byteLength !== 32) throw new Error("账号存储密钥无效，请恢复备份");
  const path = resolve(directory, `state${createHash("sha256").update(issuer).digest("hex")}.json`);
  const context = Buffer.from(`desktopAccount:${issuer}`);

  let cachedState: { mtimeMs: number; size: number; json: string } | undefined;
  let writeRevision = 0;

  async function ensureSafeStatePath() {
    const current = await lstat(path).catch((error: NodeJS.ErrnoException) => {
      if (error.code === "ENOENT") return null;
      throw error;
    });
    if (current && (!current.isFile() || current.isSymbolicLink())) {
      throw new Error("账号记录必须为普通文件");
    }
    return current;
  }

  async function read(): Promise<AccountState> {
    const readRevision = writeRevision;
    const current = await ensureSafeStatePath();
    if (!current) {
      if (readRevision === writeRevision) cachedState = undefined;
      return {};
    }
    if ((current.mode & 0o777) !== 0o600) {
      const missingOnChmod = await chmod(path, 0o600).then(
        () => false,
        (error: NodeJS.ErrnoException) => {
          if (error.code === "ENOENT") return true;
          throw error;
        },
      );
      if (missingOnChmod) {
        if (readRevision === writeRevision) cachedState = undefined;
        return {};
      }
    }
    if (
      readRevision === writeRevision &&
      cachedState &&
      cachedState.mtimeMs === current.mtimeMs &&
      cachedState.size === current.size
    ) {
      return JSON.parse(cachedState.json) as AccountState;
    }
    let rawFileText: string | null;
    try {
      rawFileText = await readFile(path, "utf8");
    } catch (error) {
      if ((error as NodeJS.ErrnoException)?.code === "ENOENT") {
        if (readRevision === writeRevision) cachedState = undefined;
        return {};
      }
      if (readRevision === writeRevision) cachedState = undefined;
      throw new Error("账号记录无法解密，请恢复原密钥；已有记录未清空", { cause: error });
    }
    let decrypted: string;
    try {
      const [nonce, tag, data] = JSON.parse(rawFileText) as string[];
      const cipher = createDecipheriv("aes-256-gcm", key, Buffer.from(nonce!, "base64"));
      cipher.setAAD(context);
      cipher.setAuthTag(Buffer.from(tag!, "base64"));
      decrypted = Buffer.concat([cipher.update(Buffer.from(data!, "base64")), cipher.final()]).toString("utf8");
    } catch (cause) {
      if (readRevision === writeRevision) cachedState = undefined;
      throw new Error("账号记录无法解密，请恢复原密钥；已有记录未清空", { cause });
    }
    // 解密成功后先按版本升级；记录来自更新版本（降级使用）时在这里抛错，不改动文件。
    let raw: unknown;
    try {
      raw = JSON.parse(decrypted);
    } catch {
      raw = undefined;
    }
    const upgraded = upgradeStoredState(raw, accountStateVersion, accountStateSteps, "账号记录");
    try {
      const parsed = stateSchema.parse(upgraded);
      if (parsed.account) {
        validateStoredAccountConsistency(issuer, parsed.account);
      }
      if (parsed.pendingRevocations?.some(item => item.issuer !== issuer)) {
        throw new Error("待撤销记录签发方不匹配");
      }
      if (readRevision === writeRevision) {
        cachedState = { mtimeMs: current.mtimeMs, size: current.size, json: JSON.stringify(parsed) };
      }
      return parsed;
    } catch (cause) {
      // 密钥正常、内容却转不成当前结构（如改名前的旧记录）：登录凭据可重新登录恢复，旧文件改名保留后按未登录处理。
      // 旧记录里待撤销的令牌随之不再自动撤销，只在服务端自然过期；改名后的文件仍可人工查看。
      writeRevision += 1;
      stateMutationSeq += 1;
      cachedState = undefined;
      const stale = `${path}.stale-${Date.now()}`;
      await rename(path, stale).catch((err: NodeJS.ErrnoException) => {
        if (err.code !== "ENOENT") throw err;
      });
      stateMutationSeq += 1;
      console.warn(`账号记录结构已过期，已保留为 ${stale} 并按未登录处理：`, cause);
      return {};
    }
  }

  async function save(state: AccountState) {
    if ((await lstat(directory)).isSymbolicLink()) throw new Error("账号存储目录不能为符号链接");
    await ensureSafeStatePath();
    const validated = stateSchema.parse({ ...state, version: accountStateVersion });
    if (validated.account) {
      validateStoredAccountConsistency(issuer, validated.account);
    }
    if (validated.pendingRevocations?.some(item => item.issuer !== issuer)) {
      throw new Error("待撤销记录签发方不匹配");
    }
    const serialized = JSON.stringify(validated);
    const nonce = randomBytes(12);
    const cipher = createCipheriv("aes-256-gcm", key, nonce);
    cipher.setAAD(context);
    const data = Buffer.concat([cipher.update(serialized, "utf8"), cipher.final()]);
    writeRevision += 1;
    const saveRevision = writeRevision;
    stateMutationSeq += 1;
    cachedState = undefined;
    await writeAtomic(
      path,
      JSON.stringify([nonce, cipher.getAuthTag(), data].map(bytes => bytes.toString("base64"))),
      { mode: 0o600 },
    );
    stateMutationSeq += 1;
    const info = await lstat(path).catch(() => null);
    if (writeRevision === saveRevision) {
      cachedState = info ? { mtimeMs: info.mtimeMs, size: info.size, json: serialized } : undefined;
    }
  }

  return { read, save };
}

function storageFor(issuer: string) {
  let store = storages.get(issuer);
  if (!store) {
    store = prepareStorage(issuer);
    storages.set(issuer, store);
    void store.catch(() => {
      if (storages.get(issuer) === store) storages.delete(issuer);
    });
  }
  return store;
}

function serial<T>(run: (ctx: { origin: string; issuer: string; store: AccountStore; epoch: number }) => Promise<T>): Promise<T> {
  const capturedEpoch = authEpoch;
  const result = tail.then(async () => {
    const origin = ssoOrigin();
    const issuer = oidcIssuer(origin);
    const store = await storageFor(issuer);
    return run({ origin, issuer, store, epoch: capturedEpoch });
  });
  tail = result.then(
    () => {},
    () => {},
  );
  return result;
}

// 本机已持久化账号状态的无锁一致性快照读取：不排队等待慢网络刷新，同时通过退出计数与前后代次+状态变更序号双检防止跨代次或 ABA 撕裂。
async function readConsistentAccountState(): Promise<{
  origin: string;
  issuer: string;
  account: StoredAccount | undefined;
  epoch: number;
}> {
  const origin = ssoOrigin();
  const issuer = oidcIssuer(origin);
  const store = await storageFor(issuer);
  for (let attempt = 0; attempt < 3; attempt++) {
    if (signingOutCount > 0 || refreshBlockedIssuers.has(issuer)) {
      return { origin, issuer, account: undefined, epoch: authEpoch };
    }
    const capturedEpoch = authEpoch;
    const capturedSeq = stateMutationSeq;
    const state = await store.read();
    if (signingOutCount > 0 || refreshBlockedIssuers.has(issuer)) {
      return { origin, issuer, account: undefined, epoch: authEpoch };
    }
    if (capturedEpoch === authEpoch && capturedSeq === stateMutationSeq) {
      return { origin, issuer, account: state.account, epoch: capturedEpoch };
    }
  }
  return serial(async ({ origin: o, issuer: iss, store: s, epoch }) => {
    if (signingOutCount > 0 || refreshBlockedIssuers.has(iss) || epoch !== authEpoch) {
      return { origin: o, issuer: iss, account: undefined, epoch: authEpoch };
    }
    const state = await s.read();
    return { origin: o, issuer: iss, account: state.account, epoch };
  });
}

const refreshTransientCooldownMs = 5_000;
const refreshRateLimitDefaultCooldownMs = 10_000;
const refreshRateLimitMaxCooldownMs = 30_000;

type RefreshFailureCooldown = {
  until: number;
  startedAt: number;
  status: number;
  message: string;
};
const refreshFailureCooldowns = new Map<string, RefreshFailureCooldown>();

function refreshCooldownKey(
  account: Pick<StoredAccount, "issuer" | "userId" | "tenant" | "sid">,
  epoch: number,
  audience: DesktopAudience,
): string {
  return `${account.issuer}\n${account.userId}\n${account.tenant}\n${account.sid}\n${epoch}\n${audience}`;
}

function clearRefreshCooldownsForIssuer(issuer?: string) {
  if (!issuer) {
    refreshFailureCooldowns.clear();
    return;
  }
  const prefix = `${issuer}\n`;
  for (const key of refreshFailureCooldowns.keys()) {
    if (key.startsWith(prefix)) refreshFailureCooldowns.delete(key);
  }
}

function clearManualGatewayRefreshCooldowns() {
  const now = Date.now();
  for (const [key, entry] of refreshFailureCooldowns.entries()) {
    if (key.endsWith("\ncodaGateway") && entry.status !== 429 && now - entry.startedAt >= 1_000) {
      refreshFailureCooldowns.delete(key);
    }
  }
}

function userFromAccount(account: StoredAccount): DesktopAccountUser {
  return {
    id: account.userId,
    username: account.idClaims.preferred_username,
    displayName: account.idClaims.name,
    tenant: account.tenant,
    ...(account.idClaims.email ? { email: account.idClaims.email } : {}),
  };
}

function pendingView(pending: PendingAuthSession | null, issuer: string) {
  if (!pending || pending.issuer !== issuer || pending.consumed || pending.expiresAt <= Date.now()) {
    return null;
  }
  return {
    verificationUri: pending.verificationUri,
    expiresAt: pending.expiresAt,
  };
}

function closePendingSession(pending: PendingAuthSession | null) {
  if (!pending) return;
  clearTimeout(pending.timer);
  try {
    pending.server.close();
  } catch {
    // 忽略重复关闭
  }
  try {
    pending.server.closeAllConnections?.();
  } catch {
    // 忽略连接清理错误
  }
  if (activePending === pending) {
    activePending = null;
  }
}

async function revokeRefreshQuietly(origin: string, token: string | undefined): Promise<boolean> {
  if (!token) return true;
  try {
    await oidcClient(origin).revoke(token);
    return true;
  } catch {
    return false;
  }
}

function computeAccessExpiresAt(claims: OidcAccessTokenClaims, expiresInSeconds: number, now = Date.now()): number {
  return Math.min(claims.exp * 1000, now + expiresInSeconds * 1000);
}

function stagePendingRevocation(state: AccountState, account: StoredAccount | undefined, extraToken?: string, issuerOverride?: string) {
  const issuer = account?.issuer ?? issuerOverride;
  if (!issuer) return;
  const tokens = [extraToken, account?.refreshToken, account?.revocationToken].filter(
    (value): value is string => typeof value === "string" && refreshTokenValueSchema.safeParse(value).success,
  );
  if (tokens.length === 0) return;
  const queue = [...(state.pendingRevocations ?? [])];
  for (const token of tokens) {
    if (!queue.some(item => item.token === token)) {
      queue.push({
        issuer,
        ...(account ? { userId: account.userId, tenant: account.tenant, sid: account.sid } : {}),
        token,
      });
    }
  }
  state.pendingRevocations = queue;
}

async function flushPendingRevocations(origin: string, store: AccountStore, state: AccountState): Promise<boolean> {
  const queue = state.pendingRevocations ?? [];
  if (queue.length === 0) return true;
  const remaining: typeof queue = [];
  for (const item of queue) {
    const ok = await revokeRefreshQuietly(origin, item.token);
    if (!ok) remaining.push(item);
  }
  if (remaining.length !== queue.length) {
    if (remaining.length > 0) {
      state.pendingRevocations = remaining;
    } else {
      delete state.pendingRevocations;
    }
    await store.save(state);
  }
  return remaining.length === 0;
}

var accountChangeListeners: Set<() => void> | undefined;

function getAccountChangeListeners() {
  if (!accountChangeListeners) accountChangeListeners = new Set();
  return accountChangeListeners;
}

export function onAccountChange(listener: () => void): () => void {
  const listeners = getAccountChangeListeners();
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function notifyAccountChange() {
  for (const listener of getAccountChangeListeners()) {
    try {
      listener();
    } catch {
      // 忽略监听器异常
    }
  }
}

function abortAllGatewayModelsInflight() {
  const reason = unauthorized("登录已失效，请重新登录");
  for (const entry of gatewayModelsInflight.values()) {
    entry.controller.abort(reason);
  }
  gatewayModelsInflight.clear();
}

async function clearActiveAccount(store: AccountStore, state: AccountState, origin?: string, extraToken?: string) {
  const hadAccount = Boolean(state.account);
  clearRefreshCooldownsForIssuer(state.account?.issuer);
  gatewayModelsCache = undefined;
  abortAllGatewayModelsInflight();
  stagePendingRevocation(state, state.account, extraToken);
  delete state.account;
  await store.save(state);
  if (origin) {
    await flushPendingRevocations(origin, store, state).catch(() => false);
  }
  if (hadAccount) {
    notifyAccountChange();
  }
}

async function ensureValidCachedAccess(
  origin: string,
  account: StoredAccount,
  audience: DesktopAudience,
): Promise<{ token: string; claims: OidcAccessTokenClaims; expiresAt: number } | null> {
  const cached = account.accessTokens[audience];
  if (!cached) return null;
  if (cached.expiresAt <= Date.now() + accessRefreshWindowMs) {
    return null;
  }
  try {
    const verifiedClaims = await verifyAccessTokenWithJwks({
      origin,
      token: cached.token,
      audience,
      expectedIdentity: {
        sub: account.userId,
        sid: account.sid,
        tenant: account.tenant,
      },
    });
    const expiresAt = Math.min(cached.expiresAt, verifiedClaims.exp * 1000);
    if (expiresAt <= Date.now() + accessRefreshWindowMs) {
      return null;
    }
    return { token: cached.token, claims: verifiedClaims, expiresAt };
  } catch (error) {
    const status = (error as { status?: number })?.status;
    if (typeof status === "number" && status >= 500) {
      throw error;
    }
    return null;
  }
}

const permanentRefreshOauthErrors = new Set([
  "invalid_grant",
  "invalid_client",
  "unauthorized_client",
  "access_denied",
  "invalid_request",
  "unsupported_grant_type",
  "invalid_scope",
  "invalid_token",
  "login_required",
  "interaction_required",
  "consent_required",
]);

function isPermanentRefreshFailure(error: unknown): boolean {
  if ((error as { upstreamNotAccepted?: boolean })?.upstreamNotAccepted === true) {
    return false;
  }
  const status = (error as { status?: number })?.status;
  const httpStatus = (error as { httpStatus?: number })?.httpStatus;
  const oauthError = (error as { oauthError?: string })?.oauthError;
  if (
    (error as { refreshUnconsumed?: boolean })?.refreshUnconsumed === true &&
    oauthError !== "invalid_grant" &&
    oauthError !== "invalid_client" &&
    httpStatus !== 401
  ) {
    return false;
  }
  if (typeof oauthError === "string" && permanentRefreshOauthErrors.has(oauthError)) {
    return true;
  }
  return status === 401 || httpStatus === 400 || httpStatus === 401;
}

async function rotateRefreshForAudience({
  origin,
  issuer,
  store,
  state,
  audience,
  epoch,
}: {
  origin: string;
  issuer: string;
  store: AccountStore;
  state: AccountState;
  audience: DesktopAudience;
  epoch: number;
}): Promise<{ token: string; claims: OidcAccessTokenClaims; expiresAt: number }> {
  const account = state.account;
  if (!account) throw unauthorized("尚未登录账号");
  if (refreshBlockedIssuers.has(issuer)) {
    throw unauthorized("登录已失效，请重新登录");
  }
  if (epoch !== authEpoch) {
    throw unauthorized("登录状态已变更，请重试");
  }
  const refreshToken = account.refreshToken;
  if (!refreshToken) {
    blockIssuerRefresh(issuer);
    await clearActiveAccount(store, state, origin).catch(() => {});
    throw unauthorized("登录凭据已过期，请重新登录");
  }

  const preservedTokens: StoredAccount["accessTokens"] = { ...account.accessTokens };
  delete preservedTokens[audience];
  account.accessTokens = { ...preservedTokens };
  account.revocationToken = refreshToken;

  let tokenResponse: Awaited<ReturnType<ReturnType<typeof oidcClient>["refreshToken"]>>;
  try {
    tokenResponse = await oidcClient(origin).refreshToken({
      refreshToken,
      audience,
    });
  } catch (error) {
    const status = (error as { status?: number })?.status;
    const oauthError = (error as { oauthError?: string })?.oauthError;
    if (!isPermanentRefreshFailure(error)) {
      // 非 OAuth 400/401 永久拒绝（含网络超时、连接或响应断流、429、5xx 及反代异常）统一保留 refreshToken，交由外层冷却后重试。
      account.refreshToken = refreshToken;
      account.revocationToken = refreshToken;
      account.accessTokens = { ...preservedTokens };
      await store.save(state);
      if (status === 429) {
        throw normalizeClientError(error, "请求过于频繁，请稍后再试");
      }
      throw serviceUnavailable(error);
    }
    if (
      audience === "codaWorkbench" &&
      status === 403 &&
      oauthError !== "invalid_grant" &&
      oauthError !== "invalid_client"
    ) {
      account.refreshToken = refreshToken;
      account.revocationToken = refreshToken;
      account.accessTokens = { ...preservedTokens };
      await store.save(state);
      throw normalizeClientError(error, "当前账号暂不支持获取工作台令牌");
    }
    blockIssuerRefresh(issuer);
    await clearActiveAccount(store, state, origin, refreshToken).catch(() => {});
    throw normalizeClientError(error, "登录已失效，请重新登录");
  }

  const nextRefreshToken = tokenResponse.refresh_token;
  if (!nextRefreshToken || !refreshTokenValueSchema.safeParse(nextRefreshToken).success) {
    account.refreshToken = refreshToken;
    account.revocationToken = refreshToken;
    account.accessTokens = { ...preservedTokens };
    await store.save(state);
    throw serviceUnavailable();
  }

  if (epoch !== authEpoch) {
    await clearActiveAccount(store, state, origin, nextRefreshToken).catch(() => {});
    throw unauthorized("登录已取消，请重新登录");
  }

  // 先持久化已轮换的新刷新令牌，防止后续 JWKS 校验遇到瞬时网络错误时丢失唯一有效的新刷新令牌。
  account.refreshToken = nextRefreshToken;
  account.revocationToken = nextRefreshToken;
  await store.save(state);

  try {
    const now = Date.now();
    const accessClaims = await verifyAccessTokenWithJwks({
      origin,
      token: tokenResponse.access_token,
      audience,
      expectedIdentity: {
        sub: account.userId,
        sid: account.sid,
        tenant: account.tenant,
      },
    });
    const accessExpiresAt = computeAccessExpiresAt(accessClaims, tokenResponse.expires_in, now);

    if (tokenResponse.id_token) {
      const nextIdClaims = await verifyIdTokenWithJwks({
        origin,
        token: tokenResponse.id_token,
      });
      if (
        nextIdClaims.sub !== account.userId ||
        nextIdClaims.sid !== account.sid ||
        nextIdClaims.tenant !== account.tenant
      ) {
        throw unauthorized("刷新后的身份声明与当前账号不一致");
      }
      account.idToken = tokenResponse.id_token;
      account.idClaims = nextIdClaims;
      if (nextIdClaims.nonce) {
        account.nonce = nextIdClaims.nonce;
      }
    }

    if (audience === "codaGateway") {
      account.accessTokens.codaGateway = {
        token: tokenResponse.access_token,
        claims: gatewayAccessClaimsSchema.parse(accessClaims),
        expiresAt: accessExpiresAt,
      };
    } else {
      account.accessTokens.codaWorkbench = {
        token: tokenResponse.access_token,
        claims: workbenchAccessClaimsSchema.parse(accessClaims),
        expiresAt: accessExpiresAt,
      };
    }

    if (epoch !== authEpoch) {
      await clearActiveAccount(store, state, origin, nextRefreshToken).catch(() => {});
      throw unauthorized("登录已取消，请重新登录");
    }

    await store.save(state);
    return {
      token: tokenResponse.access_token,
      claims: accessClaims,
      expiresAt: accessExpiresAt,
    };
  } catch (error) {
    const status = (error as { status?: number })?.status;
    if (typeof status === "number" && status >= 500) {
      throw normalizeClientError(error, serviceUnavailableMessage);
    }
    blockIssuerRefresh(issuer);
    await clearActiveAccount(store, state, origin, nextRefreshToken).catch(() => {});
    throw normalizeClientError(error, "登录已失效，请重新登录");
  }
}

async function ensureAudienceAccessToken({
  origin,
  issuer,
  store,
  state,
  audience,
  epoch,
}: {
  origin: string;
  issuer: string;
  store: AccountStore;
  state: AccountState;
  audience: DesktopAudience;
  epoch: number;
}): Promise<{ token: string; claims: OidcAccessTokenClaims; expiresAt: number; account: StoredAccount }> {
  if (refreshBlockedIssuers.has(issuer)) {
    throw unauthorized("登录已失效，请重新登录");
  }
  const account = state.account;
  if (!account) {
    throw unauthorized("尚未登录账号");
  }
  const cooldownKey = refreshCooldownKey(account, epoch, audience);
  const recordTransientCooldown = (error: unknown) => {
    const status = (error as { status?: number })?.status;
    const now = Date.now();
    if (status === 429) {
      const retryAfterSeconds = (error as { retryAfterSeconds?: number })?.retryAfterSeconds;
      const cooldownMs = retryAfterSeconds && Number.isFinite(retryAfterSeconds)
        ? Math.min(Math.max(retryAfterSeconds * 1000, refreshTransientCooldownMs), refreshRateLimitMaxCooldownMs)
        : refreshRateLimitDefaultCooldownMs;
      refreshFailureCooldowns.set(cooldownKey, {
        until: now + cooldownMs,
        startedAt: now,
        status: 429,
        message: error instanceof Error && error.message ? error.message : "请求过于频繁，请稍后再试",
      });
    } else if (typeof status === "number" && status >= 500) {
      refreshFailureCooldowns.set(cooldownKey, {
        until: now + refreshTransientCooldownMs,
        startedAt: now,
        status: 503,
        message: serviceUnavailableMessage,
      });
    }
  };
  let cached: { token: string; claims: OidcAccessTokenClaims; expiresAt: number } | null;
  const activeCooldown = refreshFailureCooldowns.get(cooldownKey);
  if (activeCooldown) {
    if (Date.now() < activeCooldown.until) {
      throw Object.assign(new Error(activeCooldown.message), { status: activeCooldown.status });
    }
    refreshFailureCooldowns.delete(cooldownKey);
  }
  try {
    cached = await ensureValidCachedAccess(origin, account, audience);
  } catch (error) {
    recordTransientCooldown(error);
    throw error;
  }
  if (cached) {
    refreshFailureCooldowns.delete(cooldownKey);
    return { ...cached, account };
  }
  if (account.accessTokens[audience]) {
    delete account.accessTokens[audience];
  }
  try {
    const refreshed = await rotateRefreshForAudience({
      origin,
      issuer,
      store,
      state,
      audience,
      epoch,
    });
    refreshFailureCooldowns.delete(cooldownKey);
    return { ...refreshed, account: state.account! };
  } catch (error) {
    recordTransientCooldown(error);
    throw error;
  }
}

function buildGatewaySession(
  account: StoredAccount,
  gatewayAccess: { token: string; expiresAt: number },
): DesktopStoredSession {
  return sessionSchema.parse({
    userId: account.userId,
    tenant: account.tenant,
    profile: {
      issuer: account.issuer,
      subject: account.userId,
      username: account.idClaims.preferred_username,
      displayName: account.idClaims.name,
    },
    credentials: {
      accessToken: gatewayAccess.token,
      expiresAt: gatewayAccess.expiresAt,
      sessionId: account.sid,
    },
    expiresAt: gatewayAccess.expiresAt,
  });
}

function hasDuplicateRawHostHeader(rawHeaders: readonly string[]): boolean {
  let hostCount = 0;
  for (let i = 0; i < rawHeaders.length; i += 2) {
    if (rawHeaders[i]?.toLowerCase() === "host") {
      hostCount += 1;
      if (hostCount > 1) return true;
    }
  }
  return hostCount !== 1;
}

function parseStrictCallbackQuery(rawUrl: string): URLSearchParams | null {
  const qIndex = rawUrl.indexOf("?");
  const pathname = qIndex === -1 ? rawUrl : rawUrl.slice(0, qIndex);
  if (pathname !== "/oidc/callback") return null;
  const search = qIndex === -1 ? "" : rawUrl.slice(qIndex + 1);
  if (search.includes("#")) return null;
  const params = new URLSearchParams(search);
  const seen = new Set<string>();
  for (const [key] of params.entries()) {
    if (seen.has(key)) return null;
    seen.add(key);
  }
  return params;
}

function constantTimeStateMatch(expected: string, actual: string): boolean {
  const a = Buffer.from(expected, "utf8");
  const b = Buffer.from(actual, "utf8");
  if (a.length !== b.length) return false;
  return timingSafeEqual(a, b);
}

function sendCallbackHtml(res: ServerResponse, statusCode: number, title: string, detail: string) {
  const body = `<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover"><title>${title}</title></head><body><h3>${title}</h3><p>${detail}</p></body></html>`;
  res.writeHead(statusCode, {
    "Content-Type": "text/html; charset=utf-8",
    "Cache-Control": "no-store",
    Connection: "close",
  });
  res.end(body);
}

function removeUncertainExchange(state: AccountState, exchangeId: string) {
  if (!state.uncertainExchanges) return;
  const next = state.uncertainExchanges.filter(id => id !== exchangeId);
  if (next.length > 0) {
    state.uncertainExchanges = next;
  } else {
    delete state.uncertainExchanges;
  }
}

async function exchangeCodeAndStoreAccount({
  origin,
  issuer,
  epoch,
  redirectUri,
  verifier,
  nonce,
  code,
  isStillValid,
  onUncertainExchange,
}: {
  origin: string;
  issuer: string;
  epoch: number;
  redirectUri: string;
  verifier: string;
  nonce: string;
  code: string;
  isStillValid?: () => boolean;
  onUncertainExchange?: () => void;
}): Promise<{ user: DesktopAccountUser; tenant: TenantId } | null> {
  const client = oidcClient(origin, redirectUri);
  const exchangeId = createOidcRandom();
  let exchangedRefreshToken: string | undefined;
  try {
    await serial(async ({ store }) => {
      const state = await store.read();
      const list = new Set(state.uncertainExchanges ?? []);
      list.add(exchangeId);
      state.uncertainExchanges = [...list];
      await store.save(state);
    });

    const now = Date.now();
    let tokenRes: Awaited<ReturnType<typeof client.exchangeCode>>;
    try {
      tokenRes = await client.exchangeCode({
        code,
        codeVerifier: verifier,
        overrideRedirectUri: redirectUri,
        audience: "codaGateway",
      });
    } catch (exchangeErr) {
      const status = (exchangeErr as { status?: number })?.status;
      if (status === 400 || status === 401 || status === 403) {
        await serial(async ({ store }) => {
          const state = await store.read();
          removeUncertainExchange(state, exchangeId);
          await store.save(state);
        });
      } else {
        onUncertainExchange?.();
        uncertainExchangeIssuers.add(issuer);
      }
      throw exchangeErr;
    }
    exchangedRefreshToken = tokenRes.refresh_token;
    if (!exchangedRefreshToken || !refreshTokenValueSchema.safeParse(exchangedRefreshToken).success) {
      onUncertainExchange?.();
      uncertainExchangeIssuers.add(issuer);
      throw unauthorized("认证服务未返回有效刷新令牌");
    }

    await serial(async ({ store }) => {
      const state = await store.read();
      stagePendingRevocation(state, undefined, exchangedRefreshToken, issuer);
      removeUncertainExchange(state, exchangeId);
      await store.save(state);
    });

    if (epoch !== authEpoch || (isStillValid && !isStillValid())) {
      await serial(async ({ store }) => {
        const state = await store.read();
        await flushPendingRevocations(origin, store, state).catch(() => false);
      });
      return null;
    }

    if (!tokenRes.id_token) {
      throw unauthorized("认证服务未返回身份令牌");
    }

    const idClaims = await verifyIdTokenWithJwks({
      origin,
      token: tokenRes.id_token,
      expectedNonce: nonce,
      ignoreExpiration: false,
    });

    const gatewayClaims = await verifyAccessTokenWithJwks({
      origin,
      token: tokenRes.access_token,
      audience: "codaGateway",
      expectedIdentity: {
        sub: idClaims.sub,
        sid: idClaims.sid,
        tenant: idClaims.tenant,
      },
    });
    const gatewayExpiresAt = computeAccessExpiresAt(gatewayClaims, tokenRes.expires_in, now);

    return await serial(async ({ issuer: currentIssuer, store }) => {
      const state = await store.read();
      if (epoch !== authEpoch || currentIssuer !== issuer || (isStillValid && !isStillValid())) {
        await flushPendingRevocations(origin, store, state).catch(() => false);
        return null;
      }
      if (state.account) {
        await flushPendingRevocations(origin, store, state).catch(() => false);
        throw Object.assign(new Error("当前已有登录账号，请先退出后再试"), { status: 409 });
      }
      const newAccount: StoredAccount = {
        issuer,
        clientId: clientId,
        userId: idClaims.sub,
        tenant: idClaims.tenant,
        sid: idClaims.sid,
        idToken: tokenRes.id_token!,
        idClaims,
        nonce,
        accessTokens: {
          codaGateway: {
            token: tokenRes.access_token,
            claims: gatewayAccessClaimsSchema.parse(gatewayClaims),
            expiresAt: gatewayExpiresAt,
          },
        },
        refreshToken: exchangedRefreshToken,
        revocationToken: exchangedRefreshToken,
      };
      unblockIssuerRefresh(issuer);
      clearRefreshCooldownsForIssuer(issuer);
      if (state.pendingRevocations) {
        const filtered = state.pendingRevocations.filter(item => item.token !== exchangedRefreshToken);
        if (filtered.length > 0) {
          state.pendingRevocations = filtered;
        } else {
          delete state.pendingRevocations;
        }
      }
      state.account = newAccount;
      await store.save(state);
      await flushPendingRevocations(origin, store, state).catch(() => false);
      notifyAccountChange();
      return {
        user: userFromAccount(newAccount),
        tenant: newAccount.tenant,
      };
    });
  } catch (error) {
    if (exchangedRefreshToken && refreshTokenValueSchema.safeParse(exchangedRefreshToken).success) {
      await serial(async ({ store }) => {
        const state = await store.read();
        if (state.account?.revocationToken === exchangedRefreshToken) {
          await clearActiveAccount(store, state, origin, exchangedRefreshToken);
          return;
        }
        stagePendingRevocation(state, undefined, exchangedRefreshToken, issuer);
        removeUncertainExchange(state, exchangeId);
        await store.save(state);
        await flushPendingRevocations(origin, store, state).catch(() => false);
      }).catch(async () => {
        uncertainExchangeIssuers.add(issuer);
        await revokeRefreshQuietly(origin, exchangedRefreshToken);
      });
    } else {
      await revokeRefreshQuietly(origin, exchangedRefreshToken);
    }
    throw error;
  }
}

async function completeCallbackExchange(pending: PendingAuthSession, code: string) {
  try {
    const completed = await exchangeCodeAndStoreAccount({
      origin: pending.origin,
      issuer: pending.issuer,
      epoch: pending.epoch,
      redirectUri: pending.redirectUri,
      verifier: pending.verifier,
      nonce: pending.nonce,
      code,
      isStillValid: () => activePending === pending,
      onUncertainExchange: () => {
        pending.exchangeUncertain = true;
      },
    });
    if (completed && pending.epoch === authEpoch && activePending === pending) {
      pending.outcome = {
        state: "authenticated",
        user: completed.user,
        tenant: completed.tenant,
        completed: true,
      };
    }
  } catch (error) {
    if ((error as { status?: number })?.status === 409 && pending.epoch === authEpoch && activePending === pending) {
      pending.outcome = { state: "failed", message: "当前已有登录账号，请先退出后再试" };
      return;
    }
    const normalized = normalizeClientError(error, "登录验证失败，请重新发起登录");
    if (pending.epoch === authEpoch && activePending === pending) {
      pending.outcome = {
        state: "failed",
        message: normalized.status && normalized.status >= 500 ? serviceUnavailableMessage : "登录验证失败，请重新发起登录",
      };
    }
  }
}

async function createLoopbackPendingSession(origin: string, issuer: string, epoch: number, tenantHint?: TenantId): Promise<PendingAuthSession> {
  const stateParam = createOidcRandom();
  const nonce = createOidcRandom();
  const pkce = createPkcePair();

  const server = createServer();
  const port = await new Promise<number>((resolvePort, rejectPort) => {
    const onError = (err: Error) => {
      server.close();
      rejectPort(err);
    };
    server.once("error", onError);
    server.listen(0, "127.0.0.1", () => {
      server.removeListener("error", onError);
      const addr = server.address();
      if (!addr || typeof addr === "string" || !addr.port) {
        server.close();
        rejectPort(new Error("无法分配本机回调端口"));
        return;
      }
      resolvePort(addr.port);
    });
  });

  const redirectUri = `http://127.0.0.1:${port}/oidc/callback`;
  const expectedHost = `127.0.0.1:${port}`;
  const verificationUri = oidcClient(origin, redirectUri).buildAuthorizeUrl({
    state: stateParam,
    nonce,
    codeChallenge: pkce.challenge,
    scope: "openid profile email offline_access coda.gateway coda.workbench",
    tenantHint,
    audience: "codaGateway",
    // 浏览器里已有 SSO 会话时先显示账号选择页，避免退出后再次登录被静默登回上一个账号。
    prompt: "select_account",
    overrideRedirectUri: redirectUri,
  });

  const expiresAt = Date.now() + pendingTtlMs;
  const pending: PendingAuthSession = {
    issuer,
    origin,
    epoch,
    state: stateParam,
    nonce,
    verifier: pkce.verifier,
    redirectUri,
    verificationUri,
    expiresAt,
    consumed: false,
    server,
    timer: setTimeout(() => {
      if (!pending.consumed) {
        pending.consumed = true;
        pending.outcome = { state: "expired" };
      }
      try {
        pending.server.close();
      } catch {
        // 忽略
      }
      try {
        pending.server.closeAllConnections?.();
      } catch {
        // 忽略
      }
    }, pendingTtlMs),
  };
  pending.timer.unref?.();

  const handleRequest = (req: IncomingMessage, res: ServerResponse) => {
    try {
      if (req.method !== "GET") {
        sendCallbackHtml(res, 405, "请求方法不被允许", "仅支持 GET 回调请求。");
        return;
      }
      if (hasDuplicateRawHostHeader(req.rawHeaders) || req.headers.host !== expectedHost) {
        sendCallbackHtml(res, 400, "无效的回调主机", "回调 Host 头校验失败。");
        return;
      }
      const params = parseStrictCallbackQuery(req.url ?? "");
      if (!params) {
        sendCallbackHtml(res, 400, "无效的回调地址", "回调路径或查询参数不合法。");
        return;
      }
      if (pending.consumed || pending.expiresAt <= Date.now() || pending.epoch !== authEpoch || activePending !== pending) {
        sendCallbackHtml(res, 410, "登录会话已结束", "请返回客户端重新发起登录。");
        return;
      }
      const receivedState = params.get("state");
      if (!receivedState || !constantTimeStateMatch(pending.state, receivedState)) {
        sendCallbackHtml(res, 400, "状态校验失败", "登录 state 不匹配，请返回客户端重试。");
        return;
      }
      const errorCode = params.get("error");
      const code = params.get("code");
      if ((errorCode && code) || (!errorCode && !code)) {
        sendCallbackHtml(res, 400, "回调参数无效", "缺少有效的授权结果。");
        return;
      }

      pending.consumed = true;
      clearTimeout(pending.timer);
      try {
        pending.server.close();
      } catch {
        // 忽略
      }
      res.once("finish", () => {
        try {
          pending.server.closeAllConnections?.();
        } catch {
          // 忽略
        }
      });

      if (errorCode) {
        pending.outcome =
          errorCode === "access_denied"
            ? { state: "denied", message: "已取消授权登录" }
            : { state: "failed", message: "登录未完成，请重新发起登录" };
        sendCallbackHtml(res, 200, "登录未完成", "你可以关闭此窗口并返回客户端。");
        return;
      }

      if (!code || code.length > 1024) {
        pending.outcome = { state: "failed", message: "授权码无效，请重新发起登录" };
        sendCallbackHtml(res, 400, "授权码无效", "请返回客户端重新发起登录。");
        return;
      }

      sendCallbackHtml(res, 200, "授权已提交", "正在完成客户端登录，请返回应用查看结果。");
      const promise = completeCallbackExchange(pending, code);
      pending.exchangePromise = promise;
      inflightExchanges.add(promise);
      void promise.finally(() => inflightExchanges.delete(promise));
    } catch {
      if (!pending.consumed) {
        pending.consumed = true;
        clearTimeout(pending.timer);
        pending.outcome = { state: "failed", message: "处理登录回调时出错，请重试" };
        try {
          pending.server.close();
        } catch {
          // 忽略
        }
      }
      if (!res.headersSent) {
        sendCallbackHtml(res, 500, "处理回调失败", "请关闭此窗口并返回桌面客户端重试。");
      }
      try {
        pending.server.closeAllConnections?.();
      } catch {
        // 忽略
      }
    }
  };

  server.on("request", handleRequest);
  return pending;
}

const sitesListResponseSchema = z.object({
  code: z.literal(200),
  data: z.array(siteEntrySchema).length(3),
});

const defaultSsoSites: DesktopSiteEntry[] = [
  { id: "coda", label: "Coda Bot 账号", available: true },
  { id: "siteA", label: "AITREEZ", available: true },
  { id: "siteB", label: "🍑Code", available: true },
];
const ssoSitesTtlMs = 60_000;
const ssoSitesFailureCooldownMs = 15_000;
const ssoSitesColdWaitMs = 3_500;
const ssoSitesCache = new Map<string, { sites: DesktopSiteEntry[]; expiresAt: number }>();
const ssoSitesInflight = new Map<string, Promise<DesktopSiteEntry[]>>();
const ssoSitesCooldownUntil = new Map<string, number>();

async function fetchSsoSites(origin: string): Promise<DesktopSiteEntry[]> {
  const cached = ssoSitesCache.get(origin);
  let response: Response;
  let text: string;
  try {
    response = await outboundFetch(origin)(`${origin}/api/sso/sites/list`, {
      method: "GET",
      headers: {
        Accept: "application/json",
        Origin: origin,
      },
      redirect: "error",
      signal: AbortSignal.timeout(10000),
    });
    text = await readResponseTextLimited(response);
  } catch (error) {
    ssoSitesCooldownUntil.set(origin, Date.now() + ssoSitesFailureCooldownMs);
    if (cached) return cached.sites;
    throw serviceUnavailable(error);
  }
  if (!response.ok) {
    ssoSitesCooldownUntil.set(origin, Date.now() + ssoSitesFailureCooldownMs);
    if (cached) return cached.sites;
    if (response.status >= 500) throw serviceUnavailable();
    throw Object.assign(new Error("获取账号站点列表失败"), { status: response.status });
  }
  let json: unknown;
  try {
    json = JSON.parse(text);
  } catch (error) {
    ssoSitesCooldownUntil.set(origin, Date.now() + ssoSitesFailureCooldownMs);
    if (cached) return cached.sites;
    throw serviceUnavailable(error);
  }
  const parsed = sitesListResponseSchema.safeParse(json);
  if (!parsed.success) {
    ssoSitesCooldownUntil.set(origin, Date.now() + ssoSitesFailureCooldownMs);
    if (cached) return cached.sites;
    throw serviceUnavailable();
  }
  const ids = new Set(parsed.data.data.map(item => item.id));
  if (ids.size !== 3 || !ids.has("coda") || !ids.has("siteA") || !ids.has("siteB")) {
    ssoSitesCooldownUntil.set(origin, Date.now() + ssoSitesFailureCooldownMs);
    if (cached) return cached.sites;
    throw serviceUnavailable();
  }
  const sites = parsed.data.data.map(item => ({
    id: item.id,
    label: item.label,
    available: item.available,
    ...(item.options !== undefined ? { options: item.options } : {}),
  }));
  ssoSitesCooldownUntil.delete(origin);
  ssoSitesCache.set(origin, { sites, expiresAt: Date.now() + ssoSitesTtlMs });
  return sites;
}

function refreshSsoSitesSingleflight(origin: string): Promise<DesktopSiteEntry[]> {
  let inflight = ssoSitesInflight.get(origin);
  if (!inflight) {
    inflight = fetchSsoSites(origin).finally(() => {
      if (ssoSitesInflight.get(origin) === inflight) ssoSitesInflight.delete(origin);
    });
    ssoSitesInflight.set(origin, inflight);
  }
  return inflight;
}

// 公共站点列表不进入账号串行队列：命中缓存立即返回（过期时后台单飞刷新），首次冷启动限时等待并回退固定三站点，不因远端抖动使本机状态接口 503。
async function resolveSsoSites(origin: string): Promise<DesktopSiteEntry[]> {
  const now = Date.now();
  const cached = ssoSitesCache.get(origin);
  if (cached) {
    if (cached.expiresAt <= now && (ssoSitesCooldownUntil.get(origin) ?? 0) <= now) {
      void refreshSsoSitesSingleflight(origin).catch(() => {});
    }
    return cached.sites;
  }
  if ((ssoSitesCooldownUntil.get(origin) ?? 0) > now) {
    return defaultSsoSites;
  }
  const task = refreshSsoSitesSingleflight(origin);
  void task.catch(() => {});
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      task,
      new Promise<DesktopSiteEntry[]>(resolveFallback => {
        timer = setTimeout(() => resolveFallback(ssoSitesCache.get(origin)?.sites ?? defaultSsoSites), ssoSitesColdWaitMs);
      }),
    ]);
  } catch {
    return ssoSitesCache.get(origin)?.sites ?? defaultSsoSites;
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

export async function status(_tenantHint?: TenantId) {
  if (inflightExchanges.size > 0) {
    await Promise.allSettled([...inflightExchanges]);
  }
  const origin = ssoOrigin();
  const [localSnapshot, sites] = await Promise.all([
    (async () => {
      const { issuer, account } = await readConsistentAccountState();
      const user = account ? userFromAccount(account) : undefined;
      return {
        signedIn: Boolean(account),
        tenant: account?.tenant ?? null,
        ...(user ? { user } : {}),
        pending: account || signingOutCount > 0 ? null : pendingView(activePending, issuer),
      };
    })(),
    resolveSsoSites(origin),
  ]);
  return {
    enabled: true,
    origin,
    sites,
    ...localSnapshot,
  };
}

export async function start(tenantHint?: TenantId) {
  const parsedHint = tenantHint !== undefined ? tenantSchema.parse(tenantHint) : undefined;
  if (signingOutCount > 0) throw Object.assign(new Error("正在退出登录，请稍后再试"), { status: 409 });
  while (inflightExchanges.size > 0) {
    await Promise.allSettled([...inflightExchanges]);
  }
  return serial(async ({ origin, issuer, store, epoch }) => {
    if (epoch !== authEpoch || inflightExchanges.size > 0 || signingOutCount > 0) {
      throw unauthorized("登录状态已变更，请重试");
    }
    const state = await store.read();
    if (state.account) {
      throw Object.assign(new Error("请先退出当前账号"), { status: 409 });
    }
    unblockIssuerRefresh(issuer);
    clearRefreshCooldownsForIssuer(issuer);
    if (activePending) {
      if (
        activePending.issuer === issuer &&
        !activePending.consumed &&
        activePending.expiresAt > Date.now()
      ) {
        return pendingView(activePending, issuer)!;
      }
      closePendingSession(activePending);
    }
    const pending = await createLoopbackPendingSession(origin, issuer, epoch, parsedHint);
    if (epoch !== authEpoch) {
      closePendingSession(pending);
      throw unauthorized("登录已取消，请重试");
    }
    activePending = pending;
    return pendingView(pending, issuer)!;
  });
}

export async function poll(_tenantHint?: TenantId) {
  if (inflightExchanges.size > 0) {
    await Promise.allSettled([...inflightExchanges]);
  }
  return serial(async ({ issuer, store }) => {
    const state = await store.read();
    if (state.account) {
      const completed = Boolean(
        activePending &&
          activePending.issuer === issuer &&
          activePending.outcome?.state === "authenticated",
      );
      if (activePending && activePending.issuer === issuer) {
        closePendingSession(activePending);
      }
      const user = userFromAccount(state.account);
      return {
        state: "authenticated" as const,
        user,
        tenant: state.account.tenant,
        ...(completed ? { completed: true as const } : {}),
      };
    }

    const pending = activePending && activePending.issuer === issuer ? activePending : null;
    if (!pending) {
      return { state: "expired" as const };
    }

    if (pending.outcome) {
      const outcome = pending.outcome;
      closePendingSession(pending);
      return outcome;
    }

    if (pending.expiresAt <= Date.now()) {
      closePendingSession(pending);
      return { state: "expired" as const };
    }

    if (pending.consumed && pending.exchangePromise) {
      return { state: "pending" as const };
    }

    return { state: "pending" as const };
  });
}

export async function me(_tenantHint?: TenantId): Promise<DesktopAccountUser> {
  if (inflightExchanges.size > 0) {
    await Promise.allSettled([...inflightExchanges]);
  }
  const { account } = await readConsistentAccountState();
  if (!account) {
    throw unauthorized("尚未登录账号");
  }
  return userFromAccount(account);
}

export async function logout(_tenantHint?: TenantId): Promise<{ upstreamSignedOut: boolean }> {
  signingOutCount += 1;
  authEpoch += 1;
  stateMutationSeq += 1;
  refreshFailureCooldowns.clear();
  gatewayModelsCache = undefined;
  abortAllGatewayModelsInflight();
  const priorPending = activePending;
  closePendingSession(activePending);
  try {
    while (inflightExchanges.size > 0) {
      await Promise.allSettled([...inflightExchanges]);
    }
    return await serial(async ({ origin, issuer, store }) => {
      unblockIssuerRefresh(issuer);
      clearRefreshCooldownsForIssuer(issuer);
      const state = await store.read();
      const hadAccount = Boolean(state.account);
      stagePendingRevocation(state, state.account);
      delete state.account;
      await store.save(state);
      const flushed = await flushPendingRevocations(origin, store, state);
      if (hadAccount) {
        notifyAccountChange();
      }
      const hasUncertain = Boolean(
        priorPending?.exchangeUncertain ||
          uncertainExchangeIssuers.has(issuer) ||
          (state.uncertainExchanges && state.uncertainExchanges.length > 0),
      );
      return { upstreamSignedOut: flushed && !hasUncertain };
    });
  } finally {
    signingOutCount -= 1;
    stateMutationSeq += 1;
  }
}

function assertBoundTenant(accountTenant: TenantId, requestedTenant?: TenantId) {
  if (requestedTenant === undefined) return;
  const parsedTenant = tenantSchema.parse(requestedTenant);
  if (accountTenant !== parsedTenant) {
    throw Object.assign(new Error("当前登录账号不属于所选租户，请切换租户重新登录"), { status: 403 });
  }
}

export async function siteSession(tenant?: TenantId): Promise<DesktopStoredSession> {
  const requiredTenant = tenant !== undefined ? tenantSchema.parse(tenant) : undefined;
  return serial(async ({ origin, issuer, store, epoch }) => {
    const state = await store.read();
    if (!state.account) {
      throw unauthorized("尚未登录账号");
    }
    assertBoundTenant(state.account.tenant, requiredTenant);
    const gatewayAccess = await ensureAudienceAccessToken({
      origin,
      issuer,
      store,
      state,
      audience: "codaGateway",
      epoch,
    });
    return buildGatewaySession(gatewayAccess.account, gatewayAccess);
  });
}

export { siteSession as gatewaySession };

export async function gatewayVideoRequest(session: DesktopStoredSession, requestId: string, modelId: string, signal?: AbortSignal) {
  z.uuid().parse(requestId);
  const origin = gatewayOrigin();
  const response = await outboundFetch(origin)(`${origin}/v1/requests/${encodeURIComponent(requestId)}`, {
    method: "GET",
    headers: { Authorization: `Bearer ${session.credentials.accessToken}`, Accept: "application/json", Origin: origin },
    redirect: "error",
    signal,
  });
  if (!response.ok) {
    await response.body?.cancel().catch(() => {});
    throw Object.assign(new Error(response.status >= 500 ? serviceUnavailableMessage : "原视频请求暂时无法确认，请勿重复提交"), { status: response.status });
  }
  let payload: unknown;
  try { payload = JSON.parse(await readResponseTextLimited(response)); }
  catch (cause) { throw serviceUnavailable(cause); }
  const parsed = z.object({
    object: z.literal("request"), id: z.uuid(), requestId: z.uuid(), modelId: z.string(),
    mediaType: z.literal("video"), state: z.enum(["running", "succeeded", "failed", "cancelled", "unknown"]),
    taskBound: z.boolean().optional(),
  }).safeParse(payload);
  if (!parsed.success || parsed.data.requestId !== requestId || parsed.data.modelId !== modelId) throw serviceUnavailable();
  if (parsed.data.state === "failed" || parsed.data.state === "cancelled") {
    throw Object.assign(new Error("原视频任务未成功"), { status: 409, upstreamTerminal: true });
  }
  return parsed.data.taskBound ? parsed.data.id : null;
}

export async function gatewayDownloadPolicy(session: DesktopStoredSession, requestId: string, signal?: AbortSignal) {
  z.uuid().parse(requestId);
  const origin = gatewayOrigin();
  const response = await outboundFetch(origin)(`${origin}/v1/requests/${encodeURIComponent(requestId)}/downloadPolicy`, {
    headers: { Authorization: `Bearer ${session.credentials.accessToken}`, Accept: "application/json", Origin: origin },
    signal,
  });
  if (!response.ok) {
    await response.body?.cancel().catch(() => {});
    throw Object.assign(new Error(response.status >= 500 ? serviceUnavailableMessage : "生成素材下载策略不可用，请查询原任务"), { status: response.status });
  }
  let payload: unknown;
  try { payload = JSON.parse(await readResponseTextLimited(response)); }
  catch { throw serviceUnavailable(); }
  const parsed = z.strictObject({
    requestId: z.uuid(), taskId: z.uuid(), userId: z.uuid(), tenant: tenantSchema, sessionId: z.string().min(1),
    mediaType: z.enum(["video", "audio", "music"]), origins: z.array(z.string().max(2048)).max(256),
  }).safeParse(payload);
  if (!parsed.success || parsed.data.requestId !== requestId || parsed.data.userId !== session.userId
    || parsed.data.tenant !== session.tenant || parsed.data.sessionId !== session.credentials.sessionId) throw serviceUnavailable();
  const origins = parsed.data.origins.map(value => {
    let url: URL;
    try { url = new URL(value); } catch { throw serviceUnavailable(); }
    if (url.protocol !== "https:" || url.origin !== value || url.username || url.password || url.pathname !== "/" || url.search || url.hash) throw serviceUnavailable();
    return url.origin;
  });
  return { taskId: parsed.data.taskId, mediaType: parsed.data.mediaType, origins };
}

export async function gatewayAccessToken(tenant?: TenantId): Promise<string> {
  const session = await siteSession(tenant);
  return session.credentials.accessToken;
}

const gatewayModelItemSchema = z.object({
  id: z.string().min(1).max(256),
  label: z.string().max(256).optional(),
  modelSpec: z.unknown().optional(),
  metadata: siteModelMetadataSchema.optional(),
});

// 站点模型同时属于多个分组时每个分组各占一条，条数与字节上限按此放宽，避免整份列表被拒。
const gatewayModelsMaxItems = 8192;
const gatewayModelsMaxBytes = 8 * 1024 * 1024;
const gatewayModelsListSchema = z.object({
  object: z.literal("list").optional(),
  data: z.array(gatewayModelItemSchema).max(gatewayModelsMaxItems),
});

// 网关模型列表短时缓存：Agent 每步调用模型、开场白和意图复核都要查一次目录，同一登录会话 30 秒内复用，省掉重复的网关往返。
// 只缓存成功结果，按 issuer、用户、租户与 sid 区分，登录切换或会话变化后自然失效；命中时仍取当前会话（令牌可能已刷新）。
// fresh 跳过缓存直接查网关并刷新缓存：页面目录请求用它，SSO 后台换绑分组渠道或上下架模型后不必重启即可生效。
// ACT: 只留最近一份；Agent 后台调用最多晚 30 秒看到变化。
type GatewayModelsData = {
  session: DesktopStoredSession;
  modelIds: string[];
  modelMetadata: Record<string, z.infer<typeof siteModelMetadataSchema>>;
  stale?: boolean;
};

type GatewayModelsInflightEntry = {
  controller: AbortController;
  waiters: number;
  promise: Promise<GatewayModelsData>;
};

const gatewayModelsTtl = 30000;
let gatewayModelsCache: {
  key: string;
  expires: number;
  session: DesktopStoredSession;
  modelIds: string[];
  modelMetadata: Record<string, z.infer<typeof siteModelMetadataSchema>>;
} | undefined;
const gatewayModelsInflight = new Map<string, GatewayModelsInflightEntry>();

async function waitGatewayModelsInflight(
  entry: GatewayModelsInflightEntry,
  signal?: AbortSignal,
): Promise<GatewayModelsData> {
  signal?.throwIfAborted();
  entry.waiters += 1;
  if (!signal) {
    try {
      return await entry.promise;
    } finally {
      entry.waiters -= 1;
    }
  }
  let settled = false;
  let onAbort = () => {};
  try {
    return await Promise.race([
      entry.promise,
      new Promise<never>((_, reject) => {
        onAbort = () => {
          if (settled) return;
          settled = true;
          entry.waiters -= 1;
          if (entry.waiters <= 0) {
            entry.controller.abort(signal.reason);
          }
          reject(signal.reason ?? new DOMException("The operation was aborted.", "AbortError"));
        };
        signal.addEventListener("abort", onAbort, { once: true });
        if (signal.aborted) onAbort();
      }),
    ]);
  } catch (error) {
    if (signal.aborted) throw signal.reason ?? error;
    throw error;
  } finally {
    signal.removeEventListener("abort", onAbort);
    if (!settled) {
      settled = true;
      entry.waiters -= 1;
    }
  }
}

function isTransientGatewayModelsError(error: unknown): boolean {
  const status = (error as { status?: number })?.status;
  return status === 429 || (typeof status === "number" && status >= 500);
}

async function resolveStaleGatewayModelsFallback(
  origin: string,
  capturedEpoch: number,
  requiredTenant?: TenantId,
): Promise<GatewayModelsData | null> {
  const fallback = gatewayModelsCache;
  if (!fallback || authEpoch !== capturedEpoch || signingOutCount > 0) return null;
  const latest = await readConsistentAccountState();
  if (!latest.account || latest.epoch !== capturedEpoch || signingOutCount > 0) return null;
  if (requiredTenant !== undefined && latest.account.tenant !== requiredTenant) return null;
  const latestKey = [
    origin,
    latest.issuer,
    latest.account.userId,
    latest.account.tenant,
    latest.account.sid ?? "",
    String(capturedEpoch),
  ].join("\n");
  if (fallback.key !== latestKey) return null;
  return {
    session: fallback.session,
    modelIds: fallback.modelIds,
    modelMetadata: fallback.modelMetadata,
    stale: true,
  };
}

export async function listGatewayModels(
  tenant?: TenantId,
  signal?: AbortSignal,
  fresh = false,
): Promise<GatewayModelsData> {
  signal?.throwIfAborted();
  if (fresh) {
    clearManualGatewayRefreshCooldowns();
  }
  const requiredTenant = tenant !== undefined ? tenantSchema.parse(tenant) : undefined;
  const capturedEpoch = authEpoch;
  const origin = gatewayOrigin();
  let initialSession: DesktopStoredSession;
  try {
    initialSession = await siteSession(requiredTenant);
  } catch (error) {
    if (!signal?.aborted && isTransientGatewayModelsError(error)) {
      const staleData = await resolveStaleGatewayModelsFallback(origin, capturedEpoch, requiredTenant);
      if (staleData) return staleData;
    }
    throw error;
  }
  signal?.throwIfAborted();
  if (authEpoch !== capturedEpoch || signingOutCount > 0) {
    throw unauthorized("登录状态已变更，请重试");
  }
  const initialIdentity = {
    issuer: initialSession.profile.issuer,
    userId: initialSession.userId,
    tenant: initialSession.tenant,
    sid: initialSession.credentials.sessionId,
  };
  const cacheKey = [
    origin,
    initialIdentity.issuer,
    initialIdentity.userId,
    initialIdentity.tenant,
    initialIdentity.sid ?? "",
    String(capturedEpoch),
  ].join("\n");
  const cached = gatewayModelsCache;
  if (!fresh && cached?.key === cacheKey && cached.expires > Date.now()) {
    signal?.throwIfAborted();
    return { session: initialSession, modelIds: cached.modelIds, modelMetadata: cached.modelMetadata };
  }
  const inflightKey = `${cacheKey}\n${fresh ? "1" : "0"}`;
  let entry = gatewayModelsInflight.get(inflightKey);
  if (!entry || entry.controller.signal.aborted) {
    const controller = new AbortController();
    const nextEntry: GatewayModelsInflightEntry = {
      controller,
      waiters: 0,
      promise: (async () => {
        let session = initialSession;
        try {
          let response!: Response;
          let text = "";
          for (let attempt = 0; attempt < 2; attempt++) {
            if (attempt > 0) {
              const retrySession = await siteSession(initialIdentity.tenant);
              if (
                authEpoch !== capturedEpoch ||
                signingOutCount > 0 ||
                retrySession.profile.issuer !== initialIdentity.issuer ||
                retrySession.userId !== initialIdentity.userId ||
                retrySession.tenant !== initialIdentity.tenant ||
                retrySession.credentials.sessionId !== initialIdentity.sid
              ) {
                throw unauthorized("登录状态已变更，请重试");
              }
              session = retrySession;
            }
            const issuer = session.profile.issuer;
            const sid = session.credentials.sessionId;
            const gatewayToken = session.credentials.accessToken;
            const effectiveSignal = AbortSignal.any([controller.signal, AbortSignal.timeout(20000)]);
            try {
              response = await outboundFetch(origin)(`${origin}/v1/models`, {
                method: "GET",
                headers: {
                  Authorization: `Bearer ${gatewayToken}`,
                  Accept: "application/json",
                  Origin: origin,
                },
                redirect: "error",
                signal: effectiveSignal,
              });
              text = await readResponseTextLimited(response, gatewayModelsMaxBytes);
            } catch (error) {
              if (controller.signal.aborted) throw controller.signal.reason ?? error;
              throw serviceUnavailable(error);
            }
            if (response.status !== 401) break;
            await serial(async ({ issuer: currentIssuer, store }) => {
              if (currentIssuer !== issuer) return;
              const state = await store.read();
              if (
                state.account?.sid === sid &&
                state.account?.accessTokens.codaGateway?.token === gatewayToken
              ) {
                delete state.account.accessTokens.codaGateway;
                await store.save(state);
              }
            });
            if (attempt > 0) {
              throw unauthorized("登录凭证已过期，请重试");
            }
          }

          if (!response.ok) {
            if (response.status >= 500) throw serviceUnavailable();
            let errMsg = "获取模型列表失败";
            try {
              const parsedErr = z.object({ error: z.object({ message: z.string().optional() }).optional(), message: z.string().optional() }).safeParse(JSON.parse(text));
              if (parsedErr.success) {
                errMsg = parsedErr.data.error?.message || parsedErr.data.message || errMsg;
              }
            } catch {
              // 忽略解析错误
            }
            throw Object.assign(new Error(errMsg), { status: response.status });
          }

          let json: unknown;
          try {
            json = JSON.parse(text);
          } catch (error) {
            throw serviceUnavailable(error);
          }

          const parsed = gatewayModelsListSchema.safeParse(json);
          if (!parsed.success) {
            throw serviceUnavailable();
          }

          const currentSession = await siteSession(initialIdentity.tenant);
          if (
            authEpoch !== capturedEpoch ||
            signingOutCount > 0 ||
            currentSession.profile.issuer !== initialIdentity.issuer ||
            currentSession.userId !== initialIdentity.userId ||
            currentSession.tenant !== initialIdentity.tenant ||
            currentSession.credentials.sessionId !== initialIdentity.sid
          ) {
            throw unauthorized("登录状态已变更，请重试");
          }

          const modelIds: string[] = [];
          const modelMetadata: Record<string, z.infer<typeof siteModelMetadataSchema>> = {};
          for (const item of parsed.data.data) {
            modelIds.push(item.id);
            const spec = item.modelSpec !== undefined ? item.modelSpec : item.metadata?.modelSpec;
            const resolvedSpec = spec !== undefined ? spec : {
              id: item.id,
              label: item.label?.trim() || item.id,
              type: "text",
              protocol: "openaiChatCompletions",
              streaming: true,
              toolCalls: true,
            };
            modelMetadata[item.id] = {
              ...(item.metadata ?? {}),
              modelSpec: resolvedSpec,
            };
          }

          gatewayModelsCache = {
            key: cacheKey,
            expires: Date.now() + gatewayModelsTtl,
            session: currentSession,
            modelIds,
            modelMetadata,
          };
          return {
            session: currentSession,
            modelIds,
            modelMetadata,
          };
        } catch (error) {
          if (!controller.signal.aborted && isTransientGatewayModelsError(error)) {
            const staleData = await resolveStaleGatewayModelsFallback(origin, capturedEpoch, requiredTenant);
            if (
              staleData &&
              staleData.session.userId === initialIdentity.userId &&
              staleData.session.credentials.sessionId === initialIdentity.sid
            ) {
              return { ...staleData, session };
            }
          }
          throw error;
        }
      })().finally(() => {
        if (gatewayModelsInflight.get(inflightKey) === nextEntry) {
          gatewayModelsInflight.delete(inflightKey);
        }
      }),
    };
    void nextEntry.promise.catch(() => {});
    gatewayModelsInflight.set(inflightKey, nextEntry);
    entry = nextEntry;
  }
  return waitGatewayModelsInflight(entry, signal);
}

const entitlementEnvelopeSchema = z.object({
  code: z.number().optional(),
  data: z.unknown().optional(),
  message: z.string().optional(),
});

export async function siteEntitlement(tenant?: TenantId): Promise<{ session: DesktopStoredSession; entitlement: SiteEntitlement }> {
  const requiredTenant = tenant !== undefined ? tenantSchema.parse(tenant) : undefined;
  const { origin, issuer, session, workbenchToken, sid } = await serial(async ({ origin, issuer, store, epoch }) => {
    const state = await store.read();
    if (!state.account) {
      throw unauthorized("尚未登录账号");
    }
    assertBoundTenant(state.account.tenant, requiredTenant);
    const gatewayAccess = await ensureAudienceAccessToken({
      origin,
      issuer,
      store,
      state,
      audience: "codaGateway",
      epoch,
    });
    let workbenchTokenValue: string | null = null;
    try {
      const workbenchAccess = await ensureAudienceAccessToken({
        origin,
        issuer,
        store,
        state,
        audience: "codaWorkbench",
        epoch,
      });
      workbenchTokenValue = workbenchAccess.token;
    } catch (error) {
      if (state.account.tenant === "coda") throw error;
    }
    return {
      origin,
      issuer,
      session: buildGatewaySession(state.account, gatewayAccess),
      workbenchToken: workbenchTokenValue,
      sid: state.account.sid,
    };
  });

  const fallbackGatewayEntitlement = async (): Promise<{ session: DesktopStoredSession; entitlement: SiteEntitlement }> => {
    const { session: latestSession, modelIds, modelMetadata } = await listGatewayModels(session.tenant);
    return {
      session: latestSession,
      entitlement: {
        status: "active",
        plan: {
          code: latestSession.tenant,
          name: latestSession.tenant === "siteA" ? "AITREEZ" : "🍑Code",
        },
        quota: null,
        manageUrl: "",
        rechargeUrl: "",
        modelIds,
        ...(Object.keys(modelMetadata).length > 0 ? { modelMetadata } : {}),
      },
    };
  };

  if (!workbenchToken) {
    return fallbackGatewayEntitlement();
  }

  let response: Response;
  let text: string;
  try {
    response = await outboundFetch(origin)(`${origin}/api/sso/account/entitlement`, {
      method: "GET",
      headers: {
        Authorization: `Bearer ${workbenchToken}`,
        Accept: "application/json",
        Origin: origin,
      },
      redirect: "error",
      signal: AbortSignal.timeout(15000),
    });
    text = await readResponseTextLimited(response, gatewayModelsMaxBytes);
  } catch (error) {
    if (session.tenant !== "coda") {
      return fallbackGatewayEntitlement();
    }
    throw serviceUnavailable(error);
  }

  if (response.status === 401) {
    await serial(async ({ issuer: currentIssuer, store }) => {
      if (currentIssuer !== issuer) return;
      const state = await store.read();
      if (
        state.account?.sid === sid &&
        state.account?.accessTokens.codaWorkbench?.token === workbenchToken
      ) {
        delete state.account.accessTokens.codaWorkbench;
        await store.save(state);
      }
    });
    if (session.tenant !== "coda") {
      return fallbackGatewayEntitlement();
    }
    throw unauthorized("登录已失效，请重新登录");
  }

  if (!response.ok) {
    if (session.tenant !== "coda") {
      return fallbackGatewayEntitlement();
    }
    if (response.status >= 500) throw serviceUnavailable();
    let errMsg = "获取账号权益失败";
    try {
      const parsedErr = entitlementEnvelopeSchema.safeParse(JSON.parse(text));
      if (parsedErr.success && parsedErr.data.message) errMsg = parsedErr.data.message;
    } catch {
      // 忽略解析错误
    }
    throw Object.assign(new Error(errMsg), { status: response.status });
  }

  let json: unknown;
  try {
    json = JSON.parse(text);
  } catch (error) {
    throw serviceUnavailable(error);
  }

  const envelope = entitlementEnvelopeSchema.safeParse(json);
  const rawEntitlement =
    envelope.success && envelope.data.code === 200 && envelope.data.data !== undefined
      ? envelope.data.data
      : json;
  const parsedEntitlement = siteEntitlementSchema.safeParse(rawEntitlement);
  if (!parsedEntitlement.success) {
    throw serviceUnavailable();
  }

  return {
    session,
    entitlement: parsedEntitlement.data,
  };
}

// 本机页面只经这组受限动作访问云端：动作决定方法和路径，调用方不能传任意 URL。
const cloudRoutes = {
  assetUpload: { method: "PUT", path: "/api/cloud/assets/upload" },
  relayDevices: { method: "GET", path: "/api/cloud/relay/devices" },
  relayToggle: { method: "POST", path: "/api/cloud/relay/toggle" },
  workbenchSettingsGet: { method: "GET", path: "/api/settings/get" },
  workbenchSettingsSave: { method: "PUT", path: "/api/settings/save" },
  musicConnectionStart: { method: "POST", path: "/api/cloud/music/connection/start" },
  musicConnectionDisconnect: { method: "POST", path: "/api/cloud/music/connection/disconnect" },
  musicUploadCreate: { method: "POST", path: "/api/cloud/music/uploads/create" },
  musicUploadContent: { method: "POST", path: "/api/cloud/music/uploads/content" },
  musicUploadStatus: { method: "POST", path: "/api/cloud/music/uploads/status" },
  musicUploadRemove: { method: "POST", path: "/api/cloud/music/uploads/remove" },
  musicBilibiliResolve: { method: "POST", path: "/api/cloud/music/bilibili/resolve" },
  musicBilibiliExtract: { method: "POST", path: "/api/cloud/music/bilibili/extract" },
} as const;

// 文件流接口放宽超时并使用素材出站限额。
const streamingCloudRoutes = new Set<CloudRoute>(["assetUpload"]);

export type CloudRoute = keyof typeof cloudRoutes;
export type DesktopAccountSnapshot = { issuer: string; userId: string; tenant: TenantId; sid: string; epoch: number };

export function sameAccountSnapshot(left: DesktopAccountSnapshot, right: DesktopAccountSnapshot): boolean {
  return left.issuer === right.issuer && left.userId === right.userId && left.tenant === right.tenant
    && left.sid === right.sid && left.epoch === right.epoch;
}

export async function assertAccountSnapshot(expected: DesktopAccountSnapshot): Promise<void> {
  const { issuer, account, epoch } = await readConsistentAccountState();
  if (!account || !sameAccountSnapshot(expected, {
    issuer, userId: account.userId, tenant: account.tenant, sid: account.sid, epoch,
  })) {
    throw Object.assign(new Error("登录账号已变化，请重新操作"), { status: 409 });
  }
}

type CloudOptions = {
  account?: DesktopAccountSnapshot;
  query?: Record<string, string | number | undefined>;
  body?: unknown;
  binary?: { body: NonNullable<RequestInit["body"]>; length: number };
  signal?: AbortSignal;
};

async function cloudCredentials(tenant: TenantId) {
  const requiredTenant = tenantSchema.parse(tenant);
  return serial(async ({ origin, issuer, store, epoch }) => {
    const state = await store.read();
    if (!state.account) {
      throw unauthorized("尚未登录账号");
    }
    assertBoundTenant(state.account.tenant, requiredTenant);
    const workbenchAccess = await ensureAudienceAccessToken({
      origin,
      issuer,
      store,
      state,
      audience: "codaWorkbench",
      epoch,
    });
    return {
      origin,
      issuer,
      token: workbenchAccess.token,
      userId: workbenchAccess.account.userId,
      tenant: workbenchAccess.account.tenant,
      user: userFromAccount(workbenchAccess.account),
      sid: workbenchAccess.account.sid,
      epoch,
    };
  });
}

// 云端接力长连接注册与定期核验用的工作台访问令牌：只交给本机服务的中继连接，不进入页面。
export async function workbenchAccessToken(tenant: TenantId) {
  const { token, userId, issuer, tenant: boundTenant, sid, epoch } = await cloudCredentials(tenant);
  return { token, userId, snapshot: { issuer, userId, tenant: boundTenant, sid, epoch } satisfies DesktopAccountSnapshot };
}

const rawRelayDeviceItemSchema = z.object({
  id: z.uuid().optional(),
  deviceId: z.uuid().optional(),
  name: z.string().min(1).max(120),
  platform: z.string().max(40).optional(),
  appVersion: z.string().max(64).optional(),
  enabled: z.boolean(),
  online: z.boolean(),
  primary: z.boolean().optional(),
  primaryDirectory: z.string().max(4096).optional(),
  lanAddresses: z.array(z.string().max(128)).max(16).optional(),
  lanCertificate: z.string().max(8192).optional(),
  connectedAt: z.number().optional(),
  lastSeenAt: z.number(),
});

export type RelayDeviceItem = {
  deviceId: string;
  name: string;
  platform: string;
  appVersion: string;
  enabled: boolean;
  online: boolean;
  primary: boolean;
  primaryDirectory: string;
  lanAddresses: string[];
  lanCertificate?: string;
  connectedAt: number;
  lastSeenAt: number;
};

function normalizeRelayDeviceItem(raw: z.infer<typeof rawRelayDeviceItemSchema>): RelayDeviceItem | null {
  const deviceId = raw.deviceId ?? raw.id;
  if (!deviceId) return null;
  const lanCertificate = normalizeLanCertificatePem(raw.lanCertificate, deviceId);
  return {
    deviceId,
    name: raw.name,
    platform: raw.platform?.trim() || "Coda Bot",
    appVersion: raw.appVersion ?? "",
    enabled: raw.enabled,
    online: raw.online,
    primary: raw.primary === true,
    primaryDirectory: raw.primaryDirectory ?? "",
    lanAddresses: filterHttpsLanAddresses(raw.lanAddresses),
    ...(lanCertificate ? { lanCertificate } : {}),
    connectedAt: raw.connectedAt ?? raw.lastSeenAt,
    lastSeenAt: raw.lastSeenAt,
  };
}

export async function currentAccount(): Promise<{
  signedIn: boolean;
  tenant: TenantId | null;
  user?: DesktopAccountUser;
}> {
  if (inflightExchanges.size > 0) {
    await Promise.allSettled([...inflightExchanges]);
  }
  const { account } = await readConsistentAccountState();
  if (!account) {
    return { signedIn: false, tenant: null };
  }
  return {
    signedIn: true,
    tenant: account.tenant,
    user: userFromAccount(account),
  };
}

export async function currentAccountWithSnapshot(): Promise<{
  signedIn: boolean;
  tenant: TenantId | null;
  user?: DesktopAccountUser;
  snapshot?: DesktopAccountSnapshot;
}> {
  if (inflightExchanges.size > 0) {
    await Promise.allSettled([...inflightExchanges]);
  }
  const { issuer, account, epoch } = await readConsistentAccountState();
  if (!account) {
    return { signedIn: false, tenant: null };
  }
  return {
    signedIn: true,
    tenant: account.tenant,
    user: userFromAccount(account),
    snapshot: {
      issuer,
      userId: account.userId,
      tenant: account.tenant,
      sid: account.sid,
      epoch,
    },
  };
}

export async function invalidateWorkbenchAccessToken(expectedToken?: string): Promise<void> {
  await serial(async ({ store }) => {
    const state = await store.read();
    const currentToken = state.account?.accessTokens.codaWorkbench?.token;
    if (!currentToken) return;
    if (expectedToken === undefined || currentToken === expectedToken) {
      delete state.account!.accessTokens.codaWorkbench;
      await store.save(state);
    }
  }).catch(() => {});
}

export async function currentWorkbenchCredentials(): Promise<DesktopAccountSnapshot & {
  origin: string;
  token: string;
  audience: "codaWorkbench";
  user: DesktopAccountUser;
}> {
  const current = await currentAccount();
  if (!current.signedIn || !current.tenant || !current.user) {
    throw unauthorized("尚未登录账号");
  }
  const credentials = await cloudCredentials(current.tenant);
  await assertAccountSnapshot(credentials);
  return { ...credentials, origin: workbenchOrigin(), audience: "codaWorkbench" };
}

const ssoAuthMeEnvelopeSchema = z.object({
  code: z.literal(200),
  data: z.object({
    id: z.uuid(),
    tenant: tenantSchema,
  }),
});

let sameAccountTokenCache: {
  key: string;
  epoch: number;
  userId: string;
  tenant: TenantId;
  expiresAt: number;
} | null = null;

export async function verifySameAccountToken(
  token: string,
  options?: { requireLiveCheck?: boolean },
): Promise<{ userId: string; tenant: TenantId }> {
  if (typeof token !== "string" || token.length < 16 || token.length > 16384 || !/^[A-Za-z0-9._~-]+$/.test(token)) {
    throw Object.assign(new Error("账号登录凭证无效或已过期，请重新登录"), { status: 401 });
  }
  const requireLiveCheck = options?.requireLiveCheck === true;
  const { origin, issuer, account, epoch } = await readConsistentAccountState();
  if (!account) {
    throw Object.assign(new Error("目标设备尚未登录账号，无法使用接力连接"), { status: 401 });
  }
  const tokenHash = createHash("sha256").update(token).digest("hex");
  const cacheKey = `${issuer}\n${account.userId}\n${account.tenant}\n${account.sid}\n${tokenHash}`;
  if (
    !requireLiveCheck &&
    sameAccountTokenCache &&
    sameAccountTokenCache.key === cacheKey &&
    sameAccountTokenCache.epoch === epoch &&
    sameAccountTokenCache.expiresAt > Date.now()
  ) {
    return { userId: account.userId, tenant: account.tenant };
  }
  const kid = extractJwtKid(token);
  let keys = await getJwks(origin, false);
  if (kid && !keys.some(k => k.kid === kid)) {
    keys = await getJwks(origin, true);
  }
  let claims: z.infer<typeof workbenchAccessClaimsSchema>;
  try {
    const rawClaims = verifyEs256Jwt({
      token,
      keys,
      issuer,
      audience: "codaWorkbench",
      expectedTyp: "at+jwt",
    });
    const parsed = workbenchAccessClaimsSchema.safeParse(rawClaims);
    if (!parsed.success || !hasRequiredScope(parsed.data.scope, expectedScopeForAudience("codaWorkbench"))) {
      throw Object.assign(new Error("账号登录凭证无效或已过期，请重新登录"), { status: 401 });
    }
    if (parsed.data.sub !== account.userId || parsed.data.tenant !== account.tenant) {
      throw Object.assign(new Error("两端登录的账号不一致，请切换为同一账号"), { status: 403 });
    }
    claims = parsed.data;
  } catch (error) {
    const status = (error as { status?: number })?.status;
    if (status === 403 || (typeof status === "number" && status >= 500)) throw error;
    throw Object.assign(new Error("账号登录凭证无效或已过期，请重新登录"), { status: 401 });
  }

  if (requireLiveCheck) {
    let response: Response;
    let text: string;
    try {
      response = await outboundFetch(origin)(`${origin}/api/sso/auth/me`, {
        method: "GET",
        headers: {
          Authorization: `Bearer ${token}`,
          Accept: "application/json",
          Origin: origin,
        },
        redirect: "error",
        signal: AbortSignal.timeout(10000),
      });
      text = await readResponseTextLimited(response);
    } catch (error) {
      throw serviceUnavailable(error);
    }
    if (response.status === 401) {
      if (sameAccountTokenCache?.key === cacheKey) sameAccountTokenCache = null;
      throw Object.assign(new Error("账号登录凭证无效或已过期，请重新登录"), { status: 401 });
    }
    if (response.status === 403) {
      if (sameAccountTokenCache?.key === cacheKey) sameAccountTokenCache = null;
      throw Object.assign(new Error("账号登录凭证权限无效"), { status: 403 });
    }
    if (!response.ok) {
      throw serviceUnavailable();
    }
    let json: unknown;
    try {
      json = JSON.parse(text);
    } catch (error) {
      throw serviceUnavailable(error);
    }
    const meParsed = ssoAuthMeEnvelopeSchema.safeParse(json);
    if (!meParsed.success) {
      throw serviceUnavailable();
    }
    if (meParsed.data.data.id !== account.userId || meParsed.data.data.tenant !== account.tenant) {
      if (sameAccountTokenCache?.key === cacheKey) sameAccountTokenCache = null;
      throw Object.assign(new Error("两端登录的账号不一致，请切换为同一账号"), { status: 403 });
    }
  }

  const latest = await readConsistentAccountState();
  if (
    latest.epoch !== epoch ||
    latest.issuer !== issuer ||
    !latest.account ||
    latest.account.userId !== account.userId ||
    latest.account.tenant !== account.tenant ||
    latest.account.sid !== account.sid
  ) {
    throw Object.assign(new Error("目标设备登录状态已变更，请重新连接"), { status: 401 });
  }

  sameAccountTokenCache = {
    key: cacheKey,
    epoch,
    userId: account.userId,
    tenant: account.tenant,
    expiresAt: Math.min(Date.now() + 15000, claims.exp * 1000),
  };
  return { userId: account.userId, tenant: account.tenant };
}

const relayDeviceMetaSchema = z.object({
  idScheme: z.literal(2),
  deviceId: z.uuid(),
  name: z.string().min(1).max(120),
  platform: z.string().max(40).optional(),
  appVersion: z.string().max(64).optional(),
  enabled: z.boolean().optional(),
  primary: z.boolean().optional(),
  primaryDirectory: z.string().max(4096).optional(),
  lanAddresses: z.array(z.string().max(128)).max(16).optional(),
  lanCertificate: z.string().max(8192).optional(),
  updatedAt: z.number(),
});

const relayClientMetaSchema = z.object({
  idScheme: z.literal(2),
  clientId: z.uuid(),
  name: z.string().min(1).max(120),
  platform: z.string().max(40).optional(),
  appVersion: z.string().max(64).optional(),
  connectedDeviceId: z.string().max(64).optional(),
  connectedDeviceName: z.string().max(120).optional(),
  transport: z.enum(["lan", "relay", "none"]).optional(),
  updatedAt: z.number(),
});

export type RelayClientItem = {
  id: string;
  clientId: string;
  name: string;
  platform: string;
  appVersion: string;
  connectedDeviceId: string;
  connectedDeviceName?: string;
  transport: "lan" | "relay" | "none";
  online: boolean;
  lastSeenAt: number;
};

let relayMetaQueue: Promise<unknown> = Promise.resolve();

function enqueueRelayMeta<T>(task: () => Promise<T>): Promise<T> {
  const next = relayMetaQueue.then(task, task);
  relayMetaQueue = next.catch(() => {});
  return next;
}

export async function publishRelayDeviceMetadata(input: {
  deviceId: string;
  name: string;
  platform?: string;
  appVersion: string;
  enabled: boolean;
  primary: boolean;
  primaryDirectory: string;
  lanAddresses: string[];
  lanCertificate?: string;
}): Promise<void> {
  return enqueueRelayMeta(async () => {
    const capturedEpoch = authEpoch;
    const current = await currentAccount().catch(() => ({ signedIn: false, tenant: null, user: undefined }));
    if (!current.signedIn || !current.tenant || !current.user?.id) return;
    const account = await currentWorkbenchCredentials().catch(() => null);
    if (!account || account.epoch !== capturedEpoch || account.userId !== current.user.id || account.tenant !== current.tenant) return;
    let rawSettings: Record<string, unknown>;
    try {
      rawSettings = await cloudJson<Record<string, unknown>>(current.tenant, "workbenchSettingsGet", { account });
    } catch {
      return;
    }
    const latest = await currentAccount().catch(() => ({ signedIn: false, tenant: null, user: undefined }));
    if (
      authEpoch !== capturedEpoch ||
      !latest.signedIn ||
      latest.tenant !== current.tenant ||
      latest.user?.id !== current.user.id
    ) {
      return;
    }
    const settings: Record<string, unknown> = rawSettings && typeof rawSettings === "object" && !Array.isArray(rawSettings)
      ? { ...rawSettings }
      : {};
    const existingRaw = settings.relayDevicesMeta;
    const metaMap: Record<string, z.infer<typeof relayDeviceMetaSchema>> = {};
    const now = Date.now();
    const normalizedSelfId = input.deviceId.toLowerCase();
    if (existingRaw && typeof existingRaw === "object" && !Array.isArray(existingRaw)) {
      for (const val of Object.values(existingRaw)) {
        const parsed = relayDeviceMetaSchema.safeParse(val);
        if (!parsed.success || now - parsed.data.updatedAt >= 7 * 24 * 3600_000) continue;
        const itemDeviceId = parsed.data.deviceId.toLowerCase();
        metaMap[itemDeviceId] = input.primary && itemDeviceId !== normalizedSelfId
          ? { ...parsed.data, deviceId: itemDeviceId, primary: false }
          : { ...parsed.data, deviceId: itemDeviceId };
      }
    }
    const existingClientsRaw = settings.relayClientsMeta;
    if (existingClientsRaw && typeof existingClientsRaw === "object" && !Array.isArray(existingClientsRaw)) {
      const cleanedClients: Record<string, z.infer<typeof relayClientMetaSchema>> = {};
      for (const val of Object.values(existingClientsRaw)) {
        const parsed = relayClientMetaSchema.safeParse(val);
        if (!parsed.success || now - parsed.data.updatedAt >= 7 * 24 * 3600_000) continue;
        const cid = parsed.data.clientId.toLowerCase();
        cleanedClients[cid] = { ...parsed.data, clientId: cid };
      }
      settings.relayClientsMeta = cleanedClients;
    }
    const validCert = normalizeLanCertificatePem(input.lanCertificate, normalizedSelfId);
    metaMap[normalizedSelfId] = {
      idScheme: 2,
      deviceId: normalizedSelfId,
      name: input.name.slice(0, 120) || "Coda Bot",
      platform: input.platform?.slice(0, 40) || "Coda Bot",
      appVersion: input.appVersion.slice(0, 64),
      enabled: input.enabled,
      primary: input.primary,
      primaryDirectory: input.primaryDirectory.slice(0, 4096),
      lanAddresses: validCert ? filterHttpsLanAddresses(input.lanAddresses) : [],
      ...(validCert ? { lanCertificate: validCert } : {}),
      updatedAt: now,
    };
    const entries = Object.entries(metaMap)
      .sort((a, b) => b[1].updatedAt - a[1].updatedAt)
      .slice(0, 16);
    settings.relayDevicesMeta = Object.fromEntries(entries);
    await cloudJson(current.tenant, "workbenchSettingsSave", { account, body: { settings } }).catch(() => {});
  });
}

let lastClientPublishAt = 0;
let lastClientPublishKey = "";

export async function publishRelayClientMetadata(
  input: {
    clientId: string;
    name: string;
    platform?: string;
    appVersion?: string;
    connectedDeviceId?: string;
    connectedDeviceName?: string;
    transport?: "lan" | "relay" | "none";
  },
  force = false,
): Promise<void> {
  const now = Date.now();
  const key = `${input.clientId}:${input.name}:${input.connectedDeviceId ?? ""}:${input.transport ?? "none"}`;
  if (!force && key === lastClientPublishKey && now - lastClientPublishAt < 25_000) return;
  lastClientPublishAt = now;
  lastClientPublishKey = key;
  return enqueueRelayMeta(async () => {
    const capturedEpoch = authEpoch;
    const current = await currentAccount().catch(() => ({ signedIn: false, tenant: null, user: undefined }));
    if (!current.signedIn || !current.tenant || !current.user?.id) return;
    const account = await currentWorkbenchCredentials().catch(() => null);
    if (!account || account.epoch !== capturedEpoch || account.userId !== current.user.id || account.tenant !== current.tenant) return;
    let rawSettings: Record<string, unknown>;
    try {
      rawSettings = await cloudJson<Record<string, unknown>>(current.tenant, "workbenchSettingsGet", { account });
    } catch {
      lastClientPublishAt = 0;
      return;
    }
    const latest = await currentAccount().catch(() => ({ signedIn: false, tenant: null, user: undefined }));
    if (
      authEpoch !== capturedEpoch ||
      !latest.signedIn ||
      latest.tenant !== current.tenant ||
      latest.user?.id !== current.user.id
    ) {
      lastClientPublishAt = 0;
      return;
    }
    const settings: Record<string, unknown> = rawSettings && typeof rawSettings === "object" && !Array.isArray(rawSettings)
      ? { ...rawSettings }
      : {};
    const existingRaw = settings.relayClientsMeta;
    const clientMap: Record<string, z.infer<typeof relayClientMetaSchema>> = {};
    const normalizedClientId = input.clientId.toLowerCase();
    if (existingRaw && typeof existingRaw === "object" && !Array.isArray(existingRaw)) {
      for (const val of Object.values(existingRaw)) {
        const parsed = relayClientMetaSchema.safeParse(val);
        if (!parsed.success || now - parsed.data.updatedAt >= 7 * 24 * 3600_000) continue;
        const cid = parsed.data.clientId.toLowerCase();
        clientMap[cid] = { ...parsed.data, clientId: cid };
      }
    }
    const existingDevicesRaw = settings.relayDevicesMeta;
    if (existingDevicesRaw && typeof existingDevicesRaw === "object" && !Array.isArray(existingDevicesRaw)) {
      const cleanedDevices: Record<string, z.infer<typeof relayDeviceMetaSchema>> = {};
      for (const val of Object.values(existingDevicesRaw)) {
        const parsed = relayDeviceMetaSchema.safeParse(val);
        if (!parsed.success || now - parsed.data.updatedAt >= 7 * 24 * 3600_000) continue;
        const did = parsed.data.deviceId.toLowerCase();
        cleanedDevices[did] = { ...parsed.data, deviceId: did };
      }
      settings.relayDevicesMeta = cleanedDevices;
    }
    clientMap[normalizedClientId] = {
      idScheme: 2,
      clientId: normalizedClientId,
      name: input.name.slice(0, 120) || "Coda Bot",
      platform: input.platform?.slice(0, 40) || "mobile",
      appVersion: (input.appVersion ?? "").slice(0, 64),
      connectedDeviceId: (input.connectedDeviceId ?? "").toLowerCase().slice(0, 64),
      connectedDeviceName: (input.connectedDeviceName ?? "").slice(0, 120),
      transport: input.transport ?? "none",
      updatedAt: now,
    };
    const entries = Object.entries(clientMap)
      .sort((a, b) => b[1].updatedAt - a[1].updatedAt)
      .slice(0, 16);
    settings.relayClientsMeta = Object.fromEntries(entries);
    await cloudJson(current.tenant, "workbenchSettingsSave", { account, body: { settings } }).catch(() => {
      lastClientPublishAt = 0;
    });
  });
}

export async function listRelayDevices(
  excludeDeviceId?: string,
  expected?: DesktopAccountSnapshot,
): Promise<{
  account?: DesktopAccountSnapshot;
  signedIn: boolean;
  tenant: TenantId | null;
  user?: DesktopAccountUser;
  selfDevice?: RelayDeviceItem | null;
  devices: RelayDeviceItem[];
  clients: RelayClientItem[];
}> {
  const normalizedExcludeId = excludeDeviceId?.toLowerCase();
  const current = await currentAccount();
  if (!current.signedIn || !current.tenant || !current.user) {
    return { signedIn: false, tenant: null, selfDevice: null, devices: [], clients: [] };
  }
  const credentials = await currentWorkbenchCredentials();
  if (credentials.userId !== current.user.id || credentials.tenant !== current.tenant
    || (expected && !sameAccountSnapshot(expected, credentials))) {
    throw Object.assign(new Error("登录账号已变化，请重新操作"), { status: 409 });
  }
  const account: DesktopAccountSnapshot = {
    issuer: credentials.issuer, userId: credentials.userId, tenant: credentials.tenant,
    sid: credentials.sid, epoch: credentials.epoch,
  };
  const [devicesSettled, settingsSettled] = await Promise.allSettled([
    cloudJson<unknown>(account.tenant, "relayDevices", { account }),
    cloudJson<Record<string, unknown>>(account.tenant, "workbenchSettingsGet", { account }),
  ]);
  await assertAccountSnapshot(account);
  const metaMap = new Map<string, z.infer<typeof relayDeviceMetaSchema>>();
  const clientsMap = new Map<string, RelayClientItem>();
  const now = Date.now();
  let staleMetaFound = false;

  if (settingsSettled.status === "fulfilled" && settingsSettled.value && typeof settingsSettled.value === "object") {
    const rawMeta = settingsSettled.value.relayDevicesMeta;
    if (rawMeta && typeof rawMeta === "object" && !Array.isArray(rawMeta)) {
      for (const [rawKey, val] of Object.entries(rawMeta)) {
        const parsedMeta = relayDeviceMetaSchema.safeParse(val);
        if (!parsedMeta.success || now - parsedMeta.data.updatedAt >= 7 * 24 * 3600_000) {
          staleMetaFound = true;
          continue;
        }
        const did = parsedMeta.data.deviceId.toLowerCase();
        if (rawKey !== did) staleMetaFound = true;
        metaMap.set(did, { ...parsedMeta.data, deviceId: did });
      }
    }
    const rawClients = settingsSettled.value.relayClientsMeta;
    if (rawClients && typeof rawClients === "object" && !Array.isArray(rawClients)) {
      for (const [rawKey, val] of Object.entries(rawClients)) {
        const parsedClient = relayClientMetaSchema.safeParse(val);
        if (!parsedClient.success || now - parsedClient.data.updatedAt >= 7 * 24 * 3600_000) {
          staleMetaFound = true;
          continue;
        }
        const cid = parsedClient.data.clientId.toLowerCase();
        if (rawKey !== cid) staleMetaFound = true;
        const clientOnline = now - parsedClient.data.updatedAt < 120_000;
        if (cid !== normalizedExcludeId) {
          clientsMap.set(cid, {
            id: cid,
            clientId: cid,
            name: parsedClient.data.name,
            platform: parsedClient.data.platform?.trim() || "mobile",
            appVersion: parsedClient.data.appVersion ?? "",
            connectedDeviceId: (parsedClient.data.connectedDeviceId ?? "").toLowerCase(),
            connectedDeviceName: parsedClient.data.connectedDeviceName || undefined,
            transport: parsedClient.data.transport ?? "none",
            online: clientOnline,
            lastSeenAt: parsedClient.data.updatedAt,
          });
        }
      }
    }
  }
  const clients = [...clientsMap.values()].sort((a, b) => Number(b.online) - Number(a.online) || b.lastSeenAt - a.lastSeenAt);

  let parsedDevices: z.infer<typeof rawRelayDeviceItemSchema>[] = [];
  if (devicesSettled.status === "fulfilled") {
    const result = devicesSettled.value;
    const rawList = Array.isArray(result)
      ? result
      : result && typeof result === "object" && Array.isArray((result as { devices?: unknown }).devices)
        ? (result as { devices: unknown[] }).devices
        : null;
    const parsed = z.array(rawRelayDeviceItemSchema).safeParse(rawList);
    if (!parsed.success) {
      throw serviceUnavailable();
    }
    parsedDevices = parsed.data;
  } else if (metaMap.size === 0) {
    throw devicesSettled.reason;
  }

  const byId = new Map<string, RelayDeviceItem>();
  for (const rawItem of parsedDevices) {
    const item = normalizeRelayDeviceItem(rawItem);
    if (!item) continue;
    const did = item.deviceId.toLowerCase();
    const meta = metaMap.get(did);
    if (!item.online && !meta) continue;
    const lanCertificate = item.lanCertificate ?? normalizeLanCertificatePem(meta?.lanCertificate, did);
    const lanAddresses = lanCertificate
      ? (item.lanAddresses.length ? item.lanAddresses : filterHttpsLanAddresses(meta?.lanAddresses))
      : [];
    const primary = item.online ? (item.primary || meta?.primary === true) : (meta?.primary === true || item.primary);
    const primaryDirectory = item.primaryDirectory || meta?.primaryDirectory || "";
    byId.set(did, {
      ...item,
      deviceId: did,
      name: item.name || meta?.name || "Coda Bot",
      platform: meta?.platform?.trim() || item.platform,
      appVersion: item.appVersion || meta?.appVersion || "",
      primary,
      primaryDirectory,
      lanAddresses,
      ...(lanCertificate ? { lanCertificate } : {}),
      lastSeenAt: Math.max(item.lastSeenAt, meta?.updatedAt ?? 0),
    });
  }
  for (const [deviceId, meta] of metaMap.entries()) {
    if (!byId.has(deviceId)) {
      const lanCertificate = normalizeLanCertificatePem(meta.lanCertificate, deviceId);
      byId.set(deviceId, {
        deviceId,
        name: meta.name,
        platform: meta.platform?.trim() || "Coda Bot",
        appVersion: meta.appVersion ?? "",
        enabled: meta.enabled ?? true,
        online: false,
        primary: meta.primary === true,
        primaryDirectory: meta.primaryDirectory ?? "",
        lanAddresses: lanCertificate ? filterHttpsLanAddresses(meta.lanAddresses) : [],
        ...(lanCertificate ? { lanCertificate } : {}),
        connectedAt: meta.updatedAt,
        lastSeenAt: meta.updatedAt,
      });
    }
  }

  if (staleMetaFound) {
    void enqueueRelayMeta(async () => {
      if (authEpoch !== account.epoch) return;
      const freshCreds = await currentWorkbenchCredentials().catch(() => null);
      if (!freshCreds || !sameAccountSnapshot(account, freshCreds)) return;
      let latestRaw: Record<string, unknown>;
      try {
        latestRaw = await cloudJson<Record<string, unknown>>(account.tenant, "workbenchSettingsGet", { account: freshCreds });
      } catch {
        return;
      }
      if (!latestRaw || typeof latestRaw !== "object" || Array.isArray(latestRaw) || authEpoch !== account.epoch) return;
      const checkTime = Date.now();
      let dirty = false;
      const nextDevicesMeta: Record<string, z.infer<typeof relayDeviceMetaSchema>> = {};
      if (latestRaw.relayDevicesMeta && typeof latestRaw.relayDevicesMeta === "object" && !Array.isArray(latestRaw.relayDevicesMeta)) {
        for (const [k, v] of Object.entries(latestRaw.relayDevicesMeta)) {
          const p = relayDeviceMetaSchema.safeParse(v);
          if (!p.success || checkTime - p.data.updatedAt >= 7 * 24 * 3600_000) { dirty = true; continue; }
          const did = p.data.deviceId.toLowerCase();
          if (k !== did) dirty = true;
          nextDevicesMeta[did] = { ...p.data, deviceId: did };
        }
      }
      const nextClientsMeta: Record<string, z.infer<typeof relayClientMetaSchema>> = {};
      if (latestRaw.relayClientsMeta && typeof latestRaw.relayClientsMeta === "object" && !Array.isArray(latestRaw.relayClientsMeta)) {
        for (const [k, v] of Object.entries(latestRaw.relayClientsMeta)) {
          const p = relayClientMetaSchema.safeParse(v);
          if (!p.success || checkTime - p.data.updatedAt >= 7 * 24 * 3600_000) { dirty = true; continue; }
          const cid = p.data.clientId.toLowerCase();
          if (k !== cid) dirty = true;
          nextClientsMeta[cid] = { ...p.data, clientId: cid };
        }
      }
      if (!dirty) return;
      await cloudJson(account.tenant, "workbenchSettingsSave", {
        account: freshCreds,
        body: { settings: { ...latestRaw, relayDevicesMeta: nextDevicesMeta, relayClientsMeta: nextClientsMeta } },
      }).catch(() => {});
    });
  }

  const normalized = [...byId.values()].sort(
    (left, right) => Number(right.primary) - Number(left.primary) || Number(right.online) - Number(left.online) || right.lastSeenAt - left.lastSeenAt,
  );
  const selfDevice = normalizedExcludeId ? (normalized.find(item => item.deviceId === normalizedExcludeId) ?? null) : null;
  const devices = normalizedExcludeId
    ? normalized.filter(item => item.deviceId !== normalizedExcludeId)
    : normalized;
  return {
    account,
    signedIn: true,
    tenant: current.tenant,
    user: current.user,
    selfDevice,
    devices,
    clients,
  };
}

export async function enableRelayDevice(deviceId: string, expected?: DesktopAccountSnapshot): Promise<RelayDeviceItem> {
  const validDeviceId = z.uuid().parse(deviceId);
  const current = await currentAccount();
  if (!current.signedIn || !current.tenant) {
    throw unauthorized("请先登录账号");
  }
  const account = expected ?? await currentWorkbenchCredentials();
  if (account.userId !== current.user?.id || account.tenant !== current.tenant) {
    throw Object.assign(new Error("登录账号已变化，请重新操作"), { status: 409 });
  }
  await assertAccountSnapshot(account);
  const result = await cloudJson<unknown>(account.tenant, "relayToggle", {
    account,
    body: { deviceId: validDeviceId, enabled: true },
  });
  await assertAccountSnapshot(account);
  const rawDevice = result && typeof result === "object" && "device" in (result as Record<string, unknown>)
    ? (result as { device?: unknown }).device
    : result;
  const parsed = rawRelayDeviceItemSchema.safeParse(rawDevice);
  const normalized = parsed.success ? normalizeRelayDeviceItem(parsed.data) : null;
  if (!normalized) {
    throw serviceUnavailable();
  }
  if (!normalized.lanCertificate) {
    normalized.lanAddresses = [];
  }
  return normalized;
}

export async function cloudFetch(tenant: TenantId, route: CloudRoute, options: CloudOptions = {}) {
  const definition = cloudRoutes[route];
  const credentials = await cloudCredentials(tenant);
  const { origin, issuer, token, userId, sid } = credentials;
  if (options.account) {
    if (!sameAccountSnapshot(options.account, credentials)) {
      throw Object.assign(new Error("登录账号已变化，请重新操作"), { status: 409 });
    }
    await assertAccountSnapshot(options.account);
  }
  const target = workbenchOrigin();
  const url = new URL(definition.path, target);
  if (url.origin !== target) {
    throw serviceUnavailable();
  }
  for (const [key, value] of Object.entries(options.query ?? {})) {
    if (value !== undefined) url.searchParams.set(key, String(value));
  }

  const headers = new Headers({
    Authorization: `Bearer ${token}`,
    Origin: target,
    "x-coda-user": userId,
  });

  if (definition.method === "POST" || (definition.method === "PUT" && !options.binary)) {
    headers.set("Content-Type", "application/json");
  } else if (definition.method === "PUT") {
    if (!options.binary) throw new Error("上传缺少本机文件流");
    headers.set("Content-Type", "application/octet-stream");
    headers.set("Content-Length", String(options.binary.length));
  }

  const streaming = streamingCloudRoutes.has(route);
  const timeout = AbortSignal.timeout(streaming ? 600000 : 30000);
  const signal = options.signal ? AbortSignal.any([options.signal, timeout]) : timeout;

  let response: Response;
  try {
    const init = {
      method: definition.method,
      headers,
      credentials: "omit",
      redirect: "error",
      ...(definition.method === "POST" || (definition.method === "PUT" && !options.binary)
        ? { body: JSON.stringify(options.body ?? {}) }
        : options.binary
          ? { body: options.binary.body, duplex: "half" }
          : {}),
      signal,
    } as RequestInit & { duplex?: "half" };

    response = streaming
      ? await outboundAssetFetch(target)(url.toString(), init)
      : await outboundFetch(target)(url.toString(), init);
  } catch (error) {
    throw serviceUnavailable(error);
  }

  if (response.status === 401) {
    await serial(async ({ issuer: currentIssuer, store }) => {
      if (currentIssuer !== issuer) return;
      const state = await store.read();
      if (
        state.account?.sid === sid &&
        state.account?.accessTokens.codaWorkbench?.token === token
      ) {
        delete state.account.accessTokens.codaWorkbench;
        await store.save(state);
      }
    });
  }

  return response;
}

export async function cloudJson<T>(tenant: TenantId, route: CloudRoute, options?: CloudOptions): Promise<T> {
  const response = await cloudFetch(tenant, route, options);
  const text = await readResponseTextLimited(response).catch(() => "");
  let result: { code?: number; data?: T; message?: string } | null = null;
  try {
    result = text ? (JSON.parse(text) as { code?: number; data?: T; message?: string }) : null;
  } catch {
    result = null;
  }
  if (!response.ok || !result || result.code !== 200) {
    const evidence = z.object({ requestId: z.uuid(), taskNotCreated: z.literal(true) }).safeParse(result?.data);
    if (response.status >= 500) {
      throw Object.assign(new Error(serviceUnavailableMessage), {
        status: response.status,
        ...(evidence.success ? { data: evidence.data } : {}),
      });
    }
    throw Object.assign(new Error(result?.message || "云端请求未完成"), {
      status: response.ok ? 502 : response.status,
      ...(evidence.success ? { data: evidence.data } : {}),
    });
  }
  return result.data as T;
}
