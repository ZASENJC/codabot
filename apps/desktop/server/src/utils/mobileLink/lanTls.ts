import { X509Certificate, createPrivateKey } from "node:crypto";
import { request as httpsRequest, type RequestOptions } from "node:https";
import { dirname, resolve } from "node:path";
import type { PeerCertificate } from "node:tls";
import { chmod, lstat, mkdir, readFile, writeAtomic } from "@coda/file";
import { generate } from "selfsigned";
import conf from "@/utils/conf";
import { isLanTlsAuthorityExpected, isLanTlsNativeLinkOwned, requireLanTlsAuthority } from "./lanTlsAuthority";

const uuidPattern = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const httpsLanOriginPattern = /^https:\/\/(?:(?:\d{1,3}\.){3}\d{1,3}|[A-Za-z0-9._-]+(?:\.lan|\.local)?):\d{1,5}$/i;
const certValidityMs = 365 * 24 * 3600_000;
const certRotateWindowMs = 7 * 24 * 3600_000;
const clockSkewAllowanceMs = 10 * 60_000;
export type DeviceLanTlsCredentials = {
  deviceId: string;
  serverName: string;
  cert: string;
  key: string;
  validTo: number;
};

export type StoredLanTlsRecord = {
  version: 1;
  deviceId: string;
  cert: string;
  key: string;
  createdAt: number;
};

export function isHttpsLanAddress(value: unknown): value is string {
  if (typeof value !== "string" || value.length > 128) return false;
  if (!httpsLanOriginPattern.test(value)) return false;
  try {
    const parsed = new URL(value);
    const port = Number(parsed.port);
    return (
      parsed.protocol === "https:" &&
      !parsed.username &&
      !parsed.password &&
      parsed.pathname === "/" &&
      !parsed.search &&
      !parsed.hash &&
      Number.isInteger(port) &&
      port >= 1 &&
      port <= 65535
    );
  } catch {
    return false;
  }
}

export function filterHttpsLanAddresses(value: unknown): string[] {
  if (!Array.isArray(value)) return [];
  const result: string[] = [];
  for (const item of value) {
    if (typeof item !== "string") continue;
    const normalized = item.trim().replace(/\/$/, "");
    if (isHttpsLanAddress(normalized) && !result.includes(normalized)) {
      result.push(normalized);
      if (result.length >= 16) break;
    }
  }
  return result;
}

export function getLanServerName(deviceId: string): string {
  const trimmed = deviceId.trim().toLowerCase();
  if (!uuidPattern.test(trimmed)) {
    throw new Error("局域网接力设备标识无效");
  }
  return `${trimmed}.coda.local`;
}

function isP256Curve(namedCurve: string | undefined): boolean {
  return namedCurve === "prime256v1" || namedCurve === "P-256";
}

export function parseCertificateForDevice(
  rawCertPem: unknown,
  expectedDeviceId?: string,
  allowExpired = false,
): { certPem: string; x509: X509Certificate; validFrom: number; validTo: number } | undefined {
  if (typeof rawCertPem !== "string" || rawCertPem.length < 128 || rawCertPem.length > 8192) {
    return undefined;
  }
  const trimmed = rawCertPem.trim();
  const beginCount = (trimmed.match(/-----BEGIN CERTIFICATE-----/g) ?? []).length;
  const endCount = (trimmed.match(/-----END CERTIFICATE-----/g) ?? []).length;
  if (
    beginCount !== 1 ||
    endCount !== 1 ||
    !trimmed.startsWith("-----BEGIN CERTIFICATE-----") ||
    !trimmed.endsWith("-----END CERTIFICATE-----")
  ) {
    return undefined;
  }
  try {
    const x509 = new X509Certificate(trimmed);
    if (x509.ca) return undefined;
    const pubKey = x509.publicKey;
    if (pubKey.asymmetricKeyType !== "ec" || !isP256Curve(pubKey.asymmetricKeyDetails?.namedCurve)) {
      return undefined;
    }
    if (!x509.verify(pubKey)) {
      return undefined;
    }
    const validFrom = Date.parse(x509.validFrom);
    const validTo = Date.parse(x509.validTo);
    if (!Number.isFinite(validFrom) || !Number.isFinite(validTo) || validTo <= validFrom) {
      return undefined;
    }
    const now = Date.now();
    if (!allowExpired && (validFrom > now + clockSkewAllowanceMs || validTo <= now)) {
      return undefined;
    }
    if (expectedDeviceId !== undefined) {
      const expectedHost = getLanServerName(expectedDeviceId);
      if (x509.checkHost(expectedHost) !== expectedHost) {
        return undefined;
      }
    }
    return { certPem: x509.toString().trim(), x509, validFrom, validTo };
  } catch {
    return undefined;
  }
}

export function normalizeLanCertificatePem(rawCertPem: unknown, expectedDeviceId?: string): string | undefined {
  return parseCertificateForDevice(rawCertPem, expectedDeviceId, false)?.certPem;
}

export function isLanCertificateExpiringSoon(
  rawCertPem: unknown,
  deviceId: string,
  withinMs = certRotateWindowMs,
): boolean {
  const parsed = parseCertificateForDevice(rawCertPem, deviceId, false);
  if (!parsed) return true;
  return parsed.validTo - Date.now() <= withinMs;
}

export function validateLanKeyAndCert(
  deviceId: string,
  rawCertPem: unknown,
  rawKeyPem: unknown,
  allowExpired = false,
): { cert: string; key: string; validTo: number } {
  if (typeof rawKeyPem !== "string" || rawKeyPem.length < 128 || rawKeyPem.length > 8192) {
    throw new Error("局域网 TLS 私钥格式无效");
  }
  const parsedCert = parseCertificateForDevice(rawCertPem, deviceId, allowExpired);
  if (!parsedCert) {
    throw new Error("局域网 TLS 证书无效或与设备标识不匹配");
  }
  const privateKey = createPrivateKey(rawKeyPem);
  if (privateKey.asymmetricKeyType !== "ec" || !isP256Curve(privateKey.asymmetricKeyDetails?.namedCurve)) {
    throw new Error("局域网 TLS 私钥算法必须为 EC P-256");
  }
  if (!parsedCert.x509.checkPrivateKey(privateKey)) {
    throw new Error("局域网 TLS 证书与私钥不匹配");
  }
  const normalizedKey = privateKey.export({ type: "pkcs8", format: "pem" }).toString().trim();
  return {
    cert: parsedCert.certPem,
    key: normalizedKey,
    validTo: parsedCert.validTo,
  };
}

export async function generateDeviceLanTls(deviceId: string, validityMs = certValidityMs): Promise<DeviceLanTlsCredentials> {
  const normalizedDeviceId = deviceId.trim().toLowerCase();
  const serverName = getLanServerName(normalizedDeviceId);
  const now = Date.now();
  const generated = await generate(
    [
      { name: "commonName", value: serverName },
      { name: "organizationName", value: "Coda Bot" },
    ],
    {
      keyType: "ec",
      curve: "P-256",
      algorithm: "sha256",
      notBeforeDate: new Date(now - 5 * 60_000),
      notAfterDate: new Date(now + validityMs),
      extensions: [
        { name: "basicConstraints", cA: false, critical: true },
        { name: "keyUsage", digitalSignature: true, keyAgreement: true, critical: true },
        { name: "extKeyUsage", serverAuth: true },
        { name: "subjectAltName", altNames: [{ type: 2, value: serverName }] },
      ],
    },
  );
  const verified = validateLanKeyAndCert(normalizedDeviceId, generated.cert, generated.private, false);
  return {
    deviceId: normalizedDeviceId,
    serverName,
    cert: verified.cert,
    key: verified.key,
    validTo: verified.validTo,
  };
}

let tlsQueue: Promise<unknown> = Promise.resolve();
let cachedCredentials: (DeviceLanTlsCredentials & { filePath: string }) | undefined;
function lanTlsFilePath(): string {
  return resolve(dirname(conf.path), "lanTls.json");
}

export function ensureDeviceLanTls(deviceId: string, forceRotate = false): Promise<DeviceLanTlsCredentials> {
  const normalizedDeviceId = deviceId.trim().toLowerCase();
  const serverName = getLanServerName(normalizedDeviceId);
  const task = async (): Promise<DeviceLanTlsCredentials> => {
    if (isLanTlsNativeLinkOwned()) {
      throw Object.assign(new Error("桌面局域网 TLS 已由原生宿主接管，禁止经 Bun 回退本地私钥文件"), { status: 503 });
    }
    if (isLanTlsAuthorityExpected()) {
      const publicCert = await requireLanTlsAuthority().ensureCertificate({
        profile: "relay",
        deviceId: normalizedDeviceId,
        forceRotate,
      });
      return {
        deviceId: publicCert.deviceId,
        serverName: publicCert.serverName,
        cert: publicCert.cert,
        key: "",
        validTo: publicCert.notAfter,
      };
    }

    const filePath = lanTlsFilePath();
    if (
      !forceRotate &&
      cachedCredentials &&
      cachedCredentials.filePath === filePath &&
      cachedCredentials.deviceId === normalizedDeviceId &&
      !isLanCertificateExpiringSoon(cachedCredentials.cert, normalizedDeviceId)
    ) {
      return cachedCredentials;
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

    if (existingInfo) {
      if (!existingInfo.isFile() || existingInfo.isSymbolicLink()) {
        throw new Error("局域网 TLS 凭据文件必须为普通文件，拒绝覆盖");
      }
      if ((existingInfo.mode & 0o777) !== 0o600) {
        await chmod(filePath, 0o600);
      }
      let rawRecord: unknown;
      try {
        rawRecord = JSON.parse(await readFile(filePath, "utf8"));
      } catch (cause) {
        throw new Error("局域网 TLS 凭据文件已损坏，拒绝覆盖未知凭据", { cause });
      }
      if (
        !rawRecord ||
        typeof rawRecord !== "object" ||
        (rawRecord as Partial<StoredLanTlsRecord>).version !== 1 ||
        typeof (rawRecord as Partial<StoredLanTlsRecord>).deviceId !== "string" ||
        typeof (rawRecord as Partial<StoredLanTlsRecord>).cert !== "string" ||
        typeof (rawRecord as Partial<StoredLanTlsRecord>).key !== "string"
      ) {
        throw new Error("局域网 TLS 凭据结构无效，拒绝覆盖未知凭据");
      }
      const record = rawRecord as StoredLanTlsRecord;
      const storedDeviceId = record.deviceId.trim().toLowerCase();
      if (!uuidPattern.test(storedDeviceId)) {
        throw new Error("局域网 TLS 凭据设备标识无效，拒绝覆盖未知凭据");
      }
      // 先验证既有文件确系合法的设备 P-256 证书与匹配私钥（允许过期以便按需轮换）；若损坏则直接报错，绝不静默覆盖。
      const validatedExisting = validateLanKeyAndCert(storedDeviceId, record.cert, record.key, true);
      if (
        !forceRotate &&
        storedDeviceId === normalizedDeviceId &&
        !isLanCertificateExpiringSoon(validatedExisting.cert, normalizedDeviceId)
      ) {
        cachedCredentials = {
          filePath,
          deviceId: normalizedDeviceId,
          serverName,
          cert: validatedExisting.cert,
          key: validatedExisting.key,
          validTo: validatedExisting.validTo,
        };
        return cachedCredentials;
      }
    }

    const fresh = await generateDeviceLanTls(normalizedDeviceId);
    const toSave: StoredLanTlsRecord = {
      version: 1,
      deviceId: fresh.deviceId,
      cert: fresh.cert,
      key: fresh.key,
      createdAt: Date.now(),
    };
    await writeAtomic(filePath, JSON.stringify(toSave), { mode: 0o600, exclusive: existingInfo === null });
    cachedCredentials = { ...fresh, filePath };
    return fresh;
  };

  const next = tlsQueue.then(task, task);
  tlsQueue = next.then(
    () => {},
    () => {},
  );
  return next;
}

export function createLanTlsRequestOptions(input: {
  url: string | URL;
  deviceId: string;
  certificatePem: string;
  method?: string;
  headers?: RequestOptions["headers"];
}): RequestOptions {
  const normalizedDeviceId = input.deviceId.trim().toLowerCase();
  const expectedServerName = getLanServerName(normalizedDeviceId);
  const parsedCert = parseCertificateForDevice(input.certificatePem, normalizedDeviceId, false);
  if (!parsedCert) {
    throw new Error("局域网设备 TLS 证书无效或已过期");
  }
  const target = typeof input.url === "string" ? new URL(input.url) : input.url;
  if (target.protocol !== "https:" || target.username || target.password) {
    throw new Error("局域网直连仅允许 HTTPS 协议");
  }
  const port = Number(target.port) || 443;
  if (!Number.isInteger(port) || port < 1 || port > 65535) {
    throw new Error("局域网直连端口无效");
  }
  const expectedFingerprint = parsedCert.x509.fingerprint256;
  return {
    protocol: "https:",
    hostname: target.hostname,
    port,
    path: `${target.pathname}${target.search}`,
    method: input.method ?? "GET",
    headers: input.headers,
    ca: [parsedCert.certPem],
    servername: expectedServerName,
    rejectUnauthorized: true,
    agent: false,
    checkServerIdentity: (host: string, cert: PeerCertificate) => {
      if (host !== expectedServerName || !cert?.raw) {
        return new Error("局域网设备 TLS 主机身份不匹配");
      }
      try {
        const peerX509 = new X509Certificate(cert.raw);
        if (
          peerX509.fingerprint256 !== expectedFingerprint ||
          peerX509.checkHost(expectedServerName) !== expectedServerName
        ) {
          return new Error("局域网设备 TLS 证书绑定校验失败");
        }
        return undefined;
      } catch (cause) {
        return cause instanceof Error ? cause : new Error("局域网设备 TLS 证书解析失败");
      }
    },
  };
}

export function requestLanJson<T>(input: {
  url: string;
  deviceId: string;
  certificatePem: string;
  headers?: Record<string, string>;
  timeoutMs?: number;
  signal?: AbortSignal;
}): Promise<T> {
  return new Promise<T>((resolvePromise, rejectPromise) => {
    let options: RequestOptions;
    try {
      options = createLanTlsRequestOptions({
        url: input.url,
        deviceId: input.deviceId,
        certificatePem: input.certificatePem,
        method: "GET",
        headers: input.headers,
      });
    } catch (err) {
      rejectPromise(err);
      return;
    }

    const timeoutMs = input.timeoutMs ?? 1200;
    let settled = false;
    const finishError = (err: unknown) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      input.signal?.removeEventListener("abort", onAbort);
      req.destroy();
      rejectPromise(err instanceof Error ? err : new Error("局域网探测请求失败"));
    };

    const req = httpsRequest(options, res => {
      const statusCode = res.statusCode ?? 502;
      if (statusCode < 200 || statusCode >= 300) {
        res.resume();
        finishError(new Error(`局域网探测返回状态 ${statusCode}`));
        return;
      }
      const chunks: Buffer[] = [];
      let total = 0;
      res.on("data", (chunk: Buffer | string) => {
        const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk);
        total += buf.length;
        if (total > 64 * 1024) {
          finishError(new Error("局域网探测响应过大"));
          return;
        }
        chunks.push(buf);
      });
      res.on("end", () => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        input.signal?.removeEventListener("abort", onAbort);
        try {
          const parsed = JSON.parse(Buffer.concat(chunks, total).toString("utf8")) as T;
          resolvePromise(parsed);
        } catch (err) {
          rejectPromise(err);
        }
      });
      res.on("error", finishError);
    });

    const onAbort = () => finishError(input.signal?.reason ?? new Error("局域网探测已取消"));
    const timer = setTimeout(() => finishError(new Error("局域网探测超时")), timeoutMs);
    timer.unref();
    req.on("error", finishError);
    if (input.signal?.aborted) {
      onAbort();
      return;
    }
    input.signal?.addEventListener("abort", onAbort, { once: true });
    req.end();
  });
}
