import express from "express";
import { request as httpRequest } from "node:http";
import type { IncomingMessage } from "node:http";
import { request as httpsRequest, type RequestOptions } from "node:https";
import { randomBytes, X509Certificate } from "node:crypto";
import { hostname } from "node:os";
import { resolve } from "node:path";
import type { TLSSocket } from "node:tls";
import { readFile, rm, writeAtomic } from "@coda/file";
import { getLocale, languageRequest, translateError, translateMessage } from "./lib/i18n";
import { getRuntimePlatform } from "./lib/platform";
import type { DesktopAccountSnapshot, RelayClientItem, RelayDeviceItem, TenantId } from "./utils/desktop/account";
import {
  accountEpochHeader,
  accountProxyErrorHeader,
  accountTenantHeader,
  accountVaultProxyTokenHeader,
  isAccountVaultAuthorityExpected,
  requireAccountVaultAuthority,
} from "./utils/desktop/accountVaultAuthority";
import {
  createDirectTlsRequestOptions,
  certificatePairingBinding,
  deriveManualPairingProofs,
  formatShortFingerprint,
  hostnamePairingBinding,
  inspectDirectTlsEndpoint,
  isPublicHttpsHostname,
  normalizeCertificateFingerprint,
  parseDirectCertificate,
  requestDirectJson,
  verifyPairingProof,
} from "./utils/mobileLink/directTls";
import {
  createLanTlsRequestOptions,
  filterHttpsLanAddresses,
  isHttpsLanAddress,
  normalizeLanCertificatePem,
  requestLanJson,
} from "./utils/mobileLink/lanTls";
import { getUniqueDeviceId } from "./utils/mobileLink/deviceIdentity";

type DirectRemoteConnection = {
  kind?: "direct";
  deviceId: string;
  url: string;
  name: string;
  deviceToken: string;
  certificate?: string;
  fingerprint?: string;
  shortFingerprint?: string;
  appVersion?: string;
};

type RelayRemoteConnection = {
  kind: "relay";
  url: string;
  name: string;
  deviceId: string;
  issuer?: string;
  userId?: string;
  tenant?: TenantId;
  lanCertificate?: string;
  appVersion?: string;
  primary?: boolean;
  primaryDirectory?: string;
  lanAddresses?: string[];
};

type RemoteConnection = DirectRemoteConnection | RelayRemoteConnection;

function readAppVersion(value: unknown) {
  return typeof value === "string" && /^[\w.+-]{1,64}$/.test(value) ? value : undefined;
}

function readUuid(value: unknown): string | undefined {
  return typeof value === "string" && /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(value)
    ? value.toLowerCase()
    : undefined;
}

function readTenantId(value: unknown): TenantId | undefined {
  return value === "coda" || value === "siteA" || value === "siteB" ? value : undefined;
}

function readLanAddresses(value: unknown): string[] {
  return filterHttpsLanAddresses(value);
}

function getTrustedLanCertificate(
  conn: RelayRemoteConnection,
  creds: DesktopAccountSnapshot,
): string | undefined {
  if (
    conn.issuer !== creds.issuer ||
    !conn.userId ||
    !conn.tenant ||
    !conn.lanCertificate ||
    conn.userId.toLowerCase() !== creds.userId.toLowerCase() ||
    conn.tenant !== creds.tenant
  ) {
    return undefined;
  }
  return normalizeLanCertificatePem(conn.lanCertificate, conn.deviceId);
}

function buildLanCandidates(
  device: { name?: string; lanAddresses?: string[] },
  preferredUrl?: string,
  includeHostnames = false,
): string[] {
  const result: string[] = [];
  const add = (candidate?: string) => {
    if (!candidate) return;
    const trimmed = candidate.trim().replace(/\/$/, "");
    if (!trimmed || !isHttpsLanAddress(trimmed) || result.includes(trimmed)) return;
    result.push(trimmed);
  };
  add(preferredUrl);
  for (const addr of device.lanAddresses ?? []) add(addr);
  const rawName = (device.name ?? "").trim();
  if ((includeHostnames || result.length === 0) && rawName && /^[A-Za-z0-9._-]+$/.test(rawName) && !rawName.includes(" ")) {
    const baseName = rawName.replace(/\.(lan|local)$/i, "");
    if (baseName) {
      add(`https://${rawName}:43124`);
      add(`https://${baseName}.lan:43124`);
      add(`https://${baseName}.local:43124`);
    }
  }
  return result.slice(0, 20);
}

function serverUrl(value: unknown) {
  if (typeof value !== "string" || value.length > 2048) throw new Error("连接地址无效");
  const source = value.trim();
  const bare = !/^[a-z][\w+.-]*:\/\//i.test(source);
  let url: URL;
  try {
    url = new URL(bare ? `https://${source}` : source);
  } catch {
    throw new Error("请使用有效的 HTTPS 连接地址，且不包含路径");
  }
  if (url.protocol === "http:") {
    throw new Error("设备互联已升级为 HTTPS 加密连接，请使用 https:// 地址或重新生成配对码");
  }
  if (
    url.protocol !== "https:" ||
    url.username ||
    url.password ||
    url.pathname !== "/" ||
    url.search ||
    url.hash
  ) {
    throw new Error("请使用局域网或公网 HTTPS 地址，且不包含路径、账号或参数");
  }
  return url.origin;
}

function parseSavedDirectConnection(raw: unknown): DirectRemoteConnection | undefined {
  if (!raw || typeof raw !== "object") return undefined;
  const record = raw as Record<string, unknown>;
  const deviceId = readUuid(record.deviceId);
  if (
    !deviceId ||
    typeof record.deviceToken !== "string" ||
    !/^[\w-]{32,256}$/.test(record.deviceToken) ||
    typeof record.name !== "string" ||
    typeof record.url !== "string" ||
    record.url.length > 2048
  ) {
    return undefined;
  }
  let parsedUrl: URL;
  try {
    const trimmed = record.url.trim();
    parsedUrl = new URL(/^[a-z][\w+.-]*:\/\//i.test(trimmed) ? trimmed : `https://${trimmed}`);
  } catch {
    return undefined;
  }
  if (
    parsedUrl.protocol !== "https:" ||
    parsedUrl.username ||
    parsedUrl.password ||
    parsedUrl.pathname !== "/" ||
    parsedUrl.search ||
    parsedUrl.hash
  ) {
    return undefined;
  }
  const name = record.name.slice(0, 128);
  const appVersion = readAppVersion(record.appVersion);
  const parsedCert = parseDirectCertificate(
    record.certificate,
    typeof record.fingerprint === "string" ? record.fingerprint : undefined,
    false,
  );
  if (parsedCert) {
    return {
      kind: "direct",
      deviceId,
      url: parsedUrl.origin,
      deviceToken: record.deviceToken,
      certificate: parsedCert.certPem,
      fingerprint: parsedCert.fingerprint256,
      shortFingerprint: parsedCert.shortFingerprint,
      name,
      appVersion,
    };
  }
  if (!record.certificate && isPublicHttpsHostname(parsedUrl.hostname)) {
    const fp = normalizeCertificateFingerprint(record.fingerprint);
    return {
      kind: "direct",
      deviceId,
      url: parsedUrl.origin,
      deviceToken: record.deviceToken,
      ...(fp ? { fingerprint: fp, shortFingerprint: formatShortFingerprint(fp) } : {}),
      name,
      appVersion,
    };
  }
  return undefined;
}

function relayServerUrl(value: unknown) {
  if (typeof value !== "string" || value.length > 2048) throw new Error("接力服务地址无效");
  let url: URL;
  try {
    url = new URL(value.trim());
  } catch {
    throw new Error("接力服务地址必须为 HTTPS 站点根地址");
  }
  const lowerHost = url.hostname.toLowerCase();
  const isLoopback = ["127.0.0.1", "localhost", "[::1]"].includes(lowerHost);
  const allowLoopbackHttp = process.env.NODE_ENV !== "production" && isLoopback && url.protocol === "http:";
  if (
    (url.protocol !== "https:" && !allowLoopbackHttp) ||
    url.username ||
    url.password ||
    url.pathname !== "/" ||
    url.search ||
    url.hash
  ) {
    throw new Error("接力服务地址必须为 HTTPS 站点根地址");
  }
  return url.origin;
}

type ClientHeaderMeta = {
  clientId: string;
  clientName: string;
  platform: string;
  appVersion: string;
};

type RelayAuthContext = {
  snapshot: DesktopAccountSnapshot;
  token: string;
};

const registeredLanTargets = new Map<string, { targetId: string; expiresAt: number }>();

async function readRelayAuthContext(
  desktopAccount: typeof import("./utils/desktop/account"),
): Promise<RelayAuthContext> {
  if (isAccountVaultAuthorityExpected()) {
    const current = await desktopAccount.currentAccountWithSnapshot();
    if (!current.signedIn || !current.snapshot) {
      throw Object.assign(new Error("尚未登录账号"), { status: 401 });
    }
    return { snapshot: current.snapshot, token: "" };
  }
  const creds = await desktopAccount.currentWorkbenchCredentials();
  return { snapshot: creds, token: creds.token };
}

async function ensureRegisteredLanTarget(
  origin: string,
  deviceId: string,
  certificatePem: string,
  expectedSnapshot: DesktopAccountSnapshot,
): Promise<string> {
  const fingerprint256 = new X509Certificate(certificatePem).fingerprint256;
  const cacheKey = `${origin}\n${deviceId}\n${fingerprint256}\n${expectedSnapshot.issuer}\n${expectedSnapshot.userId}\n${expectedSnapshot.tenant}\n${expectedSnapshot.sid}\n${expectedSnapshot.epoch}`;
  const now = Date.now();
  const cached = registeredLanTargets.get(cacheKey);
  if (cached && cached.expiresAt > now + 60_000) {
    return cached.targetId;
  }
  const registered = await requireAccountVaultAuthority().registerLanTarget({
    origin,
    deviceId,
    certificatePem,
    fingerprint256,
    expectedSnapshot,
  });
  if (registeredLanTargets.size >= 64) {
    for (const [key, entry] of registeredLanTargets) {
      if (entry.expiresAt <= now) registeredLanTargets.delete(key);
    }
    if (registeredLanTargets.size >= 64) {
      const firstKey = registeredLanTargets.keys().next().value;
      if (firstKey !== undefined) registeredLanTargets.delete(firstKey);
    }
  }
  registeredLanTargets.set(cacheKey, registered);
  return registered.targetId;
}

function invalidateRegisteredLanTargetsForOrigin(origin: string) {
  const prefix = `${origin}\n`;
  for (const key of registeredLanTargets.keys()) {
    if (key.startsWith(prefix)) registeredLanTargets.delete(key);
  }
}

async function probeRelayLan(
  deviceId: string,
  candidates: string[],
  token: string,
  lanCertificate: string,
  clientMeta?: ClientHeaderMeta,
  signal?: AbortSignal,
  expectedSnapshot?: DesktopAccountSnapshot,
): Promise<{
  url: string;
  name?: string;
  appVersion?: string;
  primary?: boolean;
  primaryDirectory?: string;
  lanAddresses?: string[];
} | undefined> {
  const validCert = normalizeLanCertificatePem(lanCertificate, deviceId);
  const httpsCandidates = readLanAddresses(candidates);
  if (!validCert || !httpsCandidates.length) return undefined;
  const useVaultProxy = isAccountVaultAuthorityExpected();
  if (useVaultProxy && !expectedSnapshot) return undefined;
  const checks = httpsCandidates.map(async candidate => {
    let body: {
      code?: number;
      data?: {
        deviceId?: unknown;
        name?: unknown;
        appVersion?: unknown;
        primary?: unknown;
        primaryDirectory?: unknown;
        lanAddresses?: unknown;
      };
    };
    if (useVaultProxy) {
      const targetId = await ensureRegisteredLanTarget(candidate, deviceId, validCert, expectedSnapshot!);
      const endpoint = requireAccountVaultAuthority().relayLanProxyEndpoint(targetId);
      const timeout = AbortSignal.timeout(1200);
      const effectiveSignal = signal ? AbortSignal.any([signal, timeout]) : timeout;
      const response = await fetch(`${endpoint.url}/api/cloud/relay/ping`, {
        method: "GET",
        headers: {
          Accept: "application/json",
          [accountVaultProxyTokenHeader]: endpoint.proxyToken,
          "x-coda-relay-device": deviceId,
          ...(clientMeta
            ? {
                "x-coda-client-id": clientMeta.clientId,
                "x-coda-client-name": encodeURIComponent(clientMeta.clientName),
                "x-coda-client-platform": clientMeta.platform,
                "x-coda-app-version": clientMeta.appVersion,
              }
            : {}),
        },
        redirect: "error",
        signal: effectiveSignal,
      });
      if (!response.ok) {
        if (response.status === 404) invalidateRegisteredLanTargetsForOrigin(candidate);
        await response.body?.cancel().catch(() => {});
        throw new Error(`HTTP ${response.status}`);
      }
      body = await response.json() as typeof body;
    } else {
      body = await requestLanJson<typeof body>({
        url: `${candidate}/api/cloud/relay/ping`,
        deviceId,
        certificatePem: validCert,
        headers: {
          Accept: "application/json",
          Authorization: `Bearer ${token}`,
          "x-coda-relay-device": deviceId,
          ...(clientMeta
            ? {
                "x-coda-client-id": clientMeta.clientId,
                "x-coda-client-name": encodeURIComponent(clientMeta.clientName),
                "x-coda-client-platform": clientMeta.platform,
                "x-coda-app-version": clientMeta.appVersion,
              }
            : {}),
        },
        timeoutMs: 1200,
        signal,
      });
    }
    if (body.code !== 200 || body.data?.deviceId !== deviceId) throw new Error("mismatch");
    return {
      url: candidate,
      name: typeof body.data.name === "string" ? body.data.name : undefined,
      appVersion: readAppVersion(body.data.appVersion),
      primary: body.data.primary === true,
      primaryDirectory: typeof body.data.primaryDirectory === "string" ? body.data.primaryDirectory : "",
      lanAddresses: readLanAddresses(body.data.lanAddresses),
    };
  });
  try {
    return await Promise.any(checks);
  } catch {
    return undefined;
  }
}

export async function createRemoteConnection(directory: string, options: {
  deviceName?: string;
  appVersion?: string;
  validateTarget?: (url: string) => void;
  onChange?: (remote: boolean) => Promise<void>;
  restart?: () => void;
  reload?: boolean;
  // 自动同步主工作区会切换连接并重启手机入口：宿主在本机仍有回复或媒体任务时拒绝预留（返回 false），
  // 预留期间拒绝新任务；请求结束时释放——已切换时 saveConnection 已改写 active，之后的接口都转发到远端，本机任务入口不再可达。
  // 手动连接与断开不经过这里。
  reserveSwitch?: () => boolean;
  releaseSwitch?: () => void;
} = {}) {
  if (!process.env.CODA_DATA_DIR) process.env.CODA_DATA_DIR = resolve(directory);
  const desktopAccount = await import("./utils/desktop/account");
  const { getCloudRelayConfig, getCloudRelayStatus } = await import("./utils/mobileLink/cloudRelay");
  const localUniqueDeviceId = getUniqueDeviceId(directory);
  const path = resolve(directory, "mobileConnection.json");
  const directPath = resolve(directory, "directConnection.json");
  let connection: RemoteConnection | undefined;
  let savedDirect: DirectRemoteConnection | undefined;
  let savedText: string | undefined;
  let manualDisconnect = false;
  let rawDirectText: string | undefined;
  let directReadFailed = false;
  try {
    rawDirectText = await readFile(directPath, "utf8");
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") {
      console.error("读取已保存的配对连接失败，保留原文件：", error instanceof Error ? error.message : error);
      directReadFailed = true;
    }
  }
  if (rawDirectText !== undefined) {
    try {
      const parsed = parseSavedDirectConnection(JSON.parse(rawDirectText));
      if (!parsed || parsed.deviceId === localUniqueDeviceId) {
        await rm(directPath, { force: true }).catch(() => {});
      } else {
        savedDirect = parsed;
      }
    } catch {
      await rm(directPath, { force: true }).catch(() => {});
    }
  }

  let connectionReadFailed = false;
  try {
    savedText = await readFile(path, "utf8");
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") {
      console.error("读取设备连接状态失败，保持本机独立模式并保留原文件：", error instanceof Error ? error.message : error);
      connectionReadFailed = true;
      manualDisconnect = true;
    }
  }
  if (!connectionReadFailed && savedText !== undefined) {
    let shouldPruneLegacyFile = false;
    try {
      const saved = JSON.parse(savedText);
      if (saved && typeof saved === "object" && (saved as { mode?: unknown }).mode === "local") {
        manualDisconnect = (saved as { manualDisconnect?: unknown }).manualDisconnect === true;
      } else if (saved && typeof saved === "object" && saved.kind === "relay") {
        const deviceId = readUuid(saved.deviceId);
        const idScheme = (saved as { idScheme?: unknown }).idScheme;
        if (!deviceId || deviceId === localUniqueDeviceId || idScheme !== 2 || typeof saved.name !== "string") {
          shouldPruneLegacyFile = true;
        } else {
          const savedUserId = readUuid(saved.userId);
          const savedTenant = readTenantId(saved.tenant);
          const savedCert = savedUserId && savedTenant
            ? normalizeLanCertificatePem(saved.lanCertificate, deviceId)
            : undefined;
          connection = {
            kind: "relay",
            url: relayServerUrl(saved.url),
            deviceId,
            ...(savedCert && typeof saved.issuer === "string"
              ? { issuer: saved.issuer, userId: savedUserId, tenant: savedTenant, lanCertificate: savedCert }
              : {}),
            name: saved.name.slice(0, 128),
            appVersion: readAppVersion(saved.appVersion),
            primary: saved.primary === true,
            primaryDirectory: typeof saved.primaryDirectory === "string" ? saved.primaryDirectory.slice(0, 4096) : "",
            lanAddresses: savedCert ? readLanAddresses(saved.lanAddresses) : [],
          };
        }
      } else {
        const parsedDirect = parseSavedDirectConnection(saved);
        if (!parsedDirect || parsedDirect.deviceId === localUniqueDeviceId) {
          shouldPruneLegacyFile = true;
        } else {
          connection = parsedDirect;
          if (!savedDirect && !directReadFailed) {
            savedDirect = connection;
            await writeAtomic(directPath, JSON.stringify(savedDirect), { mode: 0o600 }).catch(() => {});
          }
        }
      }
    } catch {
      console.error("设备连接状态文件语法损坏，保持本机独立模式并保留原文件");
      connection = undefined;
      savedText = undefined;
      manualDisconnect = true;
    }
    if (shouldPruneLegacyFile) {
      connection = undefined;
      savedText = undefined;
      await rm(path, { force: true }).catch(() => {});
    }
  }
  async function probeDirect(target: DirectRemoteConnection): Promise<boolean> {
    try {
      const result = await requestDirectJson<{ code?: number; data?: { deviceId?: unknown } }>({
        url: `${target.url}/api/mobileLink/heartbeat`,
        certificatePem: target.certificate,
        expectedFingerprint: target.fingerprint,
        method: "GET",
        headers: {
          "X-CODA-Device-Token": target.deviceToken,
          "X-CODA-Client-Id": localUniqueDeviceId,
          "X-CODA-App-Version": readAppVersion(options.appVersion) ?? "",
        },
        timeoutMs: 2500,
      });
      const remoteId = readUuid(result.data?.data?.deviceId);
      if (remoteId && remoteId !== target.deviceId) return false;
      return result.ok && result.data?.code === 200;
    } catch {
      return false;
    }
  }
  const pairedSummary = () => savedDirect
    ? {
        deviceId: savedDirect.deviceId,
        name: savedDirect.name,
        url: savedDirect.url,
        isPublic: isPublicHttpsHostname(new URL(savedDirect.url).hostname),
        ...(savedDirect.shortFingerprint ? { shortFingerprint: savedDirect.shortFingerprint } : {}),
      }
    : null;
  let active = connection;
  const appVersion = readAppVersion(options.appVersion);
  const runtimePlatformInfo = getRuntimePlatform();
  const runtimePlatform = runtimePlatformInfo.mobile ? "mobile" : runtimePlatformInfo.os;
  const clientDeviceName = (options.deviceName?.trim() || (runtimePlatformInfo.mobile ? "Coda Bot Android" : hostname())).slice(0, 100) || "Coda Bot";
  const getClientMeta = (): ClientHeaderMeta => ({
    clientId: localUniqueDeviceId,
    clientName: clientDeviceName,
    platform: runtimePlatform,
    appVersion: appVersion ?? "",
  });
  function publishClientPresence() {
    const meta = getClientMeta();
    void desktopAccount.publishRelayClientMetadata({
      clientId: meta.clientId,
      name: meta.clientName,
      platform: meta.platform,
      appVersion: meta.appVersion,
      connectedDeviceId: active?.kind === "relay" ? active.deviceId : undefined,
      connectedDeviceName: active?.kind === "relay" ? active.name : undefined,
      transport: active?.kind === "relay" ? (activeLanUrl ? "lan" : "relay") : "none",
    });
  }
  let remoteAppVersion = active?.appVersion;
  let activeLanUrl: string | undefined;
  let lastLanProbeFailedAt = 0;
  let activeLanProbe: { deviceId: string; promise: Promise<Awaited<ReturnType<typeof probeRelayLan>>> } | undefined;
  const lanProbeCooldownMs = 8_000;
  const restart = options.restart ? "host" : options.reload ? "reload" : "mobile";
  let changing = false;
  let committing = false;
  let syncingPrimary = false;
  let changeGeneration = 0;
  let commitQueue: Promise<unknown> = Promise.resolve();
  function runCommit<T>(task: () => Promise<T>): Promise<T> {
    const next = commitQueue.then(task, task);
    commitQueue = next.catch(() => {});
    return next;
  }
  let online: boolean | null = null;
  let lastSuccess = 0;
  let heartbeatController: AbortController | undefined;
  let heartbeatStartedAt = 0;

  async function persistRelayTrustIfChanged(
    target: RelayRemoteConnection,
    owner: DesktopAccountSnapshot,
    certificatePem: string,
    nextLanAddresses?: string[],
  ) {
    const validCert = normalizeLanCertificatePem(certificatePem, target.deviceId);
    if (!validCert) return;
    await desktopAccount.assertAccountSnapshot(owner);
    const changed =
      target.issuer !== owner.issuer ||
      target.userId !== owner.userId ||
      target.tenant !== owner.tenant ||
      target.lanCertificate !== validCert;
    target.issuer = owner.issuer;
    target.userId = owner.userId;
    target.tenant = owner.tenant;
    target.lanCertificate = validCert;
    if (nextLanAddresses?.length) {
      target.lanAddresses = readLanAddresses(nextLanAddresses);
    }
    if (changed) {
      const expectedGen = changeGeneration;
      await runCommit(async () => {
        if (expectedGen !== changeGeneration || active !== target || changing || committing) return;
        const nextText = JSON.stringify({ ...target, idScheme: 2 });
        await writeAtomic(path, nextText, { mode: 0o600 });
        savedText = nextText;
      });
    }
  }

  async function runActiveLanProbe(
    candidates: string[],
    token: string,
    lanCertificate: string,
    signal?: AbortSignal,
    force = false,
    expectedSnapshot?: DesktopAccountSnapshot,
  ): Promise<Awaited<ReturnType<typeof probeRelayLan>>> {
    const current = active;
    if (!current || current.kind !== "relay" || !candidates.length) return undefined;
    const validCert = normalizeLanCertificatePem(lanCertificate, current.deviceId);
    if (!validCert) return undefined;
    if (!force && lastLanProbeFailedAt > 0 && Date.now() - lastLanProbeFailedAt < lanProbeCooldownMs) {
      return undefined;
    }
    if (activeLanProbe && activeLanProbe.deviceId === current.deviceId) {
      return activeLanProbe.promise;
    }
    const probePromise = probeRelayLan(current.deviceId, candidates, token, validCert, getClientMeta(), signal, expectedSnapshot).then(hit => {
      if (active === current) {
        lastLanProbeFailedAt = hit ? 0 : Date.now();
      }
      return hit;
    }).finally(() => {
      if (activeLanProbe?.promise === probePromise) activeLanProbe = undefined;
    });
    activeLanProbe = { deviceId: current.deviceId, promise: probePromise };
    return probePromise;
  }

  async function refreshConnection() {
    const current = active;
    if (!current) return;
    if (heartbeatController) {
      if (Date.now() - heartbeatStartedAt < 12_000) return;
      heartbeatController.abort();
      heartbeatController = undefined;
    }
    const controller = new AbortController();
    heartbeatController = controller;
    heartbeatStartedAt = Date.now();
    try {
      if (current.kind === "relay") {
        const auth = await readRelayAuthContext(desktopAccount).catch(() => null);
        if (controller.signal.aborted || active !== current) return;
        if (!auth) {
          activeLanUrl = undefined;
          if (Date.now() - lastSuccess > 30_000) online = false;
          return;
        }
        const creds = auth.snapshot;
        // 接力地址始终是 SSO 当前配置的中继服务；已保存的旧地址在这里改正。
        const relayUrl = await desktopAccount.relayOrigin().catch(() => undefined);
        if (controller.signal.aborted || active !== current) return;
        if (relayUrl && relayUrl !== current.url) current.url = relayServerUrl(relayUrl);
        let trustedCert = getTrustedLanCertificate(current, creds);
        if (!trustedCert) {
          activeLanUrl = undefined;
        }
        // 已绑定当前账号与设备 TLS 证书时，先并发探测局域网候选地址；缺信任绑定或账号不一致时必须先从可信云端核对。
        const initialCandidates = trustedCert ? buildLanCandidates(current, activeLanUrl) : [];
        let lanHit = trustedCert && initialCandidates.length
          ? await runActiveLanProbe(initialCandidates, auth.token, trustedCert, controller.signal, true, creds)
          : undefined;
        if (controller.signal.aborted || active !== current) return;
        if (lanHit) {
          activeLanUrl = lanHit.url;
          online = true;
          lastSuccess = Date.now();
          if (lanHit.appVersion) remoteAppVersion = lanHit.appVersion;
          if (lanHit.primary !== undefined) current.primary = lanHit.primary;
          if (lanHit.primaryDirectory) current.primaryDirectory = lanHit.primaryDirectory;
          if (lanHit.lanAddresses?.length) current.lanAddresses = lanHit.lanAddresses;
        }
        const listed = await desktopAccount.listRelayDevices().catch(() => null);
        if (controller.signal.aborted || active !== current) return;
        const sameAccountListed =
          listed?.signedIn && listed.account && desktopAccount.sameAccountSnapshot(listed.account, creds);
        const device = sameAccountListed ? listed.devices.find(item => item.deviceId === current.deviceId) : undefined;
        if (device) {
          const cloudCert = normalizeLanCertificatePem(device.lanCertificate, current.deviceId);
          if (cloudCert) {
            const certChanged = trustedCert !== cloudCert;
            trustedCert = cloudCert;
            if (certChanged) lastLanProbeFailedAt = 0;
            await persistRelayTrustIfChanged(current, creds, cloudCert, device.lanAddresses);
            if (controller.signal.aborted || active !== current) return;
          } else if (device.lanAddresses.length && trustedCert) {
            current.lanAddresses = readLanAddresses(device.lanAddresses);
          }
          current.primary = device.online ? device.primary : (device.primary || current.primary);
          if (device.primaryDirectory || device.online) current.primaryDirectory = device.primaryDirectory;
          if (device.online && !device.enabled) {
            await desktopAccount.enableRelayDevice(current.deviceId, creds).catch(() => undefined);
            if (controller.signal.aborted || active !== current) return;
          }
          if (!lanHit && trustedCert) {
            const extraCandidates = buildLanCandidates(device, undefined, true).filter(addr => !initialCandidates.includes(addr));
            if (extraCandidates.length) {
              lanHit = await runActiveLanProbe(extraCandidates, auth.token, trustedCert, controller.signal, true, creds);
              if (controller.signal.aborted || active !== current) return;
            }
          }
        }
        if (lanHit && trustedCert) {
          activeLanUrl = lanHit.url;
          online = true;
          lastSuccess = Date.now();
          remoteAppVersion = lanHit.appVersion ?? readAppVersion(device?.appVersion) ?? remoteAppVersion;
          if (lanHit.primary !== undefined) current.primary = lanHit.primary;
          if (lanHit.primaryDirectory) current.primaryDirectory = lanHit.primaryDirectory;
          if (lanHit.lanAddresses?.length) current.lanAddresses = lanHit.lanAddresses;
        } else {
          activeLanUrl = undefined;
          if (device?.online) {
            online = true;
            lastSuccess = Date.now();
            remoteAppVersion = readAppVersion(device.appVersion) ?? remoteAppVersion;
          } else if (listed) {
            online = false;
          } else if (Date.now() - lastSuccess > 30_000) {
            online = false;
          }
        }
        publishClientPresence();
      } else {
        const result = await requestDirectJson<{ code?: number; data?: { appVersion?: unknown; deviceId?: unknown } }>({
          url: `${current.url}/api/mobileLink/heartbeat`,
          certificatePem: current.certificate,
          expectedFingerprint: current.fingerprint,
          method: "GET",
          headers: {
            "X-CODA-Device-Token": current.deviceToken,
            "X-CODA-Client-Id": localUniqueDeviceId,
            "X-CODA-App-Version": appVersion ?? "",
          },
          timeoutMs: 3000,
          signal: controller.signal,
        });
        const remoteId = readUuid(result.data?.data?.deviceId);
        online = result.ok && result.data?.code === 200 && (!remoteId || remoteId === current.deviceId);
        if (online) {
          lastSuccess = Date.now();
          remoteAppVersion = readAppVersion(result.data?.data?.appVersion);
        }
      }
    } catch {
      activeLanUrl = undefined;
      if (Date.now() - lastSuccess > 30_000) online = false;
    } finally {
      if (heartbeatController === controller) {
        heartbeatController = undefined;
      }
    }
  }
  const heartbeatTimer = setInterval(() => {
    if (active) void refreshConnection();
  }, 5000);
  heartbeatTimer.unref();
  if (active) void refreshConnection();
  const status = () => active
    ? {
        mode: "remote" as const,
        kind: active.kind === "relay" ? "relay" as const : "direct" as const,
        transport: active.kind === "relay" ? (activeLanUrl ? "lan" as const : "relay" as const) : "direct" as const,
        deviceId: active.deviceId,
        name: active.name,
        url: active.kind === "relay" ? (activeLanUrl || active.url) : active.url,
        ...(active.kind === "relay"
          ? {
              primary: active.primary === true,
              primaryDirectory: active.primaryDirectory || "",
              lanAddresses: active.lanAddresses ?? [],
            }
          : {}),
        appVersion,
        remoteAppVersion,
        online: online === true ? Date.now() - lastSuccess < 30000 : online,
        pairedConnection: pairedSummary(),
        allowCustomModels: active.kind !== "relay",
      }
    : {
        mode: "local" as const,
        appVersion,
        manualDisconnect,
        pairedConnection: pairedSummary(),
        allowCustomModels: true,
      };
  const router = express.Router();
  router.use(languageRequest);
  async function saveConnection(
    value: RemoteConnection | undefined,
    nextManualDisconnect = false,
    expectedGeneration = changeGeneration,
  ): Promise<boolean> {
    return runCommit(async () => {
      if (expectedGeneration !== changeGeneration) return false;
      // 进入本地提交与宿主切换阶段后互斥锁定（路由层拒绝并发切换请求），确保 onChange 副作用开始后不会因中途代次变化被半途放弃。
      committing = true;
      try {
        // 先在产生宿主副作用前校验目标地址。
        if (value) options.validateTarget?.(value.url);
        const previous = savedText;
        const next = value
          ? JSON.stringify(value.kind === "relay" ? { ...value, idScheme: 2 } : value)
          : nextManualDisconnect
            ? JSON.stringify({ mode: "local", manualDisconnect: true })
            : undefined;
        if (next) await writeAtomic(path, next, { mode: 0o600 });
        else await rm(path, { force: true });
        if (value && value.kind !== "relay") {
          savedDirect = value;
          await writeAtomic(directPath, JSON.stringify(value), { mode: 0o600 }).catch(() => {});
        }
        try {
          if (value) options.validateTarget?.(value.url);
          await options.onChange?.(Boolean(value));
          savedText = next;
          manualDisconnect = Boolean(!value && nextManualDisconnect);
          heartbeatController?.abort();
          heartbeatController = undefined;
          activeLanProbe = undefined;
          active = value;
          activeLanUrl = undefined;
          lastLanProbeFailedAt = 0;
          remoteAppVersion = value?.appVersion;
          online = null;
          if (value) void refreshConnection();
          return true;
        } catch (error) {
          if (previous) await writeAtomic(path, previous, { mode: 0o600 });
          else await rm(path, { force: true });
          throw error;
        }
      } finally {
        committing = false;
      }
    });
  }
  function completeChange(
    response: express.Response,
    value: { mode: string; url?: string; name?: string; deviceId?: string; primaryDirectory?: string; synced?: boolean },
  ) {
    if (options.restart) {
      let restarted = false;
      const restartHost = () => {
        if (restarted) return;
        restarted = true;
        clearTimeout(timer);
        options.restart?.();
      };
      // 已提交的切换必须完成；Bun 中请求被取消时可能不再触发 finish/close。
      const timer = setTimeout(restartHost, 500);
      timer.unref();
      response.once("finish", restartHost);
    }
    response.json({ ...value, restart });
  }
  async function enrichDevicesWithLanProbe(listed: Awaited<ReturnType<typeof desktopAccount.listRelayDevices>>) {
    const { devices, account } = listed;
    if (!devices.length || !account) return;
    const auth = await readRelayAuthContext(desktopAccount).catch(() => null);
    if (!auth || !desktopAccount.sameAccountSnapshot(account, auth.snapshot)) return;
    const creds = auth.snapshot;
    await desktopAccount.assertAccountSnapshot(account);
    const clientMeta = getClientMeta();
    await Promise.all(devices.map(async device => {
      const cert = normalizeLanCertificatePem(device.lanCertificate, device.deviceId);
      if (!cert) {
        device.lanAddresses = [];
        if (active?.kind === "relay" && active.deviceId === device.deviceId) {
          activeLanUrl = undefined;
        }
        return;
      }
      if (active?.kind === "relay" && active.deviceId === device.deviceId) {
        await persistRelayTrustIfChanged(active, creds, cert, device.lanAddresses);
        if (activeLanUrl && isHttpsLanAddress(activeLanUrl)) {
          device.online = true;
          device.enabled = true;
          const mergedLan = [...new Set([activeLanUrl, ...(active.lanAddresses ?? []), ...device.lanAddresses])];
          device.lanAddresses = readLanAddresses(mergedLan);
          device.lastSeenAt = Date.now();
          return;
        }
        if (lastLanProbeFailedAt > 0 && Date.now() - lastLanProbeFailedAt < lanProbeCooldownMs) {
          return;
        }
      }
      const candidates = buildLanCandidates(device);
      if (!candidates.length) return;
      const lanHit = active?.kind === "relay" && active.deviceId === device.deviceId
        ? await runActiveLanProbe(candidates, auth.token, cert, undefined, false, creds)
        : await probeRelayLan(device.deviceId, candidates, auth.token, cert, clientMeta, undefined, creds);
      if (!lanHit) return;
      if (active?.kind === "relay" && active.deviceId === device.deviceId) {
        activeLanUrl = lanHit.url;
        online = true;
        lastSuccess = Date.now();
        if (lanHit.appVersion) remoteAppVersion = lanHit.appVersion;
        if (lanHit.primary !== undefined) active.primary = lanHit.primary;
        if (lanHit.primaryDirectory) active.primaryDirectory = lanHit.primaryDirectory;
        if (lanHit.lanAddresses?.length) active.lanAddresses = lanHit.lanAddresses;
      }
      device.online = true;
      device.enabled = true;
      if (lanHit.appVersion) device.appVersion = lanHit.appVersion;
      if (lanHit.primary !== undefined) device.primary = lanHit.primary;
      if (lanHit.primaryDirectory) device.primaryDirectory = lanHit.primaryDirectory;
      const mergedLan = [...new Set([lanHit.url, ...(lanHit.lanAddresses ?? []), ...device.lanAddresses])];
      device.lanAddresses = readLanAddresses(mergedLan);
      device.lastSeenAt = Date.now();
    }));
  }

  router.get("/connection", (_request, response) => { response.json(status()); });
  router.get("/devices", async (_request, response) => {
    const relayConfig = getCloudRelayConfig();
    const relayStatus = getCloudRelayStatus();
    publishClientPresence();
    try {
      const listed = await desktopAccount.listRelayDevices(relayConfig.deviceId);
      if (listed.signedIn && listed.devices.length) {
        await enrichDevicesWithLanProbe(listed);
      }
      const clientMap = new Map<string, RelayClientItem>();
      for (const client of listed.clients ?? []) {
        if (client.id !== relayConfig.deviceId) clientMap.set(client.id, client);
      }
      for (const lanClient of relayStatus.clients ?? []) {
        if (lanClient.id !== relayConfig.deviceId) {
          clientMap.set(lanClient.id, {
            id: lanClient.id,
            clientId: lanClient.id,
            name: lanClient.name,
            platform: lanClient.platform,
            appVersion: lanClient.appVersion,
            online: true,
            connectedDeviceId: relayConfig.deviceId,
            connectedDeviceName: relayStatus.deviceName,
            transport: lanClient.channel === "lan" ? "lan" : "relay",
            lastSeenAt: lanClient.lastSeenAt,
          });
        }
      }
      const selfDevice: RelayDeviceItem = listed.selfDevice ?? {
        deviceId: relayConfig.deviceId,
        name: relayStatus.deviceName,
        platform: runtimePlatform,
        appVersion: appVersion ?? "",
        online: relayStatus.connected || relayStatus.lanAddresses.length > 0,
        enabled: relayStatus.enabled || relayConfig.primaryWorkspace,
        primary: relayConfig.primaryWorkspace,
        primaryDirectory: relayConfig.primaryDirectory,
        lanAddresses: relayStatus.lanAddresses,
        connectedAt: Date.now(),
        lastSeenAt: Date.now(),
      };
      if (relayStatus.lanAddresses.length) selfDevice.lanAddresses = relayStatus.lanAddresses;
      if (relayConfig.primaryWorkspace) selfDevice.primary = true;
      if (relayConfig.primaryDirectory) selfDevice.primaryDirectory = relayConfig.primaryDirectory;
      if (relayStatus.connected || relayStatus.lanAddresses.length > 0) selfDevice.online = true;
      if (relayStatus.enabled || relayConfig.primaryWorkspace) selfDevice.enabled = true;
      const { account: _account, ...publicListed } = listed;
      response.json({
        ...publicListed,
        selfDevice,
        clients: [...clientMap.values()].sort((left, right) => Number(right.online) - Number(left.online) || right.lastSeenAt - left.lastSeenAt),
        localDeviceId: relayConfig.deviceId,
        localPrimary: relayConfig.primaryWorkspace,
        localPrimaryDirectory: relayConfig.primaryDirectory,
        pairedConnection: pairedSummary(),
      });
    } catch (error) {
      const current = await desktopAccount.currentAccount().catch(() => ({ signedIn: false, tenant: null }));
      response.json({
        ...current,
        localDeviceId: relayConfig.deviceId,
        localPrimary: relayConfig.primaryWorkspace,
        localPrimaryDirectory: relayConfig.primaryDirectory,
        pairedConnection: pairedSummary(),
        devices: [],
        clients: [],
        error: error instanceof Error ? translateError(error) : translateMessage("获取已登录设备失败"),
      });
    }
  });
  router.use(express.json({ limit: "8kb" }));
  router.use((request, response, next) => {
    if (request.get("x-coda-workspace") !== "1") return void response.sendStatus(403);
    if (changing || committing) return void response.status(409).json({ message: translateMessage("正在切换连接，请稍候") });
    next();
  });
  async function connectToRelayDevice(deviceId: string, expectedGeneration: number) {
    const origin = relayServerUrl(await desktopAccount.relayOrigin());
    options.validateTarget?.(origin);
    const auth = await readRelayAuthContext(desktopAccount);
    const creds = auth.snapshot;
    const [enabledDevice, listed] = await Promise.all([
      desktopAccount.enableRelayDevice(deviceId, creds).catch(() => null),
      desktopAccount.listRelayDevices(undefined, creds).catch(() => null),
    ]);
    await desktopAccount.assertAccountSnapshot(creds);
    const listedDevice = listed?.account && desktopAccount.sameAccountSnapshot(listed.account, creds)
      ? listed.devices.find(item => item.deviceId === deviceId)
      : undefined;
    const baseDevice = listedDevice ?? enabledDevice;
    const trustedOwner = creds;
    const lanCertificate = normalizeLanCertificatePem(listedDevice?.lanCertificate ?? enabledDevice?.lanCertificate, deviceId);
    const candidates = lanCertificate
      ? buildLanCandidates(
          {
            name: baseDevice?.name,
            lanAddresses: [
              ...(listedDevice?.lanAddresses ?? []),
              ...(enabledDevice?.lanAddresses ?? []),
            ],
          },
          undefined,
          true,
        )
      : [];
    const lanHit = lanCertificate && candidates.length
      ? await probeRelayLan(deviceId, candidates, auth.token, lanCertificate, getClientMeta(), undefined, creds)
      : undefined;
    if (!enabledDevice && !lanHit && !listedDevice?.online) {
      throw Object.assign(new Error("这台电脑当前不在线，请确认电脑上的 Coda Bot 已打开并登录同一账号"), { status: 503 });
    }
    const name = (lanHit?.name || baseDevice?.name || "Coda Bot").slice(0, 128);
    const resolvedAppVersion = lanHit?.appVersion ?? readAppVersion(baseDevice?.appVersion);
    const primary = Boolean(lanHit?.primary ?? baseDevice?.primary);
    const primaryDirectory = lanHit?.primaryDirectory || baseDevice?.primaryDirectory || "";
    const lanAddresses = lanCertificate
      ? readLanAddresses([
          ...(lanHit ? [lanHit.url, ...(lanHit.lanAddresses ?? [])] : []),
          ...(listedDevice?.lanAddresses ?? []),
          ...(enabledDevice?.lanAddresses ?? []),
        ])
      : [];
    await desktopAccount.assertAccountSnapshot(creds);
    const committed = await saveConnection({
      kind: "relay",
      url: origin,
      deviceId,
      ...(lanCertificate
        ? { issuer: trustedOwner.issuer, userId: trustedOwner.userId, tenant: trustedOwner.tenant, lanCertificate }
        : {}),
      name,
      appVersion: resolvedAppVersion,
      primary,
      primaryDirectory,
      lanAddresses,
    }, false, expectedGeneration);
    if (!committed) return undefined;
    if (lanHit && lanCertificate && active?.kind === "relay" && active.deviceId === deviceId) {
      activeLanUrl = lanHit.url;
      online = true;
      lastSuccess = Date.now();
    }
    publishClientPresence();
    return {
      url: activeLanUrl || origin,
      name,
      deviceId,
      primaryDirectory,
    };
  }
  router.post("/syncPrimary", async (request, response) => {
    const force = request.body?.force === true;
    const forceRelay = request.body?.forceRelay === true;
    const relayConfig = getCloudRelayConfig();
    if (relayConfig.primaryWorkspace) {
      response.json({ synced: false, reason: "selfPrimary" });
      return;
    }
    if (!force && manualDisconnect) {
      response.json({ synced: false, reason: "manualDisconnect" });
      return;
    }
    if (syncingPrimary) {
      response.json({ synced: false, reason: "syncing" });
      return;
    }
    if (options.reserveSwitch && !options.reserveSwitch()) {
      response.json({ synced: false, reason: "busy" });
      return;
    }
    const myGeneration = changeGeneration;
    const wasManualDisconnect = manualDisconnect;
    syncingPrimary = true;
    try {
      // 主动断开状态下仅当新完成账号登录（force && listed.signedIn）时才恢复自动连接，未登录时不恢复旧配对；
      // 确认已登录后仍遵守“配对直连优先于同账号接力”的既定优先级。
      const preloadedListed = wasManualDisconnect ? await desktopAccount.listRelayDevices(relayConfig.deviceId) : undefined;
      if (myGeneration !== changeGeneration || (!force && manualDisconnect)) {
        response.json({ synced: false, reason: "superseded" });
        return;
      }
      if (wasManualDisconnect && !preloadedListed?.signedIn) {
        response.json({ synced: false, reason: "unsigned" });
        return;
      }
      if (!forceRelay && active && active.kind !== "relay") {
        const directOk = await probeDirect(active);
        if (myGeneration !== changeGeneration || (!force && manualDisconnect)) {
          response.json({ synced: false, reason: "superseded" });
          return;
        }
        if (directOk) {
          online = true;
          lastSuccess = Date.now();
          response.json({
            synced: false,
            alreadyConnected: true,
            reason: "preferDirect",
            name: active.name,
            url: active.url,
          });
          return;
        }
      }
      if (!forceRelay && !active && savedDirect) {
        const directOk = await probeDirect(savedDirect);
        if (myGeneration !== changeGeneration || (!force && manualDisconnect)) {
          response.json({ synced: false, reason: "superseded" });
          return;
        }
        if (directOk) {
          const committed = await saveConnection(savedDirect, false, myGeneration);
          if (!committed) {
            response.json({ synced: false, reason: "superseded" });
            return;
          }
          completeChange(response, {
            synced: true,
            mode: "remote",
            url: savedDirect.url,
            name: savedDirect.name,
          });
          return;
        }
      }
      const listed = preloadedListed ?? await desktopAccount.listRelayDevices(relayConfig.deviceId);
      if (myGeneration !== changeGeneration || (!force && manualDisconnect)) {
        response.json({ synced: false, reason: "superseded" });
        return;
      }
      if (!listed.signedIn) {
        response.json({ synced: false, reason: "unsigned" });
        return;
      }
      if (listed.devices.length) {
        await enrichDevicesWithLanProbe(listed);
      }
      if (myGeneration !== changeGeneration || (!force && manualDisconnect)) {
        response.json({ synced: false, reason: "superseded" });
        return;
      }
      const primaryDevice =
        listed.devices.find(item => item.primary && item.online) ??
        listed.devices.find(item => Boolean(item.primaryDirectory) && item.online) ??
        (listed.devices.filter(item => item.online).length === 1 ? listed.devices.find(item => item.online) : undefined);
      if (!primaryDevice) {
        response.json({ synced: false, reason: "noPrimary" });
        return;
      }
      if (active?.kind === "relay" && active.deviceId === primaryDevice.deviceId) {
        response.json({
          synced: false,
          alreadyConnected: true,
          deviceId: primaryDevice.deviceId,
          name: primaryDevice.name,
          primaryDirectory: primaryDevice.primaryDirectory,
        });
        return;
      }
      const connected = await connectToRelayDevice(primaryDevice.deviceId, myGeneration);
      if (!connected) {
        response.json({ synced: false, reason: "superseded" });
        return;
      }
      completeChange(response, {
        synced: true,
        mode: "remote",
        url: connected.url,
        name: connected.name,
        deviceId: connected.deviceId,
        primaryDirectory: connected.primaryDirectory,
      });
    } catch (error) {
      const status = (error as { status?: number })?.status;
      response.status(Number.isInteger(status) && status! >= 400 && status! <= 599 ? status! : 502).json({
        synced: false,
        message: error instanceof Error ? translateError(error) : translateMessage("同步主工作区失败"),
      });
    } finally {
      syncingPrimary = false;
      options.releaseSwitch?.();
    }
  });
  router.post("/connect", async (request, response) => {
    if (request.body?.useSavedDirect === true) {
      if (!savedDirect) {
        response.status(400).json({ message: translateMessage("当前没有已保存的配对连接记录") });
        return;
      }
      changing = true;
      const myGeneration = ++changeGeneration;
      try {
        const reachable = await probeDirect(savedDirect);
        if (!reachable) {
          throw Object.assign(new Error("已保存的配对设备当前不可达，请检查网络或重新扫码配对"), { status: 502 });
        }
        const committed = await saveConnection(savedDirect, false, myGeneration);
        if (!committed) throw Object.assign(new Error("正在切换连接，请稍候"), { status: 409 });
        completeChange(response, {
          mode: "remote",
          url: savedDirect.url,
          name: savedDirect.name,
          deviceId: savedDirect.deviceId,
        });
      } catch (error) {
        const status = (error as { status?: number })?.status;
        response.status(Number.isInteger(status) && status! >= 400 && status! <= 599 ? status! : 502).json({
          message: error instanceof Error ? translateError(error) : translateMessage("无法恢复配对连接"),
        });
      } finally {
        changing = false;
      }
      return;
    }
    if (request.body?.deviceId !== undefined) {
      const deviceId = request.body.deviceId;
      if (typeof deviceId !== "string" || !/^[0-9a-f-]{36}$/.test(deviceId)) {
        response.status(400).json({ message: translateMessage("请选择有效的已登录设备") });
        return;
      }
      if (deviceId.toLowerCase() === localUniqueDeviceId) {
        response.status(400).json({ message: translateMessage("不能连接当前设备自己") });
        return;
      }
      changing = true;
      const myGeneration = ++changeGeneration;
      try {
        const connected = await connectToRelayDevice(deviceId.toLowerCase(), myGeneration);
        if (!connected) throw Object.assign(new Error("正在切换连接，请稍候"), { status: 409 });
        completeChange(response, {
          mode: "remote",
          url: connected.url,
          name: connected.name,
          deviceId: connected.deviceId,
          primaryDirectory: connected.primaryDirectory,
        });
      } catch (error) {
        const status = (error as { status?: number })?.status;
        response.status(Number.isInteger(status) && status! >= 400 && status! <= 599 ? status! : 502).json({
          message: error instanceof Error ? translateError(error) : translateMessage("无法连接已登录设备"),
        });
      } finally {
        changing = false;
      }
      return;
    }

    let pair: { url: string; code: string; fingerprint?: string; expectedDeviceId?: string; manual: boolean };
    try {
      if (request.body?.qrCode !== undefined) {
        const text = request.body.qrCode;
        if (typeof text !== "string" || text.length > 4096) throw new Error("请扫描 Coda Bot 的互联二维码");
        const value = JSON.parse(text);
        if (value.type !== "codaMobile" || typeof value.code !== "string" || !/^[\w-]{32,256}$/.test(value.code)) {
          throw new Error("请扫描 Coda Bot 的互联二维码");
        }
        if (value.version !== 2) throw new Error("二维码版本过旧，请把两端升级到同一版本后重新生成二维码");
        const fingerprint = normalizeCertificateFingerprint(value.fingerprint);
        if (!fingerprint) throw new Error("二维码缺少证书指纹，请重新生成");
        const expectedDeviceId = readUuid(value.deviceId);
        if (expectedDeviceId && expectedDeviceId === localUniqueDeviceId) {
          throw new Error("不能连接当前设备自己");
        }
        pair = { url: serverUrl(value.url), code: value.code, fingerprint, expectedDeviceId, manual: false };
      } else {
        if (typeof request.body?.code !== "string" || !/^\d{12}$/.test(request.body.code.trim())) throw new Error("请输入 12 位数字配对码");
        pair = { url: serverUrl(request.body?.url), code: request.body.code.trim(), manual: true };
      }
      options.validateTarget?.(pair.url);
    } catch (error) {
      const status = (error as { status?: number })?.status;
      response.status(Number.isInteger(status) && status! >= 400 && status! <= 599 ? status! : 400).json({ message: error instanceof Error ? translateError(error) : translateMessage("二维码无效") });
      return;
    }
    changing = true;
    const myGeneration = ++changeGeneration;
    try {
      // 先取对端实际提供的证书：二维码路径要求与二维码指纹一致；手工码路径先固定观察到的证书再用配对码做通道绑定。
      const inspection = await inspectDirectTlsEndpoint(pair.url, pair.manual
        ? { timeoutMs: 5000 }
        : { expectedFingerprint: pair.fingerprint, timeoutMs: 5000 });
      const pinnedCertificate = inspection.mode === "pinned" ? inspection.certificatePem : undefined;
      const deviceName = options.deviceName?.trim().slice(0, 100) || "Coda Bot";
      let expectedServerProof: string | undefined;
      let body: string;
      if (pair.manual) {
        const binding = inspection.mode === "pinned"
          ? certificatePairingBinding(inspection.fingerprint256)
          : hostnamePairingBinding(new URL(pair.url).hostname);
        if (!binding) throw new Error("无法确定对方的 TLS 身份，请改用二维码配对");
        const clientNonce = randomBytes(24).toString("base64url");
        const proofs = await deriveManualPairingProofs(pair.code, binding, clientNonce);
        expectedServerProof = proofs.serverProof;
        body = JSON.stringify({
          clientNonce,
          clientProof: proofs.clientProof,
          name: deviceName,
          deviceId: localUniqueDeviceId,
          ...(appVersion ? { appVersion } : {}),
        });
      } else {
        body = JSON.stringify({
          code: pair.code,
          name: deviceName,
          deviceId: localUniqueDeviceId,
          ...(appVersion ? { appVersion } : {}),
        });
      }
      const result = await requestDirectJson<{
        code?: number;
        message?: string;
        data?: {
          deviceId?: unknown;
          name?: unknown;
          deviceToken?: unknown;
          appVersion?: unknown;
          fingerprint?: unknown;
          shortFingerprint?: unknown;
          serverProof?: unknown;
        };
      }>({
        url: `${pair.url}/api/mobileLink/pair`,
        certificatePem: pinnedCertificate,
        expectedFingerprint: pinnedCertificate ? inspection.fingerprint256 : undefined,
        method: "POST",
        headers: { "Content-Type": "application/json", "Accept-Language": request.get("accept-language") ?? "" },
        body,
        timeoutMs: 15000,
      });
      const bodyData = result.data;
      if (!result.ok || bodyData?.code !== 200) {
        throw Object.assign(new Error(bodyData?.message || "连接失败，请刷新二维码重试"), {
          status: result.ok ? 502 : result.statusCode,
        });
      }
      const data = bodyData.data;
      const remoteDeviceId = readUuid(data?.deviceId);
      if (!data || !remoteDeviceId || typeof data.name !== "string" || typeof data.deviceToken !== "string"
        || !/^[\w-]{32,256}$/.test(data.deviceToken)) {
        throw new Error("对方版本过旧或返回了无效的设备唯一标识符，请将两端升级到同一版本后重新配对");
      }
      if (remoteDeviceId === localUniqueDeviceId) {
        throw new Error("不能连接当前设备自己");
      }
      if (pair.expectedDeviceId && remoteDeviceId !== pair.expectedDeviceId) {
        throw new Error("目标设备唯一标识符与二维码不一致，配对已中止");
      }
      if (pair.manual && !verifyPairingProof(data.serverProof, expectedServerProof ?? "")) {
        throw new Error("对方未能证明持有当前证书对应的配对信息，配对已中止，请重新生成配对码");
      }
      if (inspection.mode === "pinned") {
        const responseFingerprint = normalizeCertificateFingerprint(data.fingerprint);
        if (responseFingerprint && responseFingerprint !== inspection.fingerprint256) {
          throw new Error("服务器证书在配对过程中发生变化，请重试");
        }
      }
      options.validateTarget?.(pair.url);
      const committed = await saveConnection({
        kind: "direct",
        deviceId: remoteDeviceId,
        url: pair.url,
        name: data.name.slice(0, 128),
        deviceToken: data.deviceToken,
        ...(pinnedCertificate
          ? { certificate: pinnedCertificate, fingerprint: inspection.fingerprint256, shortFingerprint: inspection.shortFingerprint }
          : {}),
        appVersion: readAppVersion(data.appVersion),
      }, false, myGeneration);
      if (!committed) throw Object.assign(new Error("正在切换连接，请稍候"), { status: 409 });
      completeChange(response, { mode: "remote", url: pair.url, name: data.name, deviceId: remoteDeviceId });
    } catch (error) {
      // 不将请求对象或设备凭据写入日志/错误页。
      const status = (error as { status?: number })?.status;
      response.status(Number.isInteger(status) && status! >= 400 && status! <= 599 ? status! : 502).json({ message: error instanceof Error ? translateError(error) : translateMessage("无法连接服务器") });
    } finally {
      changing = false;
    }
  });
  router.post("/disconnect", async (request, response) => {
    changing = true;
    const myGeneration = ++changeGeneration;
    try {
      if (request.body?.clearSavedDirect === true) {
        savedDirect = undefined;
        await rm(directPath, { force: true }).catch(() => {});
      }
      const committed = await saveConnection(undefined, true, myGeneration);
      if (!committed) throw Object.assign(new Error("正在切换连接，请稍候"), { status: 409 });
      completeChange(response, { mode: "local" });
    } finally {
      changing = false;
    }
  });
  const proxyHandler = remoteProxy(
    () => active,
    () => activeLanUrl,
    (url?: string) => {
      activeLanUrl = url && isHttpsLanAddress(url) ? url : undefined;
      if (activeLanUrl) {
        online = true;
        lastSuccess = Date.now();
      }
    },
    () => {
      online = true;
      lastSuccess = Date.now();
    },
    (token: string, lanCertificate: string, expectedSnapshot?: DesktopAccountSnapshot) => {
      const target = active;
      if (!target || target.kind !== "relay") return Promise.resolve(undefined);
      const candidates = buildLanCandidates(target);
      if (!candidates.length) return Promise.resolve(undefined);
      return runActiveLanProbe(candidates, token, lanCertificate, undefined, false, expectedSnapshot).then(hit => {
        if (hit && active === target) {
          activeLanUrl = hit.url;
          online = true;
          lastSuccess = Date.now();
          if (hit.lanAddresses?.length) target.lanAddresses = hit.lanAddresses;
          return hit.url;
        }
        return undefined;
      });
    },
    () => {
      void refreshConnection();
    },
    () => lastLanProbeFailedAt === 0,
    getClientMeta,
    desktopAccount,
  );
  return {
    router,
    get remote() { return Boolean(active); },
    get proxy() { return active ? proxyHandler : undefined; },
    stop() { clearInterval(heartbeatTimer); heartbeatController?.abort(); },
  };
}

const maxReplayableBodyBytes = 256 * 1024;

function readReplayableBody(request: express.Request, maxBytes: number): Promise<Buffer | null> {
  const declared = Number(request.headers["content-length"]);
  if (!Number.isInteger(declared) || declared < 0 || declared > maxBytes || request.headers["transfer-encoding"]) {
    return Promise.resolve(null);
  }
  if (declared === 0) return Promise.resolve(Buffer.alloc(0));
  return new Promise(resolve => {
    const chunks: Buffer[] = [];
    let total = 0;
    const onData = (chunk: Buffer | string) => {
      const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk);
      total += buf.length;
      if (total > maxBytes) {
        cleanup();
        resolve(null);
        return;
      }
      chunks.push(buf);
    };
    const onEnd = () => {
      cleanup();
      resolve(Buffer.concat(chunks, total));
    };
    const onError = () => {
      cleanup();
      resolve(null);
    };
    const cleanup = () => {
      request.off("data", onData);
      request.off("end", onEnd);
      request.off("error", onError);
    };
    request.on("data", onData);
    request.on("end", onEnd);
    request.on("error", onError);
  });
}

function remoteProxy(
  getConnection: () => RemoteConnection | undefined,
  getActiveLanUrl: () => string | undefined,
  setActiveLanUrl: (url?: string) => void,
  markProxySuccess: () => void,
  triggerLanProbe: (token: string, lanCertificate: string, expectedSnapshot?: DesktopAccountSnapshot) => Promise<string | undefined>,
  refreshTrustFromCloud: () => void,
  shouldWaitInitialLanProbe: () => boolean,
  getClientMeta: () => ClientHeaderMeta,
  desktopAccount: typeof import("./utils/desktop/account"),
): express.RequestHandler {
  return (request, response) => {
    void (async () => {
      const connection = getConnection();
      if (!connection) {
        showConnectionError(response, "当前未连接远端设备。", request.path === "/");
        return;
      }
      const localOrigin = `http://${request.get("host")}`;
      const queryStart = request.originalUrl.indexOf("?");
      const pathname = queryStart < 0 ? request.originalUrl : request.originalUrl.slice(0, queryStart);
      const search = queryStart < 0 ? "" : request.originalUrl.slice(queryStart);
      const hopHeaders = ["connection", "keep-alive", "proxy-authenticate", "proxy-authorization", "te", "trailer", "transfer-encoding", "upgrade"];
      const baseHeaders = { ...request.headers };
      for (const name of [...hopHeaders, ...(request.get("connection") ?? "").toLowerCase().split(/\s*,\s*/), "cookie", "host", "origin", "referer", "forwarded", "x-coda-desktop", "x-coda-local-client"]) delete baseHeaders[name];
      for (const name of Object.keys(baseHeaders)) if (name.startsWith("x-forwarded-")) delete baseHeaders[name];

      const useVaultProxy = connection.kind === "relay" && isAccountVaultAuthorityExpected();
      let relayToken = "";
      let relayAccount: DesktopAccountSnapshot | undefined;
      let trustedLanCert: string | undefined;
      if (connection.kind === "relay") {
        let auth: RelayAuthContext;
        try {
          auth = await readRelayAuthContext(desktopAccount);
          relayToken = auth.token;
          relayAccount = auth.snapshot;
        } catch (error) {
          const status = (error as { status?: number })?.status;
          const msg = status === 401 || status === 403
            ? "登录状态已失效，请切回本机重新登录账号。"
            : "网络暂时不可用，正在恢复接力连接，请稍后重试。";
          showConnectionError(response, msg, request.path === "/");
          return;
        }
        const relayUrl = await desktopAccount.relayOrigin().catch(() => undefined);
        if (relayUrl && relayUrl !== connection.url) connection.url = relayUrl;
        trustedLanCert = getTrustedLanCertificate(connection, relayAccount);
        if (!trustedLanCert) {
          setActiveLanUrl(undefined);
          refreshTrustFromCloud();
        }
        const clientMeta = getClientMeta();
        if (useVaultProxy) {
          delete baseHeaders.authorization;
          baseHeaders[accountTenantHeader] = relayAccount.tenant;
          baseHeaders[accountEpochHeader] = String(relayAccount.epoch);
        } else {
          baseHeaders.authorization = `Bearer ${relayToken}`;
        }
        baseHeaders["x-coda-relay-device"] = connection.deviceId;
        baseHeaders["x-coda-client-id"] = clientMeta.clientId;
        baseHeaders["x-coda-client-name"] = encodeURIComponent(clientMeta.clientName);
        baseHeaders["x-coda-client-platform"] = clientMeta.platform;
        baseHeaders["x-coda-app-version"] = clientMeta.appVersion;
      } else {
        const clientMeta = getClientMeta();
        baseHeaders["x-coda-device-token"] = connection.deviceToken;
        baseHeaders["x-coda-client-id"] = clientMeta.clientId;
        baseHeaders["x-coda-app-version"] = clientMeta.appVersion;
      }

      const isSafeMethod = ["GET", "HEAD", "OPTIONS"].includes(request.method.toUpperCase());
      const hasBody = Boolean(request.headers["content-length"] || request.headers["transfer-encoding"]);
      const bufferedBody = hasBody ? await readReplayableBody(request, maxReplayableBodyBytes) : Buffer.alloc(0);
      const streamedBody = hasBody && bufferedBody === null;
      if (relayAccount) {
        try { await desktopAccount.assertAccountSnapshot(relayAccount); }
        catch { return showConnectionError(response, "登录账号已变化，请重新连接。", request.path === "/"); }
      }

      let initialLanUrl = connection.kind === "relay" && trustedLanCert ? getActiveLanUrl() : undefined;
      if (initialLanUrl && !isHttpsLanAddress(initialLanUrl)) {
        setActiveLanUrl(undefined);
        initialLanUrl = undefined;
      }
      if (connection.kind === "relay" && !initialLanUrl && (relayToken || useVaultProxy) && trustedLanCert) {
        if (shouldWaitInitialLanProbe()) {
          initialLanUrl = await triggerLanProbe(relayToken, trustedLanCert, relayAccount);
        } else {
          void triggerLanProbe(relayToken, trustedLanCert, relayAccount);
        }
      }

      let retriedAuth = false;
      let retriedEnable = false;

      const sendToUpstream = (baseUrl: string, isLanAttempt: boolean) => {
        void (async () => {
          const logicalTarget = new URL(baseUrl);
          logicalTarget.pathname = pathname;
          logicalTarget.search = search;
          const headers: Record<string, string | string[] | undefined> = {
            ...baseHeaders,
            origin: baseUrl,
            referer: `${baseUrl}/`,
          };
          let requestTarget = logicalTarget;
          let requestOptions: RequestOptions;
          let directTlsLan = false;
          if (useVaultProxy) {
            if (!relayAccount) {
              showConnectionError(response, "登录状态已失效，请切回本机重新登录账号。", request.path === "/");
              return;
            }
            let proxyEndpoint: { url: string; proxyToken: string };
            if (isLanAttempt) {
              if (!trustedLanCert || !isHttpsLanAddress(baseUrl)) {
                setActiveLanUrl(undefined);
                sendToUpstream(connection.url, false);
                return;
              }
              try {
                const targetId = await ensureRegisteredLanTarget(baseUrl, connection.deviceId, trustedLanCert, relayAccount);
                proxyEndpoint = requireAccountVaultAuthority().relayLanProxyEndpoint(targetId);
              } catch {
                setActiveLanUrl(undefined);
                refreshTrustFromCloud();
                sendToUpstream(connection.url, false);
                return;
              }
            } else {
              try {
                proxyEndpoint = requireAccountVaultAuthority().relayCloudProxyEndpoint();
              } catch {
                showConnectionError(response, "网络暂时不可用，正在恢复接力连接，请稍后重试。", request.path === "/");
                return;
              }
            }
            const proxyBase = new URL(proxyEndpoint.url);
            const normalizedPath = pathname.startsWith("/") ? pathname : `/${pathname}`;
            requestTarget = new URL(`${proxyBase.origin}${proxyBase.pathname}${normalizedPath}${search}`);
            headers[accountVaultProxyTokenHeader] = proxyEndpoint.proxyToken;
            requestOptions = {
              protocol: requestTarget.protocol,
              hostname: requestTarget.hostname,
              port: requestTarget.port ? Number(requestTarget.port) : 80,
              path: `${requestTarget.pathname}${requestTarget.search}`,
              method: request.method,
              headers,
            };
          } else if (isLanAttempt) {
            if (connection.kind !== "relay" || !trustedLanCert || !isHttpsLanAddress(baseUrl)) {
              setActiveLanUrl(undefined);
              sendToUpstream(connection.url, false);
              return;
            }
            try {
              requestOptions = createLanTlsRequestOptions({
                url: logicalTarget,
                deviceId: connection.deviceId,
                certificatePem: trustedLanCert,
                method: request.method,
                headers,
              });
              directTlsLan = true;
            } catch {
              setActiveLanUrl(undefined);
              refreshTrustFromCloud();
              sendToUpstream(connection.url, false);
              return;
            }
          } else if (connection.kind === "direct") {
            try {
              requestOptions = createDirectTlsRequestOptions({
                url: logicalTarget,
                certificatePem: connection.certificate,
                expectedFingerprint: connection.fingerprint,
                method: request.method,
                headers,
              });
            } catch {
              showConnectionError(response, "无法验证对方设备的加密连接，请重新扫码或输入配对码连接。", request.path === "/");
              return;
            }
          } else {
            requestOptions = {
              protocol: logicalTarget.protocol,
              hostname: logicalTarget.hostname,
              port: logicalTarget.port ? Number(logicalTarget.port) : (logicalTarget.protocol === "https:" ? 443 : 80),
              path: `${logicalTarget.pathname}${logicalTarget.search}`,
              method: request.method,
              headers,
            };
          }

          let upstreamResponse: IncomingMessage | undefined;
          let settled = false;
          let bodySent = false;
          let socketConnectTimer: ReturnType<typeof setTimeout> | undefined;
          const upstream = (requestTarget.protocol === "https:" ? httpsRequest : httpRequest)(requestOptions, result => {
            settled = true;
            upstreamResponse = result;
            clearTimeout(socketConnectTimer);
            clearTimeout(headerTimeout);
            const statusCode = result.statusCode ?? 502;
            const isAccountProxyError = useVaultProxy && result.headers[accountProxyErrorHeader] === "1";
            const isLanRelayReject = isLanAttempt && result.headers["x-coda-relay-reject"] === "1";

            // Tauri 受信代理下，LAN 目標過期（404）或 LAN 連線／TLS 握手失敗（代理回 502/503）且請求可重放時，清除失效 LAN 緩存並回退雲端中繼。
            if (
              useVaultProxy &&
              isLanAttempt &&
              !streamedBody &&
              !response.destroyed &&
              !response.headersSent &&
              (statusCode === 404 || (isAccountProxyError && (statusCode === 502 || statusCode === 503)))
            ) {
              result.resume();
              invalidateRegisteredLanTargetsForOrigin(baseUrl);
              setActiveLanUrl(undefined);
              refreshTrustFromCloud();
              sendToUpstream(connection.url, false);
              return;
            }

            // 内网直连在入口处因设备不匹配、接力关闭或令牌过期被拒绝（业务尚未执行）且请求可重放时，清除失效 LAN 缓存并无缝回退到云端中继。
            if (isLanRelayReject && !streamedBody && !response.destroyed && !response.headersSent) {
              result.resume();
              setActiveLanUrl(undefined);
              void (async () => {
                if (statusCode === 401) {
                  await desktopAccount.invalidateWorkbenchAccessToken(useVaultProxy ? undefined : relayToken);
                  const fresh = await readRelayAuthContext(desktopAccount).catch(() => null);
                  if (!fresh || !relayAccount || !desktopAccount.sameAccountSnapshot(relayAccount, fresh.snapshot)) {
                    if (!response.destroyed && !response.headersSent) showConnectionError(response, "登录账号已变化，请重新连接。", request.path === "/");
                    return;
                  }
                  if (!useVaultProxy) {
                    relayToken = fresh.token;
                    baseHeaders.authorization = `Bearer ${relayToken}`;
                  }
                }
                if (!response.destroyed && !response.headersSent) {
                  sendToUpstream(connection.url, false);
                }
              })();
              return;
            }

            // 云端接力入口返回 401（令牌刚过期或服务端会话刷新，尚未转发给电脑）时，作废旧缓存并刷新令牌自动重试一次。
            if (!isLanAttempt && connection.kind === "relay" && statusCode === 401 && !isAccountProxyError && !retriedAuth && !streamedBody && !response.destroyed && !response.headersSent) {
              retriedAuth = true;
              result.resume();
              if (useVaultProxy) {
                showConnectionError(response, "登录状态已失效，请切回本机重新登录账号。", request.path === "/");
                return;
              }
              void (async () => {
                await desktopAccount.invalidateWorkbenchAccessToken(relayToken);
                const fresh = await desktopAccount.currentWorkbenchCredentials().catch(() => null);
                if (fresh && relayAccount && desktopAccount.sameAccountSnapshot(relayAccount, fresh) && !response.destroyed && !response.headersSent) {
                  relayToken = fresh.token;
                  baseHeaders.authorization = `Bearer ${relayToken}`;
                  sendToUpstream(connection.url, false);
                  return;
                }
                if (!response.destroyed && !response.headersSent) {
                  showConnectionError(response, "登录状态已失效，请切回本机重新登录账号。", request.path === "/");
                }
              })();
              return;
            }

            // 云端接力返回 503（中继入口因电脑未开启接力直接拒绝，尚未转发给电脑）时，尝试主动唤醒开启并重试一次。
            if (!isLanAttempt && connection.kind === "relay" && statusCode === 503 && !isAccountProxyError && !retriedEnable && !streamedBody && !response.destroyed && !response.headersSent) {
              retriedEnable = true;
              result.resume();
              void (async () => {
                const enabled = await desktopAccount.enableRelayDevice(connection.deviceId, relayAccount).catch(() => null);
                if (enabled?.online && !response.destroyed && !response.headersSent) {
                  sendToUpstream(connection.url, false);
                  return;
                }
                if (!response.destroyed && !response.headersSent) {
                  showConnectionError(response, "这台电脑当前不在线或未开启接力，请确认电脑端 Coda Bot 正在运行。", request.path === "/");
                }
              })();
              return;
            }

            if (statusCode < 500 && statusCode !== 401) {
              if (isLanAttempt) setActiveLanUrl(baseUrl);
              else markProxySuccess();
            }

            if (request.path === "/" && statusCode >= 400) {
              result.resume();
              showConnectionError(response, statusCode === 401 ? "连接已失效，请切回本机后重新连接。" : "服务器暂时不可用。");
              return;
            }
            const location = result.headers.location;
            if (location) {
              const redirect = URL.canParse(location, logicalTarget.href) ? new URL(location, logicalTarget) : undefined;
              if (!redirect || (redirect.origin !== baseUrl && redirect.origin !== connection.url)) {
                result.resume();
                showConnectionError(response, "服务器返回了其他地址，请重新连接。", request.path === "/");
                return;
              }
              result.headers.location = `${localOrigin}${redirect.pathname}${redirect.search}${redirect.hash}`;
            }
            response.status(statusCode);
            const skip = [...hopHeaders, ...(result.headers.connection ?? "").toLowerCase().split(/\s*,\s*/), "set-cookie", "content-security-policy", "cache-control", "strict-transport-security", "referrer-policy", accountProxyErrorHeader];
            for (const [name, value] of Object.entries(result.headers)) {
              // 页面的 CSP 由本机入口决定，上游的不转发；素材响应的 sandbox 是文件隔离策略，丢掉后 HTML/SVG 素材能以本机来源执行。
              const sandbox = name === "content-security-policy" && value === "sandbox";
              if (value !== undefined && (sandbox || !skip.includes(name))) response.setHeader(name, value);
            }
            result.on("error", () => response.destroy());
            result.pipe(response);
          });
          const flushBufferedRequest = () => {
            if (bodySent) return;
            bodySent = true;
            if (bufferedBody && bufferedBody.length > 0) upstream.end(bufferedBody);
            else upstream.end();
          };
          if (directTlsLan) {
            socketConnectTimer = setTimeout(() => {
              upstream.destroy(new Error("局域网连接超时"));
            }, 2000);
            socketConnectTimer.unref();
            upstream.once("socket", socket => {
              const tlsSocket = socket as TLSSocket;
              const onSecureReady = () => {
                if (tlsSocket.encrypted !== true || !tlsSocket.authorized) {
                  upstream.destroy(new Error("局域网设备 TLS 身份尚未通过验证"));
                  return;
                }
                clearTimeout(socketConnectTimer);
                if (!streamedBody) flushBufferedRequest();
              };
              if (tlsSocket.encrypted !== true) {
                upstream.destroy(new Error("局域网直连必须使用 TLS"));
                return;
              }
              if (tlsSocket.authorized) onSecureReady();
              else tlsSocket.once("secureConnect", onSecureReady);
            });
          }
          const timeoutMs = isLanAttempt && !hasBody ? 3000 : 20000;
          const headerTimeout = setTimeout(() => upstream.destroy(new Error("连接服务器超时")), timeoutMs);
          headerTimeout.unref();
          const close = () => {
            clearTimeout(socketConnectTimer);
            clearTimeout(headerTimeout);
            upstreamResponse?.destroy();
            upstream.destroy();
            request.socket.off("close", close);
          };
          upstream.on("error", () => {
            clearTimeout(socketConnectTimer);
            clearTimeout(headerTimeout);
            request.off("aborted", close);
            request.socket.off("close", close);
            response.off("close", close);
            if (isLanAttempt) {
              setActiveLanUrl(undefined);
              refreshTrustFromCloud();
              // 安全方法（GET/HEAD）或局域网 TLS 握手尚未完成（请求字节尚未发出）时，可安全重放至云端中继而不会造成重复写操作。
              if (!settled && !streamedBody && (isSafeMethod || !bodySent || useVaultProxy) && !response.destroyed && !response.headersSent) {
                sendToUpstream(connection.url, false);
                return;
              }
            }
            if (response.destroyed) return;
            if (response.headersSent) return void response.destroy();
            showConnectionError(response, "无法连接服务器，请检查电脑是否运行、网络和防火墙设置。", request.path === "/");
          });
          request.once("aborted", close);
          request.socket.once("close", close);
          response.once("close", close);
          // ACT: LAN 尝试等待 TLS 握手与设备证书校验完成后再写出缓冲体，确保切网或证书轮换导致 LAN 握手失败时写请求零副作用秒切云端；大体积上传保持流式管道传输。
          if (streamedBody) {
            bodySent = true;
            request.pipe(upstream);
          } else if (!directTlsLan) {
            flushBufferedRequest();
          }
        })();
      };

      sendToUpstream(initialLanUrl || connection.url, Boolean(initialLanUrl));
    })();
  };
}

function showConnectionError(response: express.Response, message: string, page = true) {
  message = translateMessage(message);
  if (!page) return void response.status(502).json({ message });
  const locale = getLocale();
  const title = Bun.escapeHTML(translateMessage("连接未完成"));
  const retry = Bun.escapeHTML(translateMessage("重试"));
  const disconnect = Bun.escapeHTML(translateMessage("断开并独立运行"));
  const failure = Bun.escapeHTML(translateMessage("切换失败，请重试"));
  // 错误页来自本机，远端离线时仍可主动独立运行。返回200避免原生HTTP错误遮住恢复按钮。
  response.status(200).type("html").send(`<!doctype html><html lang="${locale}" dir="ltr"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Coda Bot</title><style>body{font:16px system-ui;background:#fff;color:#303133;text-align:center;padding:8vh 24px}button{padding:12px 20px;margin:12px;border:1px solid #dcdfe6;border-radius:8px;background:#fff;color:#409eff;font:inherit}</style></head><body><h2>${title}</h2><p>${Bun.escapeHTML(message)}</p><button onclick="location.reload()">${retry}</button><button data-error="${failure}" onclick="this.disabled=true;fetch('/api/connection/disconnect',{method:'POST',headers:{'x-coda-workspace':'1','Accept-Language':'${locale}'}}).then(async r=>{if(!r.ok)throw Error();const d=await r.json();if(d.restart==='mobile')location.href='coda://restart';else if(d.restart==='reload')location.href='/'}).catch(()=>{this.disabled=false;alert(this.dataset.error)})">${disconnect}</button><script>if(new URLSearchParams(location.search).get("desktop")==="1"){if(window.top===window&&location.pathname==="/")Object.defineProperty(window,"__codaDesktopPage",{value:Object.freeze({id:crypto.randomUUID(),ready:"failed",leave:"",approved:false})});fetch("/api/desktop/ready",{method:"POST",headers:{"x-coda-desktop":"1","Content-Type":"application/json"},body:JSON.stringify({failed:true})}).catch(()=>{});}</script></body></html>`);
}
