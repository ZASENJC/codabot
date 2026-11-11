import type { CloudAsset } from "@/utils/cloud/types";
import { cloudAssetLimits } from "@/utils/cloud/limits";

export function createCloudObjects(env = process.env) {
  function required(name: string) {
    const value = env[name]?.trim();
    if (!value) throw new Error(`缺少配置 ${name}`);
    return value;
  }

  const endpoint = new URL(required("CODA_S3_ENDPOINT"));
  const local = ["localhost", "127.0.0.1", "[::1]"].includes(endpoint.hostname);
  if (endpoint.username || endpoint.password || endpoint.search || endpoint.hash || endpoint.pathname !== "/" ||
    (endpoint.protocol !== "https:" && !(endpoint.protocol === "http:" && local))) {
    throw new Error("S3 Endpoint 必须是可信 HTTPS 根地址");
  }

  const client = new Bun.S3Client({
    endpoint: endpoint.origin,
    bucket: required("CODA_S3_BUCKET"),
    accessKeyId: required("CODA_S3_ACCESS_KEY_ID"),
    secretAccessKey: required("CODA_S3_SECRET_ACCESS_KEY"),
    ...(env.CODA_S3_REGION?.trim() ? { region: env.CODA_S3_REGION.trim() } : {}),
    ...(env.CODA_S3_SESSION_TOKEN?.trim() ? { sessionToken: env.CODA_S3_SESSION_TOKEN.trim() } : {}),
    virtualHostedStyle: env.CODA_S3_VIRTUAL_HOSTED_STYLE === "1",
  });

  function objectKey(asset: Pick<CloudAsset, "userId" | "projectId" | "id">) {
    return `users/${asset.userId}/projects/${asset.projectId}/assets/${asset.id}`;
  }
  // 不设置对象级 ACL：私有性由 Bucket Policy 和 Block Public Access 保证，新 AWS Bucket 可能拒绝 PutObject ACL。
  function file(key: string, mimeType?: string) {
    return client.file(key, mimeType ? { type: mimeType } : {});
  }
  async function stat(key: string, signal?: AbortSignal) {
    if (!signal) return file(key).stat();
    signal.throwIfAborted();
    const url = file(key).presign({ method: "HEAD", expiresIn: cloudAssetLimits.signedUrlSeconds });
    const response = await fetch(url, { method: "HEAD", redirect: "error", signal });
    if (!response.ok) throw Object.assign(new Error("S3 对象状态读取失败"), { status: response.status });
    const value = response.headers.get("content-length");
    const size = value === null || !/^\d+$/.test(value) ? NaN : Number(value);
    if (!Number.isSafeInteger(size) || size < 0) throw new Error("S3 对象大小无效");
    return { size };
  }
  async function read(key: string, signal?: AbortSignal) {
    if (!signal) return file(key).bytes();
    signal.throwIfAborted();
    const response = await fetch(presign(key), { redirect: "error", signal });
    if (!response.ok) throw Object.assign(new Error("S3 对象读取失败"), { status: response.status });
    const bytes = new Uint8Array(await response.arrayBuffer());
    signal.throwIfAborted();
    return bytes;
  }
  function presign(key: string) {
    return file(key).presign({ method: "GET", expiresIn: cloudAssetLimits.signedUrlSeconds });
  }
  function download(key: string, range?: string, signal?: AbortSignal) {
    return fetch(presign(key), { redirect: "error", headers: range ? { Range: range } : undefined, signal });
  }
  function writer(key: string, mimeType: string) {
    const target = file(key, mimeType);
    const sink = target.writer({ type: mimeType });
    return {
      write: (chunk: Uint8Array) => sink.write(chunk),
      end: (error?: Error) => sink.end(error),
      stat: () => target.stat(),
    };
  }
  async function write(key: string, bytes: Uint8Array, mimeType: string) {
    const target = file(key, mimeType);
    try {
      await target.write(bytes);
      const info = await target.stat();
      if (info.size !== bytes.byteLength) throw new Error("S3 对象大小不一致");
    } catch (error) {
      await target.delete().catch(() => {});
      throw error;
    }
  }
  async function remove(key: string) { await file(key).delete(); }

  return { objectKey, stat, read, presign, download, writer, write, remove };
}
