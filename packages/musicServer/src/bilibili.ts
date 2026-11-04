import { readM4aDurationSeconds, remuxFragmentedAacToM4a } from "./bilibiliMp4";
import { BilibiliError, fail, mediaUrl, outbound } from "./outbound";

export { BilibiliError } from "./outbound";

export type BilibiliLimits = { maxDurationSeconds: number; maxBytes?: number; signal?: AbortSignal };
export type BilibiliVideo = { id: string; page: number; title: string; durationSeconds: number };
type Link = { id: string; page: number };

const maxBytes = 20 * 1024 * 1024;
const rates = new Map<string, number[]>();
let active = 0;

function validId(id: string): boolean {
  if (/^BV[a-zA-Z0-9]{10}$/.test(id)) return true;
  if (!/^av\d{1,20}$/.test(id)) return false;
  const number = BigInt(id.slice(2));
  return number > 0n && number <= 18446744073709551615n;
}

function parseLink(input: string): Link {
  if (validId(input)) return { id: input, page: 1 };
  const url = parseInputUrl(input);
  if (!["www.bilibili.com", "m.bilibili.com", "bilibili.com"].includes(url.hostname)) return fail("E_BILIBILI_LINK");
  const match = /^\/video\/([^/]+)\/?$/.exec(url.pathname);
  if (!match || !validId(match[1]!)) return fail("E_BILIBILI_LINK");
  const pages = url.searchParams.getAll("p");
  if (pages.length > 1 || (pages.length && !/^\d+$/.test(pages[0]!))) return fail("E_BILIBILI_LINK");
  const page = pages.length ? Number(pages[0]) : 1;
  if (!Number.isInteger(page) || page < 1 || page > 1000) return fail("E_BILIBILI_LINK");
  return { id: match[1]!, page };
}

function parseInputUrl(input: string): URL {
  if (input.length > 2048 || /[\s\u0000-\u001f\u007f\\]/.test(input)) return fail("E_BILIBILI_LINK");
  let url: URL;
  try { url = new URL(input); } catch { return fail("E_BILIBILI_LINK"); }
  if (!(["http:", "https:"].includes(url.protocol)) || url.username || url.password || url.port || /^https?:\/\/[^/]*:\d+/i.test(input)) return fail("E_BILIBILI_LINK");
  return url;
}

async function inputLink(input: string, signal?: AbortSignal): Promise<Link> {
  const text = input.trim();
  try { return parseLink(text); } catch (error) { if (!(error instanceof BilibiliError)) throw error; }
  const url = parseInputUrl(text);
  if (url.hostname !== "b23.tv" || url.search || url.hash || !/^\/[a-zA-Z0-9]+\/?$/.test(url.pathname)) return fail("E_BILIBILI_LINK");
  url.protocol = "https:";
  const result = await outbound(url, { maxBytes: 1024 * 1024, timeout: 10000, signal });
  if (result.status < 300 || result.status >= 400 || typeof result.headers.location !== "string") return fail("E_BILIBILI_LINK");
  return parseLink(result.headers.location);
}

function enter(userId: string, kind: "resolve" | "audio", limits: BilibiliLimits): () => void {
  if (!userId || !Number.isFinite(limits.maxDurationSeconds) || limits.maxDurationSeconds <= 0 || (limits.maxBytes !== undefined && (!Number.isSafeInteger(limits.maxBytes) || limits.maxBytes <= 0))) return fail("E_BILIBILI_AUDIO");
  const now = Date.now();
  for (const [key, values] of rates) if (values.every(time => now - time >= 60000)) rates.delete(key);
  const key = `${kind}:${userId}`;
  const values = (rates.get(key) ?? []).filter(time => now - time < 60000);
  if (values.length >= (kind === "resolve" ? 10 : 3)) return fail("E_RATE");
  if (active >= 2) return fail("E_BUSY");
  if (rates.size >= 10000 && !rates.has(key)) return fail("E_BUSY");
  rates.set(key, [...values, now]);
  active++;
  return () => { active--; };
}

async function json(path: "pagelist" | "playurl", params: Record<string, string>, signal?: AbortSignal): Promise<any> {
  const url = new URL(`https://api.bilibili.com/x/player/${path}`);
  url.search = new URLSearchParams(params).toString();
  const result = await outbound(url, { maxBytes: 1024 * 1024, timeout: 15000, signal });
  if (result.status === 412 || result.status === 429) return fail("E_BILIBILI_BLOCKED");
  if (result.status !== 200) return fail();
  let body: any;
  try { body = JSON.parse(new TextDecoder().decode(result.bytes)); } catch { return fail(); }
  if ([-352, -412, -799].includes(body?.code)) return fail("E_BILIBILI_BLOCKED");
  if (body?.code !== 0) return fail("E_BILIBILI_AUDIO");
  return body.data;
}

function idQuery(id: string, audio = false): Record<string, string> {
  return id.startsWith("av") ? { [audio ? "avid" : "aid"]: id.slice(2) } : { bvid: id };
}

async function metadata(link: Link, limits: BilibiliLimits): Promise<BilibiliVideo & { cid: number }> {
  const pages = await json("pagelist", idQuery(link.id), limits.signal);
  const part = Array.isArray(pages) ? pages.find(item => item?.page === link.page) : null;
  if (!part || !Number.isSafeInteger(part.cid) || part.cid <= 0 || !Number.isSafeInteger(part.duration) || part.duration <= 0 || typeof part.part !== "string" || !part.part.trim() || [...part.part.trim()].length > 300) return fail("E_BILIBILI_AUDIO");
  if (part.duration > limits.maxDurationSeconds) return fail("E_BILIBILI_DURATION");
  return { ...link, cid: part.cid, title: part.part.trim(), durationSeconds: part.duration };
}

export async function resolveBilibiliVideo(userId: string, input: string, limits: BilibiliLimits): Promise<BilibiliVideo> {
  const release = enter(userId, "resolve", limits);
  try {
    const { cid: _cid, ...video } = await metadata(await inputLink(input, limits.signal), limits);
    return video;
  } finally { release(); }
}

export async function readBilibiliAudio(userId: string, link: Link, limits: BilibiliLimits): Promise<{ bytes: Uint8Array; length: number }> {
  const release = enter(userId, "audio", limits);
  const controller = new AbortController();
  const abort = () => controller.abort();
  limits.signal?.addEventListener("abort", abort, { once: true });
  if (limits.signal?.aborted) controller.abort();
  const timer = setTimeout(abort, 90000);
  try {
    if (!link || !validId(link.id) || !Number.isInteger(link.page) || link.page < 1 || link.page > 1000) return fail("E_BILIBILI_LINK");
    const localLimits = { ...limits, signal: controller.signal };
    const video = await metadata(link, localLimits);
    const data = await json("playurl", { ...idQuery(link.id, true), cid: String(video.cid), fnval: "16", qn: "16", fourk: "0" }, controller.signal);
    if (Number.isFinite(data?.timelength) && data.timelength > limits.maxDurationSeconds * 1000) return fail("E_BILIBILI_DURATION");
    const audio = Array.isArray(data?.dash?.audio) ? data.dash.audio : [];
    const choices = audio.filter((item: any) => (item?.mimeType ?? item?.mime_type) === "audio/mp4" && typeof item?.codecs === "string" && item.codecs.startsWith("mp4a.")).sort((a: any, b: any) => (Number(b.bandwidth) || 0) - (Number(a.bandwidth) || 0));
    let target: URL | undefined;
    for (const item of choices) {
      try { target = mediaUrl(item.baseUrl ?? item.base_url); break; } catch { continue; }
    }
    if (!target) return fail("E_BILIBILI_AUDIO");
    const cap = Math.min(limits.maxBytes ?? maxBytes, maxBytes);
    const chunks: Uint8Array[] = [];
    let start = 0;
    let total: number | undefined;
    while (total === undefined || start < total) {
      const end = Math.min(start + 1024 * 1024, total ?? cap) - 1;
      const response = await outbound(target, { maxBytes: end - start + 1, timeout: 20000, signal: controller.signal, range: `bytes=${start}-${end}` });
      if (response.status === 412 || response.status === 429) return fail("E_BILIBILI_BLOCKED");
      if (response.status !== 206 || typeof response.headers["content-range"] !== "string") return fail();
      const match = /^bytes (\d+)-(\d+)\/(\d+)$/.exec(response.headers["content-range"]);
      if (!match) return fail();
      const [first, last, size] = match.slice(1).map(Number) as [number, number, number];
      if (![first, last, size].every(Number.isSafeInteger) || size < 1 || size > cap) return fail(size > cap ? "E_UPLOAD_SIZE" : "E_BILIBILI_UNAVAILABLE");
      if (first !== start || last !== Math.min(end, size - 1) || (total !== undefined && total !== size) || response.bytes.length !== last - first + 1) return fail();
      chunks.push(response.bytes);
      start += response.bytes.length;
      total = size;
    }
    const input = new Uint8Array(start);
    let offset = 0;
    for (const chunk of chunks) { input.set(chunk, offset); offset += chunk.length; }
    let bytes: Uint8Array;
    try { bytes = remuxFragmentedAacToM4a(input); } catch { return fail("E_BILIBILI_AUDIO"); }
    if (!(bytes instanceof Uint8Array) || !bytes.length) return fail("E_BILIBILI_AUDIO");
    if (bytes.length > cap) return fail("E_UPLOAD_SIZE");
    let duration: number;
    try { duration = readM4aDurationSeconds(bytes); } catch { return fail("E_BILIBILI_AUDIO"); }
    if (!Number.isFinite(duration) || duration <= 0) return fail("E_BILIBILI_AUDIO");
    if (duration > limits.maxDurationSeconds) return fail("E_BILIBILI_DURATION");
    return { bytes, length: bytes.length };
  } finally {
    clearTimeout(timer);
    limits.signal?.removeEventListener("abort", abort);
    release();
  }
}
