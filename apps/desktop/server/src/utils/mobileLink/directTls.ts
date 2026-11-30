import { X509Certificate, createHmac, scrypt, timingSafeEqual } from "node:crypto";
import { request as httpsRequest, type RequestOptions } from "node:https";
import { isIP } from "node:net";
import { dirname, resolve } from "node:path";
import { connect as tlsConnect, type TLSSocket } from "node:tls";
import { chmod, lstat, mkdir, readFile, writeAtomic } from "@coda/file";
import conf from "@/utils/conf";
import {
  createLanTlsRequestOptions,
  generateDeviceLanTls,
  isLanCertificateExpiringSoon,
  parseCertificateForDevice,
  validateLanKeyAndCert,
  type DeviceLanTlsCredentials,
  type StoredLanTlsRecord,
} from "./lanTls";
import { isLanTlsAuthorityExpected, isLanTlsNativeLinkOwned, requireLanTlsAuthority } from "./lanTlsAuthority";

const uuidPattern = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const fingerprintHexPattern = /^[0-9a-f]{64}$/i;
const fingerprintColonPattern = /^(?:[0-9a-f]{2}:){31}[0-9a-f]{2}$/i;
const directCertValidityMs = 10 * 365 * 24 * 3600_000;
const directCertRotateWindowMs = 24 * 3600_000;
const manualScryptParams = {
  N: 65536,
  r: 8,
  p: 1,
  maxmem: 128 * 1024 * 1024,
} as const;

export type DirectLinkTlsCredentials = DeviceLanTlsCredentials & {
  fingerprint256: string;
  shortFingerprint: string;
};

export function normalizeCertificateFingerprint(value: unknown): string | undefined {
  if (typeof value !== "string") return undefined;
  const trimmed = value.trim();
  if (fingerprintHexPattern.test(trimmed)) return trimmed.toLowerCase();
  if (fingerprintColonPattern.test(trimmed)) return trimmed.replaceAll(":", "").toLowerCase();
  return undefined;
}

export function formatShortFingerprint(value: unknown): string {
  const normalized = normalizeCertificateFingerprint(value);
  if (!normalized) return "";
  const upper = normalized.slice(0, 16).toUpperCase();
  return `${upper.slice(0, 4)}-${upper.slice(4, 8)}-${upper.slice(8, 12)}-${upper.slice(12, 16)}`;
}

function extractDirectServerName(x509: X509Certificate): string | undefined {
  const san = x509.subjectAltName ?? "";
  for (const part of san.split(",")) {
    const trimmed = part.trim();
    if (trimmed.startsWith("DNS:")) {
      const candidate = trimmed.slice(4).trim().toLowerCase();
      if (/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\.coda\.local$/.test(candidate)) {
        return candidate;
      }
    }
  }
  const subjectMatch = /CN=([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\.coda\.local)/i.exec(x509.subject);
  return subjectMatch ? subjectMatch[1]!.toLowerCase() : undefined;
}

export function parseDirectCertificate(
  rawCertPem: unknown,
  expectedFingerprint?: string,
  allowExpired = false,
): {
  certPem: string;
  x509: X509Certificate;
  serverName: string;
  fingerprint256: string;
  shortFingerprint: string;
  validFrom: number;
  validTo: number;
} | undefined {
  const parsed = parseCertificateForDevice(rawCertPem, undefined, allowExpired);
  if (!parsed) return undefined;
  const serverName = extractDirectServerName(parsed.x509);
  if (!serverName || parsed.x509.checkHost(serverName) !== serverName) {
    return undefined;
  }
  const fingerprint256 = normalizeCertificateFingerprint(parsed.x509.fingerprint256);
  if (!fingerprint256) return undefined;
  if (expectedFingerprint !== undefined) {
    const expected = normalizeCertificateFingerprint(expectedFingerprint);
    if (!expected || fingerprint256 !== expected) return undefined;
  }
  return {
    certPem: parsed.certPem,
    x509: parsed.x509,
    serverName,
    fingerprint256,
    shortFingerprint: formatShortFingerprint(fingerprint256),
    validFrom: parsed.validFrom,
    validTo: parsed.validTo,
  };
}

export function normalizeDirectCertificatePem(rawCertPem: unknown, expectedFingerprint?: string): string | undefined {
  return parseDirectCertificate(rawCertPem, expectedFingerprint, false)?.certPem;
}

let directTlsQueue: Promise<unknown> = Promise.resolve();
let cachedDirectCredentials: (DirectLinkTlsCredentials & { filePath: string }) | undefined;

function mobileLinkTlsFilePath(): string {
  return resolve(dirname(conf.path), "mobileLinkTls.json");
}

export function ensureMobileLinkTls(forceRotate = false): Promise<DirectLinkTlsCredentials> {
  const task = async (): Promise<DirectLinkTlsCredentials> => {
    if (isLanTlsNativeLinkOwned()) {
      throw Object.assign(new Error("桌面设备互联 TLS 已由原生宿主接管，禁止经 Bun 回退本地私钥文件"), { status: 503 });
    }
    if (isLanTlsAuthorityExpected()) {
      const publicCert = await requireLanTlsAuthority().ensureCertificate({
        profile: "direct",
        forceRotate,
      });
      return {
        deviceId: publicCert.deviceId,
        serverName: publicCert.serverName,
        cert: publicCert.cert,
        key: "",
        fingerprint256: publicCert.fingerprint,
        shortFingerprint: publicCert.shortFingerprint,
        validTo: publicCert.notAfter,
      };
    }

    const filePath = mobileLinkTlsFilePath();
    if (
      !forceRotate &&
      cachedDirectCredentials &&
      cachedDirectCredentials.filePath === filePath &&
      !isLanCertificateExpiringSoon(
        cachedDirectCredentials.cert,
        cachedDirectCredentials.deviceId,
        directCertRotateWindowMs,
      )
    ) {
      return cachedDirectCredentials;
    }

    const dirPath = dirname(filePath);
    await mkdir(dirPath, { recursive: true, mode: 0o700 });
    const dirStat = await lstat(dirPath);
    if (dirStat.isSymbolicLink() || !dirStat.isDirectory()) {
      throw new Error("数据目录无效，不能为符号链接");
    }

    const existingInfo = await lstat(filePath).catch((err: NodeJS.ErrnoException) => {
      if (err.code === "ENOENT") return null;
      throw err;
    });

    let preferredDeviceId: string = crypto.randomUUID();
    if (existingInfo) {
      if (!existingInfo.isFile() || existingInfo.isSymbolicLink()) {
        throw new Error("设备互联 TLS 凭据文件必须为普通文件，拒绝覆盖");
      }
      if ((existingInfo.mode & 0o777) !== 0o600) {
        await chmod(filePath, 0o600);
      }
      let rawRecord: unknown;
      try {
        rawRecord = JSON.parse(await readFile(filePath, "utf8"));
      } catch (cause) {
        throw new Error("设备互联 TLS 凭据文件已损坏，拒绝覆盖未知凭据", { cause });
      }
      if (
        !rawRecord ||
        typeof rawRecord !== "object" ||
        (rawRecord as Partial<StoredLanTlsRecord>).version !== 1 ||
        typeof (rawRecord as Partial<StoredLanTlsRecord>).deviceId !== "string" ||
        typeof (rawRecord as Partial<StoredLanTlsRecord>).cert !== "string" ||
        typeof (rawRecord as Partial<StoredLanTlsRecord>).key !== "string"
      ) {
        throw new Error("设备互联 TLS 凭据结构无效，拒绝覆盖未知凭据");
      }
      const record = rawRecord as StoredLanTlsRecord;
      const storedDeviceId = record.deviceId.trim().toLowerCase();
      if (!uuidPattern.test(storedDeviceId)) {
        throw new Error("设备互联 TLS 凭据设备标识无效，拒绝覆盖未知凭据");
      }
      preferredDeviceId = storedDeviceId;
      const validatedExisting = validateLanKeyAndCert(storedDeviceId, record.cert, record.key, true);
      const parsedDirect = parseDirectCertificate(validatedExisting.cert, undefined, true);
      if (
        parsedDirect &&
        !forceRotate &&
        !isLanCertificateExpiringSoon(validatedExisting.cert, storedDeviceId, directCertRotateWindowMs)
      ) {
        cachedDirectCredentials = {
          filePath,
          deviceId: storedDeviceId,
          serverName: parsedDirect.serverName,
          cert: validatedExisting.cert,
          key: validatedExisting.key,
          fingerprint256: parsedDirect.fingerprint256,
          shortFingerprint: parsedDirect.shortFingerprint,
          validTo: validatedExisting.validTo,
        };
        return cachedDirectCredentials;
      }
    }

    const fresh = await generateDeviceLanTls(preferredDeviceId, directCertValidityMs);
    const parsedFresh = parseDirectCertificate(fresh.cert, undefined, false);
    if (!parsedFresh) {
      throw new Error("生成的设备互联 TLS 证书校验失败");
    }
    const toSave: StoredLanTlsRecord = {
      version: 1,
      deviceId: fresh.deviceId,
      cert: fresh.cert,
      key: fresh.key,
      createdAt: Date.now(),
    };
    await writeAtomic(filePath, JSON.stringify(toSave), { mode: 0o600, exclusive: existingInfo === null });
    cachedDirectCredentials = {
      filePath,
      deviceId: fresh.deviceId,
      serverName: fresh.serverName,
      cert: fresh.cert,
      key: fresh.key,
      fingerprint256: parsedFresh.fingerprint256,
      shortFingerprint: parsedFresh.shortFingerprint,
      validTo: fresh.validTo,
    };
    return cachedDirectCredentials;
  };

  const next = directTlsQueue.then(task, task);
  directTlsQueue = next.then(
    () => {},
    () => {},
  );
  return next;
}

export function certificatePairingBinding(rawFingerprint: unknown): string | undefined {
  const fingerprint = normalizeCertificateFingerprint(rawFingerprint);
  return fingerprint ? `fp:${fingerprint}` : undefined;
}

export function hostnamePairingBinding(value: unknown): string | undefined {
  if (typeof value !== "string") return undefined;
  const hostname = value.trim().toLowerCase();
  return isPublicHttpsHostname(hostname) ? `host:${hostname}` : undefined;
}

const pairingBindingPattern = /^(?:fp:[0-9a-f]{64}|host:[a-z0-9.-]{3,253})$/;

export async function deriveManualPairingProofs(
  manualCode: string,
  channelBinding: string,
  clientNonce: string,
): Promise<{ clientProof: string; serverProof: string }> {
  const binding = typeof channelBinding === "string" ? channelBinding.trim() : "";
  if (!/^\d{12}$/.test(manualCode) || !pairingBindingPattern.test(binding) || !/^[A-Za-z0-9_-]{16,128}$/.test(clientNonce)) {
    throw new Error("配对通道绑定参数无效");
  }
  const salt = Buffer.from(`coda-mobile-link-v2:${binding}:${clientNonce}`, "utf8");
  const derived = await new Promise<Buffer>((resolvePromise, rejectPromise) => {
    scrypt(manualCode, salt, 64, manualScryptParams, (err, key) => {
      if (err) rejectPromise(err);
      else resolvePromise(key as Buffer);
    });
  });
  const clientProof = createHmac("sha256", derived.subarray(0, 32))
    .update(`client:${binding}:${clientNonce}`)
    .digest("base64url");
  const serverProof = createHmac("sha256", derived.subarray(32, 64))
    .update(`server:${binding}:${clientNonce}`)
    .digest("base64url");
  return { clientProof, serverProof };
}

export function verifyPairingProof(actual: unknown, expected: string): boolean {
  if (typeof actual !== "string" || !actual || !expected) return false;
  const actualBuf = Buffer.from(actual, "utf8");
  const expectedBuf = Buffer.from(expected, "utf8");
  return actualBuf.length === expectedBuf.length && timingSafeEqual(actualBuf, expectedBuf);
}

export function isPublicHttpsHostname(hostname: string): boolean {
  const lower = hostname.trim().toLowerCase();
  if (!lower || isIP(lower) !== 0 || lower.startsWith("[") || lower === "localhost") return false;
  if (lower.endsWith(".local") || lower.endsWith(".lan")) return false;
  return lower.includes(".");
}

export function inspectDirectTlsEndpoint(
  url: string | URL,
  options: { expectedFingerprint?: string; timeoutMs?: number } = {},
): Promise<
  | { mode: "pinned"; certificatePem: string; fingerprint256: string; shortFingerprint: string }
  | { mode: "ca"; fingerprint256: string; shortFingerprint: string }
> {
  return new Promise((resolvePromise, rejectPromise) => {
    let target: URL;
    try {
      target = typeof url === "string" ? new URL(url) : url;
    } catch {
      rejectPromise(new Error("连接地址无效"));
      return;
    }
    if (target.protocol !== "https:" || target.username || target.password) {
      rejectPromise(new Error("设备互联仅允许 HTTPS 加密连接"));
      return;
    }
    const port = Number(target.port) || 443;
    if (!Number.isInteger(port) || port < 1 || port > 65535) {
      rejectPromise(new Error("连接端口无效"));
      return;
    }
    const expectedFp =
      options.expectedFingerprint !== undefined
        ? normalizeCertificateFingerprint(options.expectedFingerprint)
        : undefined;
    if (options.expectedFingerprint !== undefined && !expectedFp) {
      rejectPromise(new Error("二维码中的证书指纹无效"));
      return;
    }

    const timeoutMs = options.timeoutMs ?? 5000;
    let settled = false;
    const finishError = (err: unknown) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      socket.destroy();
      rejectPromise(err instanceof Error ? err : new Error("无法建立安全的 TLS 连接"));
    };

    const socket = tlsConnect(
      {
        host: target.hostname,
        port,
        ...(isIP(target.hostname) === 0 ? { servername: target.hostname } : {}),
        rejectUnauthorized: false,
        minVersion: "TLSv1.2",
      },
      () => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        try {
          const peer = socket.getPeerCertificate(true);
          if (!peer?.raw) {
            socket.destroy();
            rejectPromise(new Error("服务器未提供有效的 TLS 证书"));
            return;
          }
          const peerX509 = new X509Certificate(peer.raw);
          const peerFp = normalizeCertificateFingerprint(peerX509.fingerprint256);
          if (!peerFp) {
            socket.destroy();
            rejectPromise(new Error("无法读取服务器 TLS 证书指纹"));
            return;
          }
          const shortFingerprint = formatShortFingerprint(peerFp);
          const directCert = parseDirectCertificate(peerX509.toString(), expectedFp, false);
          if (expectedFp) {
            if (peerFp === expectedFp && directCert) {
              socket.destroy();
              resolvePromise({
                mode: "pinned",
                certificatePem: directCert.certPem,
                fingerprint256: peerFp,
                shortFingerprint,
              });
              return;
            }
            if (
              isPublicHttpsHostname(target.hostname) &&
              socket.authorized &&
              peerX509.checkHost(target.hostname) === target.hostname
            ) {
              socket.destroy();
              resolvePromise({
                mode: "ca",
                fingerprint256: peerFp,
                shortFingerprint,
              });
              return;
            }
            socket.destroy();
            rejectPromise(new Error("服务器 TLS 证书指纹与二维码不匹配，已阻止连接"));
            return;
          }

          if (directCert) {
            socket.destroy();
            resolvePromise({
              mode: "pinned",
              certificatePem: directCert.certPem,
              fingerprint256: peerFp,
              shortFingerprint,
            });
            return;
          }
          if (
            isPublicHttpsHostname(target.hostname) &&
            socket.authorized &&
            peerX509.checkHost(target.hostname) === target.hostname
          ) {
            socket.destroy();
            resolvePromise({
              mode: "ca",
              fingerprint256: peerFp,
              shortFingerprint,
            });
            return;
          }
          socket.destroy();
          rejectPromise(new Error("服务器 TLS 证书不受信任，请检查连接地址或重新生成配对码"));
        } catch (err) {
          socket.destroy();
          rejectPromise(err instanceof Error ? err : new Error("服务器 TLS 证书校验失败"));
        }
      },
    );

    const timer = setTimeout(() => finishError(new Error("连接服务器超时")), timeoutMs);
    timer.unref();
    socket.on("error", finishError);
  });
}

export function createDirectTlsRequestOptions(input: {
  url: string | URL;
  certificatePem?: string;
  expectedFingerprint?: string;
  method?: string;
  headers?: RequestOptions["headers"];
}): RequestOptions {
  const target = typeof input.url === "string" ? new URL(input.url) : input.url;
  if (target.username || target.password) {
    throw new Error("设备互联地址不能包含凭据");
  }
  if (target.protocol === "http:") {
    throw new Error("旧版未加密连接已停用，请重新扫码或输入配对码连接");
  }
  if (target.protocol !== "https:") {
    throw new Error("设备互联仅允许 HTTPS 协议");
  }
  const port = Number(target.port) || 443;
  if (!Number.isInteger(port) || port < 1 || port > 65535) {
    throw new Error("设备互联端口无效");
  }

  if (input.certificatePem) {
    const parsedCert = parseDirectCertificate(input.certificatePem, input.expectedFingerprint, false);
    if (!parsedCert) {
      throw new Error("设备互联固定 TLS 证书无效或已过期，请重新配对");
    }
    return createLanTlsRequestOptions({
      url: target,
      deviceId: parsedCert.serverName.slice(0, -".coda.local".length),
      certificatePem: parsedCert.certPem,
      method: input.method,
      headers: input.headers,
    });
  }

  if (!isPublicHttpsHostname(target.hostname)) {
    throw new Error("内网设备连接缺少固定 TLS 证书，请重新扫码或输入配对码配对");
  }
  return {
    protocol: "https:",
    hostname: target.hostname,
    port,
    path: `${target.pathname}${target.search}`,
    method: input.method ?? "GET",
    headers: input.headers,
    servername: target.hostname,
    rejectUnauthorized: true,
    agent: false,
  };
}

export function requestDirectJson<T>(input: {
  url: string;
  certificatePem?: string;
  expectedFingerprint?: string;
  method?: "GET" | "POST";
  headers?: Record<string, string>;
  body?: string;
  timeoutMs?: number;
  signal?: AbortSignal;
}): Promise<{ statusCode: number; ok: boolean; data: T | null }> {
  return new Promise((resolvePromise, rejectPromise) => {
    const bodyBuffer = input.body !== undefined ? Buffer.from(input.body, "utf8") : undefined;
    let options: RequestOptions;
    try {
      options = createDirectTlsRequestOptions({
        url: input.url,
        certificatePem: input.certificatePem,
        expectedFingerprint: input.expectedFingerprint,
        method: input.method ?? "GET",
        headers: {
          ...input.headers,
          ...(bodyBuffer ? { "Content-Length": String(bodyBuffer.length) } : {}),
        },
      });
    } catch (err) {
      rejectPromise(err);
      return;
    }

    const timeoutMs = input.timeoutMs ?? 8000;
    let settled = false;
    let payloadFlushed = false;
    const finishError = (err: unknown) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      input.signal?.removeEventListener("abort", onAbort);
      req.destroy();
      rejectPromise(err instanceof Error ? err : new Error("设备互联请求失败"));
    };

    const req = httpsRequest(options, res => {
      const statusCode = res.statusCode ?? 502;
      const chunks: Buffer[] = [];
      let total = 0;
      res.on("data", (chunk: Buffer | string) => {
        const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk);
        total += buf.length;
        if (total > 128 * 1024) {
          finishError(new Error("设备互联响应过大"));
          return;
        }
        chunks.push(buf);
      });
      res.on("end", () => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        input.signal?.removeEventListener("abort", onAbort);
        const rawText = Buffer.concat(chunks, total).toString("utf8");
        let parsed: T | null = null;
        try {
          parsed = rawText ? (JSON.parse(rawText) as T) : null;
        } catch {
          parsed = null;
        }
        resolvePromise({ statusCode, ok: statusCode >= 200 && statusCode < 300, data: parsed });
      });
      res.on("error", finishError);
    });

    const flushPayload = () => {
      if (payloadFlushed) return;
      payloadFlushed = true;
      if (bodyBuffer && bodyBuffer.length > 0) req.end(bodyBuffer);
      else req.end();
    };

    req.once("socket", socket => {
      const tlsSocket = socket as TLSSocket;
      const onSecureReady = () => {
        if (tlsSocket.encrypted !== true || !tlsSocket.authorized) {
          finishError(new Error("服务器 TLS 证书校验未通过"));
          return;
        }
        flushPayload();
      };
      if (tlsSocket.encrypted !== true) {
        finishError(new Error("设备互联必须使用 TLS 加密连接"));
        return;
      }
      if (tlsSocket.authorized) onSecureReady();
      else tlsSocket.once("secureConnect", onSecureReady);
    });

    const onAbort = () => finishError(input.signal?.reason ?? new Error("设备互联请求已取消"));
    const timer = setTimeout(() => finishError(new Error("连接服务器超时")), timeoutMs);
    timer.unref();
    req.on("error", finishError);
    if (input.signal?.aborted) {
      onAbort();
      return;
    }
    input.signal?.addEventListener("abort", onAbort, { once: true });
  });
}
