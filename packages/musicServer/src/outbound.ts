import { lookup } from "node:dns/promises";
import { request } from "node:https";
import { BlockList, isIP } from "node:net";

const blocked = new BlockList();
const globalIpv6 = new BlockList();
globalIpv6.addSubnet("2000::", 3, "ipv6");
for (const [address, prefix] of [["0.0.0.0", 8], ["10.0.0.0", 8], ["100.64.0.0", 10], ["127.0.0.0", 8], ["169.254.0.0", 16], ["172.16.0.0", 12], ["192.0.0.0", 24], ["192.0.2.0", 24], ["192.168.0.0", 16], ["198.18.0.0", 15], ["198.51.100.0", 24], ["203.0.113.0", 24], ["224.0.0.0", 4], ["240.0.0.0", 4]] as const) blocked.addSubnet(address, prefix, "ipv4");
for (const [address, prefix] of [["::", 128], ["::1", 128], ["::ffff:0:0", 96], ["64:ff9b::", 96], ["100::", 64], ["2001::", 23], ["2001:db8::", 32], ["2002::", 16], ["fc00::", 7], ["fe80::", 10], ["ff00::", 8]] as const) blocked.addSubnet(address, prefix, "ipv6");

export class BilibiliError extends Error {
  constructor(public readonly code: string) {
    super(({ E_BILIBILI_LINK: "请填写有效的 B 站视频链接或 BV 号", E_BILIBILI_AUDIO: "这个视频没有可提取的公开音频", E_BILIBILI_DURATION: "视频音频超过时长限制", E_UPLOAD_SIZE: "音频超过大小限制", E_RATE: "请求太频繁，请稍后再试", E_BUSY: "服务繁忙，请稍后再试", E_BILIBILI_BLOCKED: "B站暂时限制了访问，请稍后再试" } as Record<string, string>)[code] ?? "B站音频暂时无法读取，请稍后再试");
  }
}

export function fail(code = "E_BILIBILI_UNAVAILABLE"): never {
  throw new BilibiliError(code);
}

export function mediaUrl(raw: string): URL {
  let url: URL;
  try { url = new URL(raw); } catch { return fail("E_BILIBILI_AUDIO"); }
  const host = url.hostname;
  if (url.protocol !== "https:" || url.port || url.username || url.password || url.hash || raw.includes("\\") || !(["bilivideo.com", "bilivideo.cn"].some(domain => host === domain || host.endsWith(`.${domain}`)) || host === "upos-hz-mirrorakam.akamaized.net")) return fail("E_BILIBILI_AUDIO");
  return url;
}

export async function outbound(url: URL, options: { maxBytes: number; timeout: number; signal?: AbortSignal; range?: string }): Promise<{ status: number; headers: import("node:http").IncomingHttpHeaders; bytes: Uint8Array }> {
  const host = url.hostname;
  const allowed = host === "api.bilibili.com" || host === "b23.tv" || ["bilivideo.com", "bilivideo.cn"].some(domain => host === domain || host.endsWith(`.${domain}`)) || host === "upos-hz-mirrorakam.akamaized.net";
  if (!allowed || url.protocol !== "https:" || url.port || url.username || url.password || isIP(host)) return fail();
  if (options.signal?.aborted) return fail();
  const controller = new AbortController();
  const abort = () => controller.abort();
  options.signal?.addEventListener("abort", abort, { once: true });
  if (options.signal?.aborted) controller.abort();
  const timer = setTimeout(abort, options.timeout);
  try {
    const addresses = await Promise.race([
      lookup(url.hostname, { all: true, verbatim: true }),
      new Promise<never>((_, reject) => controller.signal.addEventListener("abort", () => reject(new Error("aborted")), { once: true }))
    ]);
    if (!addresses.length || addresses.some(({ address, family }) => (family !== 4 && family !== 6) || (family === 6 && !globalIpv6.check(address, "ipv6")) || blocked.check(address, family === 4 ? "ipv4" : "ipv6"))) return fail();
    const selected = addresses[0]!;
    return await new Promise((resolve, reject) => {
      const req = request(url, {
        method: "GET",
        signal: controller.signal,
        agent: false,
        lookup: (_hostname, lookupOptions, callback) => {
          if (lookupOptions.all) callback(null, [selected]);
          else callback(null, selected.address, selected.family);
        },
        headers: { "user-agent": "Mozilla/5.0", referer: "https://www.bilibili.com/", "accept-encoding": "identity", ...(options.range ? { range: options.range } : {}) }
      }, response => {
        const length = response.headers["content-length"];
        if (length && (!/^\d+$/.test(length) || Number(length) > options.maxBytes)) { response.destroy(); reject(new BilibiliError("E_UPLOAD_SIZE")); return; }
        const chunks: Buffer[] = [];
        let size = 0;
        response.on("data", (chunk: Buffer) => {
          size += chunk.length;
          if (size > options.maxBytes) { response.destroy(); reject(new BilibiliError("E_UPLOAD_SIZE")); return; }
          chunks.push(chunk);
        });
        response.on("end", () => resolve({ status: response.statusCode ?? 0, headers: response.headers, bytes: Buffer.concat(chunks, size) }));
        response.on("error", reject);
        response.on("aborted", () => reject(new Error("aborted")));
      });
      req.on("error", reject);
      req.end();
    });
  } catch (error) {
    if (error instanceof BilibiliError) throw error;
    return fail();
  } finally {
    clearTimeout(timer);
    options.signal?.removeEventListener("abort", abort);
  }
}
