import { createPublicKey, verify } from "node:crypto";
import type { KeyObject } from "node:crypto";
import type { desktopReleasePayload, desktopReleaseSignature } from "@coda/contracts/desktop";
import { desktopUpdatePrefix, type DesktopUpdateTrack } from "@coda/contracts/desktop";

export type verifiedRelease = { baseUrl: string; version: string; hash: string; tarSha256: string };

let publicKeys: KeyObject[] | undefined;

// 公钥只在构建时写入；运行时环境变量不能替换信任根。
function getPublicKeys() {
  if (publicKeys) return publicKeys;
  const keys = (process.env.codaUpdatePublicKeys ?? "").split(",").map(key => key.trim()).filter(Boolean);
  if (!keys.length) throw Object.assign(new Error("此客户端未配置更新签名公钥，无法验证更新，请下载完整安装包更新。"), { status: 400 });
  try {
    publicKeys = keys.map(x => createPublicKey({ key: { kty: "OKP", crv: "Ed25519", x }, format: "jwk" }));
  } catch {
    throw Object.assign(new Error("此客户端的更新签名公钥无效，请下载完整安装包更新。"), { status: 400 });
  }
  return publicKeys;
}

export async function readSignature(url: URL, source?: string): Promise<desktopReleaseSignature> {
  let response: Response;
  try {
    const signal = AbortSignal.timeout(30000);
    const initial = url;
    for (let hops = 0; ; hops++) {
      response = await fetch(url, { signal, redirect: source === undefined ? "follow" : "manual" });
      if (!source || ![301, 302, 303, 307, 308].includes(response.status)) break;
      await response.body?.cancel();
      const location = response.headers.get("location");
      const next = location && URL.canParse(location, url.href) ? new URL(location, url) : undefined;
      const github = source.replace(/\/+$/, "") === process.env.codaUpdateGithubUrl?.replace(/\/+$/, "") &&
        initial.origin === "https://github.com" && new URL(source).pathname.replace(/\/+$/, "").endsWith("/releases/latest/download") &&
        next?.origin === "https://release-assets.githubusercontent.com";
      if (hops === 5 || !next || next.username || next.password || next.hash || (next.origin !== initial.origin && !github)) {
        throw Object.assign(new Error("不接受跨更新來源轉址"), { status: 409 });
      }
      url = next;
    }
  } catch (cause) {
    if ((cause as { status?: number })?.status === 409) throw cause;
    throw Object.assign(new Error("读取更新签名失败，请检查网络后重试"), { status: 503, cause });
  }
  if (!response.ok) {
    throw Object.assign(new Error(`读取更新签名失败：HTTP ${response.status}`), {
      status: response.status >= 500 ? 503 : 502,
    });
  }
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    if (response.body) for await (const chunk of response.body) {
      size += chunk.byteLength;
      if (size > 16384) throw Object.assign(new Error("更新签名文件过大"), { status: 502 });
      chunks.push(chunk);
    }
  } catch (cause) {
    if (typeof (cause as { status?: unknown })?.status === "number") throw cause;
    throw Object.assign(new Error("读取更新签名连接中断"), { status: 503, cause });
  }
  let document: desktopReleaseSignature;
  try {
    document = JSON.parse(new TextDecoder().decode(Buffer.concat(chunks, size))) as desktopReleaseSignature;
  } catch (cause) {
    throw Object.assign(new Error("更新签名格式无效"), { status: 502, cause });
  }
  if (document?.schemaVersion !== 1 || typeof document.payload !== "string" || typeof document.signature !== "string") {
    throw Object.assign(new Error("更新签名格式无效"), { status: 502 });
  }
  return document;
}

// 用构建时写入的公钥核对签名，返回已验证的 payload 原文；桌面更新与工作台共用。
export function verifySignedPayload(document: unknown) {
  const { schemaVersion, payload, signature } = (document ?? {}) as Partial<desktopReleaseSignature>;
  if (schemaVersion !== 1 || typeof payload !== "string" || typeof signature !== "string") {
    throw Object.assign(new Error("更新签名格式无效"), { status: 502 });
  }
  const keys = getPublicKeys();
  const signatureBytes = Buffer.from(signature, "base64");
  if (!keys.some(key => verify(null, Buffer.from(payload), key, signatureBytes))) {
    throw Object.assign(new Error("更新签名校验失败，已拒绝该更新源"), { status: 409 });
  }
  return payload;
}

// 签名声明是唯一可信的发布信息；清单只用于驱动 SDK，必须与声明逐项一致。
export async function fetchVerifiedRelease(baseUrl: string, local: { identifier: string; channel: string; updateTrack?: DesktopUpdateTrack }, target: { version?: string; hash?: string }): Promise<verifiedRelease> {
  getPublicKeys();
  const platform = process.platform === "win32" ? "win" : process.platform === "darwin" ? "macos" : "linux";
  const url = new URL(`${desktopUpdatePrefix(local.channel, platform, process.arch, local.updateTrack)}-update.sig.json`, baseUrl.endsWith("/") ? baseUrl : `${baseUrl}/`);
  url.searchParams.set("transaction", crypto.randomUUID());
  const payload = verifySignedPayload(await readSignature(url, local.updateTrack === "tauri" ? baseUrl : undefined));
  let release: desktopReleasePayload;
  try {
    release = JSON.parse(payload) as desktopReleasePayload;
  } catch (cause) {
    throw Object.assign(new Error("更新签名格式无效"), { status: 502, cause });
  }
  if (release.identifier !== local.identifier || release.channel !== local.channel || release.platform !== platform || release.arch !== process.arch
    || release.version !== target.version || release.hash !== target.hash || typeof release.tarSha256 !== "string" || !/^[a-f0-9]{64}$/.test(release.tarSha256)) {
    throw Object.assign(new Error("更新签名与更新清单不一致，已拒绝该更新源"), { status: 409 });
  }
  return { baseUrl, version: release.version, hash: release.hash, tarSha256: release.tarSha256 };
}
