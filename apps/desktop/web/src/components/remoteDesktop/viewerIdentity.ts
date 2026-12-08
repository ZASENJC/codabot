import { isCloudRelay, isDesktop, isMobile } from "@/lib/platform";

const identityDbName = "codaRemoteDesktop";
const identityStoreName = "identity";
const viewerCertKey = "viewerCert";
const pinnedHostsStorageKey = "coda.remoteDesktop.pinnedHosts.v1";
const certRenewThresholdMs = 24 * 60 * 60 * 1000;

export type ViewerIdentityResult = {
  certificate: RTCCertificate;
  fingerprint: string;
  persisted: boolean;
  persistenceNote: string | null;
};

export type PinnedHostRecord = {
  hostFingerprint: string;
  hostName: string;
  pinnedAt: number;
};

let memoryCertificate: RTCCertificate | null = null;
let loadingIdentityPromise: Promise<ViewerIdentityResult> | null = null;

/**
 * 将 SHA-256 证书指纹规范化为 `"sha-256 AA:BB:..."` 格式，与宿主机 Rust 实现严格一致。
 */
export function normalizeFingerprint(raw: string | null | undefined): string {
  if (!raw) return "";
  const trimmed = raw.trim();
  if (!trimmed) return "";
  const withoutPrefix = trimmed.replace(/^sha-256\s+/i, "").trim();
  let bytes: string[];
  if (withoutPrefix.includes(":")) {
    bytes = withoutPrefix
      .split(":")
      .map(part => part.trim().toUpperCase())
      .filter(Boolean);
  } else if (/^[0-9a-fA-F]{64}$/.test(withoutPrefix)) {
    bytes = withoutPrefix.toUpperCase().match(/../g) ?? [];
  } else {
    return "";
  }
  if (bytes.length !== 32 || !bytes.every(pair => /^[0-9A-F]{2}$/.test(pair))) {
    return "";
  }
  return `sha-256 ${bytes.join(":")}`;
}

export function extractCertificateFingerprint(cert: RTCCertificate): string {
  try {
    const list = cert.getFingerprints?.() ?? [];
    for (const item of list) {
      if (item.algorithm?.toLowerCase() === "sha-256" && item.value) {
        const normalized = normalizeFingerprint(item.value);
        if (normalized) return normalized;
      }
    }
  } catch {
    // 部分旧环境不支持 getFingerprints，将回退至 SDP 提取。
  }
  return "";
}

/**
 * 从 SDP 提取 `a=fingerprint:sha-256 ...`。
 * 若 SDP 内出现非 sha-256 算法、格式非法或多条不一致的指纹行，返回空字符串以阻止继续建连。
 */
export function extractSdpFingerprint(sdp: string | null | undefined): string {
  if (!sdp || sdp.includes("\0")) return "";
  const lines = sdp.split(/\r?\n/);
  let found = "";
  for (const rawLine of lines) {
    const line = rawLine.trim();
    if (!/^a=fingerprint:/i.test(line)) continue;
    const match = /^a=fingerprint:sha-256\s+([0-9a-fA-F:]+)$/i.exec(line);
    if (!match) return "";
    const normalized = normalizeFingerprint(match[1]);
    if (!normalized) return "";
    if (found && found !== normalized) return "";
    found = normalized;
  }
  return found;
}

/**
 * 两端 DTLS 证书指纹共同派生 6 位核对短码（`"XXX-XXX"`），与后端 Rust 实现字节级一致。
 */
export async function deriveShortCode(hostFingerprint: string, viewerFingerprint: string): Promise<string> {
  const hostNorm = normalizeFingerprint(hostFingerprint);
  const viewerNorm = normalizeFingerprint(viewerFingerprint);
  if (!hostNorm || !viewerNorm) {
    throw new Error("证书指纹格式无效，无法计算核对短码");
  }
  if (!globalThis.crypto?.subtle) {
    throw new Error("当前页面上下文不支持 WebCrypto，请通过 HTTPS 或本机地址访问");
  }
  const input = new TextEncoder().encode(`coda-rd-v1|host:${hostNorm}|viewer:${viewerNorm}`);
  const digest = await crypto.subtle.digest("SHA-256", input);
  const value = new DataView(digest).getUint32(0, false) % 1_000_000;
  const digits = String(value).padStart(6, "0");
  return `${digits.slice(0, 3)}-${digits.slice(3, 6)}`;
}

function isCertificateValid(cert: RTCCertificate | null | undefined): cert is RTCCertificate {
  if (!cert) return false;
  if (typeof cert.expires === "number" && Number.isFinite(cert.expires)) {
    return cert.expires - Date.now() >= certRenewThresholdMs;
  }
  return true;
}

function openIdentityDb(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    if (typeof indexedDB === "undefined") {
      reject(new Error("indexedDB unavailable"));
      return;
    }
    const request = indexedDB.open(identityDbName, 1);
    request.onupgradeneeded = () => {
      const db = request.result;
      if (!db.objectStoreNames.contains(identityStoreName)) {
        db.createObjectStore(identityStoreName);
      }
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error ?? new Error("无法打开证书存储"));
  });
}

async function readStoredCertificate(): Promise<RTCCertificate | null> {
  const db = await openIdentityDb();
  try {
    return await new Promise<RTCCertificate | null>((resolve, reject) => {
      const tx = db.transaction(identityStoreName, "readonly");
      const req = tx.objectStore(identityStoreName).get(viewerCertKey);
      req.onsuccess = () => resolve((req.result as RTCCertificate | undefined) ?? null);
      req.onerror = () => reject(req.error ?? new Error("读取证书失败"));
    });
  } finally {
    db.close();
  }
}

async function writeStoredCertificate(cert: RTCCertificate): Promise<void> {
  const db = await openIdentityDb();
  try {
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(identityStoreName, "readwrite");
      tx.objectStore(identityStoreName).put(cert, viewerCertKey);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error ?? new Error("保存证书失败"));
      tx.onabort = () => reject(tx.error ?? new Error("保存证书已中止"));
    });
  } finally {
    db.close();
  }
}

async function generateViewerCertificate(): Promise<RTCCertificate> {
  if (typeof RTCPeerConnection === "undefined" || typeof RTCPeerConnection.generateCertificate !== "function") {
    throw new Error("当前浏览器环境不支持 WebRTC 持久证书");
  }
  const keygenAlgorithm: EcKeyGenParams = {
    name: "ECDSA",
    namedCurve: "P-256",
  };
  return RTCPeerConnection.generateCertificate(keygenAlgorithm);
}

async function loadOrCreateViewerIdentity(): Promise<ViewerIdentityResult> {
  let persisted = true;
  let persistenceNote: string | null = null;
  let cert: RTCCertificate | null = null;

  try {
    const stored = await readStoredCertificate();
    if (isCertificateValid(stored)) {
      cert = stored;
    }
  } catch {
    persisted = false;
    persistenceNote = "当前浏览器环境无法读取持久存储（可能处于隐私模式或存储受限），刷新页面后需重新确认设备身份。";
  }

  if (!cert && isCertificateValid(memoryCertificate)) {
    cert = memoryCertificate;
  }

  if (!cert) {
    cert = await generateViewerCertificate();
    if (persisted) {
      try {
        await writeStoredCertificate(cert);
      } catch {
        persisted = false;
        persistenceNote = "当前浏览器环境无法持久保存查看端证书，本次会话有效，刷新页面后将视为新设备。";
      }
    }
  }

  memoryCertificate = cert;
  const fingerprint = extractCertificateFingerprint(cert);
  return {
    certificate: cert,
    fingerprint,
    persisted,
    persistenceNote,
  };
}

export function getOrCreateViewerIdentity(): Promise<ViewerIdentityResult> {
  if (!loadingIdentityPromise) {
    loadingIdentityPromise = loadOrCreateViewerIdentity().catch(error => {
      loadingIdentityPromise = null;
      throw error;
    });
  }
  return loadingIdentityPromise.then(result => {
    if (!isCertificateValid(result.certificate)) {
      loadingIdentityPromise = null;
      return getOrCreateViewerIdentity();
    }
    return result;
  });
}

function readPinnedHostsMap(): Record<string, PinnedHostRecord> {
  try {
    const raw = localStorage.getItem(pinnedHostsStorageKey);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as unknown;
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    return parsed as Record<string, PinnedHostRecord>;
  } catch {
    return {};
  }
}

function writePinnedHostsMap(map: Record<string, PinnedHostRecord>): void {
  try {
    localStorage.setItem(pinnedHostsStorageKey, JSON.stringify(map));
  } catch {
    // 隐私模式或存储禁用时静默退回当前会话校验。
  }
}

export function getPinnedHostFingerprint(hostKey: string): PinnedHostRecord | null {
  if (!hostKey) return null;
  const record = readPinnedHostsMap()[hostKey];
  if (!record || typeof record.hostFingerprint !== "string") return null;
  const normalized = normalizeFingerprint(record.hostFingerprint);
  if (!normalized) return null;
  return {
    hostFingerprint: normalized,
    hostName: typeof record.hostName === "string" ? record.hostName : "",
    pinnedAt: typeof record.pinnedAt === "number" ? record.pinnedAt : 0,
  };
}

export function pinHostFingerprint(hostKey: string, fp: string, hostName: string): void {
  if (!hostKey) return;
  const normalized = normalizeFingerprint(fp);
  if (!normalized) return;
  const map = readPinnedHostsMap();
  map[hostKey] = {
    hostFingerprint: normalized,
    hostName,
    pinnedAt: Date.now(),
  };
  writePinnedHostsMap(map);
}

export function clearPinnedHostFingerprint(hostKey: string): void {
  if (!hostKey) return;
  const map = readPinnedHostsMap();
  if (!(hostKey in map)) return;
  delete map[hostKey];
  writePinnedHostsMap(map);
}

export function buildDefaultViewerName(): string {
  const ua = navigator.userAgent || "";
  const platform = navigator.platform || "";
  const osLabel = /mac/i.test(platform) || /Mac OS X/i.test(ua)
    ? "macOS"
    : /win/i.test(platform) || /Windows/i.test(ua)
      ? "Windows"
      : /android/i.test(ua)
        ? "Android"
        : /iphone|ipad|ipod/i.test(ua)
          ? "iOS"
          : /linux/i.test(platform) || /Linux/i.test(ua)
            ? "Linux"
            : "设备";
  if (isDesktop) return `Coda Bot 桌面端（${osLabel}）`;
  if (isMobile) return `Coda Bot 移动端（${osLabel}）`;
  if (isCloudRelay) return `浏览器接力（${osLabel}）`;
  return `Coda Bot 查看端（${osLabel}）`;
}
