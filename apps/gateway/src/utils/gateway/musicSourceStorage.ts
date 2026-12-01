import type { TenantId } from "@coda/identity/types";
import { isPrivateOrReservedIp } from "@coda/identity/oidc";

// 网关音乐直连来源的唯一私有 S3/R2 入口（见 AGENTS.md「云端对象存储」与 docs/musicDirectSourceDesign.md）。
// 网关内只有本文件可创建 Bun.S3Client、拼对象键、生成预签名地址和删除对象；桶私有、不设 ACL、不开公开域。

const sourceIdPattern = /^msrc_[0-9a-f]{32}$/;
const uuidPattern = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const validTenants = new Set<TenantId>(["coda", "siteA", "siteB"]);
const maxPresignedUrlLength = 2048;

export const directSourcePresignTtlSeconds = 6 * 3600;

function isLoopbackHost(hostname: string): boolean {
  const lower = hostname.toLowerCase();
  return lower === "localhost" || lower === "127.0.0.1" || lower === "[::1]" || lower === "::1";
}

function hostLooksNumeric(host: string): boolean {
  const clean = host.endsWith(".") ? host.slice(0, -1) : host;
  const last = clean.split(".").at(-1) ?? "";
  if (!last || last.startsWith("0x")) return true;
  return /^[0-9]+$/.test(last);
}

function assertPublicHttpsHost(hostname: string, label: string): void {
  const host = hostname.toLowerCase().replace(/\.$/, "");
  if (
    !host ||
    host.endsWith(".") ||
    host.includes("..") ||
    host.includes(":") ||
    host === "localhost" ||
    host.endsWith(".localhost") ||
    host.endsWith(".local") ||
    host.endsWith(".internal") ||
    !host.includes(".") ||
    isPrivateOrReservedIp(host) ||
    hostLooksNumeric(host)
  ) {
    throw new Error(`${label} 必须使用公网域名，禁止 IP 字面量或私网/本地主机`);
  }
}

function parseStorageEndpoint(raw: string, allowLoopbackHttp: boolean): { url: URL; isLoopback: boolean } {
  let endpoint: URL;
  try {
    endpoint = new URL(raw);
  } catch {
    throw new Error("CODA_GATEWAY_MUSIC_S3_ENDPOINT 不是有效的 URL");
  }
  const loopback = isLoopbackHost(endpoint.hostname);
  if (
    endpoint.username ||
    endpoint.password ||
    endpoint.search ||
    endpoint.hash ||
    endpoint.pathname !== "/"
  ) {
    throw new Error("CODA_GATEWAY_MUSIC_S3_ENDPOINT 必须是无路径、无凭据的根地址");
  }
  if (endpoint.protocol === "https:") {
    if (!loopback) {
      if (endpoint.port && endpoint.port !== "443") {
        throw new Error("CODA_GATEWAY_MUSIC_S3_ENDPOINT 生产模式仅允许 443 端口");
      }
      assertPublicHttpsHost(endpoint.hostname, "CODA_GATEWAY_MUSIC_S3_ENDPOINT");
    } else if (!allowLoopbackHttp) {
      throw new Error("CODA_GATEWAY_MUSIC_S3_ENDPOINT 生产模式禁止回环地址");
    }
    return { url: endpoint, isLoopback: loopback };
  }
  if (endpoint.protocol === "http:" && loopback && allowLoopbackHttp) {
    return { url: endpoint, isLoopback: true };
  }
  throw new Error("CODA_GATEWAY_MUSIC_S3_ENDPOINT 必须是可信 HTTPS 根地址");
}

function assertValidUpstreamSourceUrl(
  rawUrl: string,
  expectedEndpoint: URL,
  bucket: string,
  allowLoopbackHttp: boolean,
): void {
  if (!rawUrl || rawUrl.length > maxPresignedUrlLength) {
    throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503, code: "storage_presign_invalid" });
  }
  for (let i = 0; i < rawUrl.length; i++) {
    const code = rawUrl.charCodeAt(i);
    if (code <= 0x20 || code === 0x7f || code === 0x5c) {
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503, code: "storage_presign_invalid" });
    }
  }
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503, code: "storage_presign_invalid" });
  }
  if (parsed.username || parsed.password || parsed.host.includes("@")) {
    throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503, code: "storage_presign_invalid" });
  }
  const expectedHost = expectedEndpoint.host.toLowerCase();
  const virtualHost = `${bucket.toLowerCase()}.${expectedHost}`;
  const actualHost = parsed.host.toLowerCase();
  const isPathStyle = actualHost === expectedHost;
  const isVirtualStyle = actualHost === virtualHost;
  if (!isPathStyle && !isVirtualStyle) {
    throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503, code: "storage_presign_invalid" });
  }
  const encodedBucket = encodeURIComponent(bucket);
  const validPath = isVirtualStyle
    ? parsed.pathname.startsWith("/directSources/")
    : parsed.pathname.startsWith(`/${bucket}/directSources/`) || parsed.pathname.startsWith(`/${encodedBucket}/directSources/`);
  if (!validPath) {
    throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503, code: "storage_presign_invalid" });
  }
  const loopback = isLoopbackHost(parsed.hostname);
  if (loopback) {
    if (!allowLoopbackHttp || (parsed.protocol !== "http:" && parsed.protocol !== "https:")) {
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503, code: "storage_presign_invalid" });
    }
    return;
  }
  if (parsed.protocol !== "https:" || (parsed.port && parsed.port !== "443")) {
    throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503, code: "storage_presign_invalid" });
  }
  try {
    assertPublicHttpsHost(parsed.hostname, "预签名来源地址");
  } catch {
    throw Object.assign(new Error("服务暂时不可用，请稍后再试"), { status: 503, code: "storage_presign_invalid" });
  }
}

function isMissingObjectError(error: unknown): boolean {
  if (!error || typeof error !== "object") return false;
  const rec = error as { status?: unknown; statusCode?: unknown; code?: unknown; name?: unknown };
  if (rec.status === 404 || rec.statusCode === 404) return true;
  const code = typeof rec.code === "string" ? rec.code : typeof rec.name === "string" ? rec.name : "";
  return code === "NoSuchKey" || code === "NotFound" || code === "ENOENT";
}

export type MusicSourceStorage = {
  storageOrigins: readonly string[];
  objectKey(tenant: TenantId, userId: string, sourceId: string): string;
  write(key: string, bytes: Uint8Array, mimeType: string): Promise<void>;
  presignGet(key: string, expiresInSeconds?: number): string;
  remove(key: string): Promise<void>;
};

export function createMusicSourceStorage(env: NodeJS.ProcessEnv = process.env): MusicSourceStorage | null {
  if (env.CODA_GATEWAY_MUSIC_SOURCE_ENABLED !== "1") return null;

  const required = (name: string) => {
    const value = env[name]?.trim();
    if (!value) throw new Error(`已开启音乐直连来源，缺少必需配置 ${name}`);
    return value;
  };

  const allowLoopbackHttp = env.NODE_ENV !== "production";
  const { url: endpoint } = parseStorageEndpoint(required("CODA_GATEWAY_MUSIC_S3_ENDPOINT"), allowLoopbackHttp);
  const bucket = required("CODA_GATEWAY_MUSIC_S3_BUCKET");
  const accessKeyId = required("CODA_GATEWAY_MUSIC_S3_ACCESS_KEY_ID");
  const secretAccessKey = required("CODA_GATEWAY_MUSIC_S3_SECRET_ACCESS_KEY");

  const client = new Bun.S3Client({
    endpoint: endpoint.origin,
    bucket,
    accessKeyId,
    secretAccessKey,
    ...(env.CODA_GATEWAY_MUSIC_S3_REGION?.trim() ? { region: env.CODA_GATEWAY_MUSIC_S3_REGION.trim() } : { region: "auto" }),
    ...(env.CODA_GATEWAY_MUSIC_S3_SESSION_TOKEN?.trim() ? { sessionToken: env.CODA_GATEWAY_MUSIC_S3_SESSION_TOKEN.trim() } : {}),
    virtualHostedStyle: env.CODA_GATEWAY_MUSIC_S3_VIRTUAL_HOSTED_STYLE === "1",
  });

  function objectKey(tenant: TenantId, userId: string, sourceId: string): string {
    if (!validTenants.has(tenant) || !uuidPattern.test(userId) || !sourceIdPattern.test(sourceId)) {
      throw Object.assign(new Error("音乐来源对象键参数无效"), { status: 400, code: "invalid_request" });
    }
    return `directSources/${tenant}/${userId.toLowerCase()}/${sourceId}`;
  }

  // 不设置对象 ACL：私有性由私有桶策略和 Block Public Access 保证。
  function file(key: string, mimeType?: string) {
    return client.file(key, mimeType ? { type: mimeType } : {});
  }

  async function write(key: string, bytes: Uint8Array, mimeType: string): Promise<void> {
    const target = file(key, mimeType);
    try {
      await target.write(bytes);
      const info = await target.stat();
      if (info.size !== bytes.byteLength) {
        throw new Error("S3 对象大小不一致");
      }
    } catch (cause) {
      await target.delete().catch(() => {});
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), {
        status: 503,
        code: "storage_unavailable",
        cause,
      });
    }
  }

  const virtualOrigin = (() => {
    try {
      return new URL(`${endpoint.protocol}//${bucket}.${endpoint.host}`).origin;
    } catch {
      return null;
    }
  })();
  const storageOrigins = virtualOrigin && virtualOrigin !== endpoint.origin
    ? [endpoint.origin, virtualOrigin]
    : [endpoint.origin];

  function presignGet(key: string, expiresInSeconds = directSourcePresignTtlSeconds): string {
    const ttl = Math.max(60, Math.min(directSourcePresignTtlSeconds, Math.floor(expiresInSeconds)));
    const signedUrl = file(key).presign({ method: "GET", expiresIn: ttl });
    assertValidUpstreamSourceUrl(signedUrl, endpoint, bucket, allowLoopbackHttp);
    return signedUrl;
  }

  async function remove(key: string): Promise<void> {
    try {
      await file(key).delete();
    } catch (cause) {
      if (isMissingObjectError(cause)) return;
      throw Object.assign(new Error("服务暂时不可用，请稍后再试"), {
        status: 503,
        code: "storage_unavailable",
        cause,
      });
    }
  }

  return { storageOrigins, objectKey, write, presignGet, remove };
}
