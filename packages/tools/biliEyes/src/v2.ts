import { call } from "@coda/host";
import type { ToolPluginV2 } from "@coda/tools-scaffold/runtime";

type JsonValue = string | number | boolean | null | JsonValue[] | { [key: string]: JsonValue };
type JsonObject = { [key: string]: JsonValue };

type BiliConfig = {
  cookie: string;
  userAgent: string;
  defaultCount: number;
  maxDanmaku: number;
};

const allowedConfigKeys = new Set(["cookie", "userAgent", "defaultCount", "maxDanmaku"]);
const allActions = [
  "status", "feed", "popular", "ranking", "search",
  "videoDetail", "danmaku", "subtitle", "comments", "userVideos", "watchFrames",
] as const;
const allowedArgKeys = new Set([
  "action", "bvid", "aid", "cid", "pageNumber", "keyword", "order",
  "rid", "mid", "sort", "page", "count", "preferredLan", "timestampsSec", "frameCount",
]);
const searchOrders = new Set(["totalrank", "click", "pubdate", "dm", "stow"]);
const commentSorts = new Set(["like", "time", "reply"]);
const bvidExtractPattern = /BV[0-9A-Za-z]{10}/;
const strictBvidPattern = /^BV[0-9A-Za-z]{10}$/;
const publicHttpsUrlPattern = /^https:\/\/([a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)+)(?::([1-9][0-9]{0,4}))?(?:\/[^\s#]*)?$/i;
const base64Alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const defaultUa = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const maxStreamBytes = 10 * 1024 * 1024;
const maxWriteChunkBytes = 768 * 1024;
const maxWriteChunkBase64 = (maxWriteChunkBytes / 3) * 4;
const maxXmlBytes = 4 * 1024 * 1024;

function makeTimeoutSignal(outer: AbortSignal, ms: number): AbortSignal {
  outer.throwIfAborted();
  const ctor = AbortSignal as unknown as { timeout(t: number): AbortSignal; any?(s: AbortSignal[]): AbortSignal };
  const timeout = ctor.timeout(ms);
  return typeof ctor.any === "function" ? ctor.any([outer, timeout]) : timeout;
}

function timeoutOnlySignal(ms: number): AbortSignal {
  return (AbortSignal as unknown as { timeout(t: number): AbortSignal }).timeout(ms);
}

function base64ByteLength(b64: string): number {
  const len = b64.length;
  if (len === 0) return 0;
  if (len % 4 === 0 && !/\s/.test(b64)) {
    const pad = b64.endsWith("==") ? 2 : b64.endsWith("=") ? 1 : 0;
    return (len / 4) * 3 - pad;
  }
  return Uint8Array.fromBase64(b64).length;
}

function truncateBase64ToBytes(b64: string, maxBytes: number): string {
  if (maxBytes <= 0 || b64.length === 0) return "";
  if (b64.length % 4 !== 0 || /\s/.test(b64)) {
    return bytesToBase64(Uint8Array.fromBase64(b64).subarray(0, maxBytes));
  }
  const fullTriples = Math.floor(maxBytes / 3);
  const fullChars = fullTriples * 4;
  const rem = maxBytes - fullTriples * 3;
  if (rem === 0) return b64.slice(0, fullChars);
  const tailGroup = b64.slice(fullChars, fullChars + 4);
  const tailBytes = Uint8Array.fromBase64(tailGroup).subarray(0, rem);
  return `${b64.slice(0, fullChars)}${bytesToBase64(tailBytes)}`;
}

function isPublicHttpsUrl(raw: string): boolean {
  if (raw.length < 1 || raw.length > 8192) return false;
  const match = publicHttpsUrlPattern.exec(raw);
  if (!match) return false;
  const host = match[1]!.toLowerCase();
  if (match[2] !== undefined) {
    const port = Number(match[2]);
    if (!Number.isInteger(port) || port < 1 || port > 65535) return false;
  }
  if (!host.includes(".") || host.endsWith(".") || host === "localhost" || host.endsWith(".localhost") || host.endsWith(".local") || host.endsWith(".internal")) return false;
  if (/^[\d.]+$/.test(host) || /^0x[\da-f]+$/i.test(host)) return false;
  return true;
}

function bytesToBase64(bytes: Uint8Array): string {
  let out = "";
  for (let i = 0; i < bytes.length; i += 3) {
    const b0 = bytes[i]!;
    const has1 = i + 1 < bytes.length;
    const has2 = i + 2 < bytes.length;
    const triple = (b0 << 16) | ((has1 ? bytes[i + 1]! : 0) << 8) | (has2 ? bytes[i + 2]! : 0);
    out += base64Alphabet[(triple >> 18) & 63]!;
    out += base64Alphabet[(triple >> 12) & 63]!;
    out += has1 ? base64Alphabet[(triple >> 6) & 63]! : "=";
    out += has2 ? base64Alphabet[triple & 63]! : "=";
  }
  return out;
}

function decodeUtf8(base64: string): string {
  return new TextDecoder("utf-8").decode(Uint8Array.fromBase64(base64));
}

function normalizeBvid(raw: unknown): string | undefined {
  if (raw === undefined) return undefined;
  if (typeof raw !== "string") throw new Error("bvid 必须是字符串");
  const match = bvidExtractPattern.exec(raw.trim());
  if (!match) throw new Error("无效的 B 站视频 BV 号或链接");
  return match[0];
}

function readInt(value: unknown, name: string, min: number, max: number, fallback?: number): number {
  if (value === undefined) {
    if (fallback !== undefined) return fallback;
    throw new Error(`${name} 不能为空`);
  }
  if (typeof value !== "number" || !Number.isInteger(value) || value < min || value > max) {
    throw new Error(`${name} 必须是 ${min} 到 ${max} 的整数`);
  }
  return value;
}

function validateConfig(config: Record<string, unknown>): BiliConfig {
  for (const key of Object.keys(config)) {
    if (!allowedConfigKeys.has(key)) throw new Error("B 站冲浪配置包含未知字段");
  }
  const cookie = config.cookie ?? "";
  const userAgent = config.userAgent ?? "";
  if (typeof cookie !== "string" || cookie.length > 8192) throw new Error("cookie 配置无效");
  if (typeof userAgent !== "string" || userAgent.length > 512) throw new Error("userAgent 配置无效");
  const defaultCount = readInt(config.defaultCount, "defaultCount", 1, 30, 10);
  const maxDanmaku = readInt(config.maxDanmaku, "maxDanmaku", 20, 500, 120);
  return { cookie: cookie.trim(), userAgent: userAgent.trim(), defaultCount, maxDanmaku };
}

function unescapeXml(text: string): string {
  return text
    .replaceAll("&lt;", "<")
    .replaceAll("&gt;", ">")
    .replaceAll("&quot;", '"')
    .replaceAll("&apos;", "'")
    .replaceAll("&amp;", "&");
}

function parseDanmakuXml(xml: string, maxDanmaku: number): JsonObject {
  const entries: { timeSec: number; text: string }[] = [];
  const pattern = /<d\s+p="([^"]+)">([^<]*)<\/d>/g;
  let match: RegExpExecArray | null;
  while ((match = pattern.exec(xml)) !== null) {
    const timeSec = Number.parseFloat(match[1]!.split(",")[0] ?? "0");
    const text = unescapeXml(match[2]!).trim();
    if (!text || !Number.isFinite(timeSec)) continue;
    entries.push({ timeSec: Math.max(0, Math.round(timeSec * 10) / 10), text: text.slice(0, 200) });
    if (entries.length >= 5000) break;
  }

  const buckets = new Map<number, number>();
  const freq = new Map<string, number>();
  for (const item of entries) {
    const bucket = Math.floor(item.timeSec / 30) * 30;
    buckets.set(bucket, (buckets.get(bucket) ?? 0) + 1);
    const key = item.text.toLowerCase();
    freq.set(key, (freq.get(key) ?? 0) + 1);
  }
  const hotspots = [...buckets.entries()]
    .sort((a, b) => b[1] - a[1])
    .slice(0, 8)
    .map(([startSec, count]) => ({ startSec, endSec: startSec + 30, count }));
  const topPhrases = [...freq.entries()]
    .filter(([, count]) => count >= 2)
    .sort((a, b) => b[1] - a[1])
    .slice(0, 12)
    .map(([phrase, count]) => ({ phrase, count }));

  const step = Math.max(1, Math.ceil(entries.length / maxDanmaku));
  const sampled: JsonObject[] = [];
  for (let i = 0; i < entries.length && sampled.length < maxDanmaku; i += step) {
    sampled.push({ timeSec: entries[i]!.timeSec, text: entries[i]!.text });
  }
  return { totalParsed: entries.length, hotspots, topPhrases, items: sampled };
}

function normalizeVideoCard(raw: unknown): JsonObject {
  const item = (raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {}) as Record<string, unknown>;
  const owner = (item.owner && typeof item.owner === "object" ? item.owner : {}) as Record<string, unknown>;
  const stat = (item.stat && typeof item.stat === "object" ? item.stat : {}) as Record<string, unknown>;
  return {
    bvid: typeof item.bvid === "string" ? item.bvid : "",
    aid: typeof item.aid === "number" ? item.aid : 0,
    title: typeof item.title === "string" ? item.title.replace(/<[^>]+>/g, "") : "",
    author: typeof owner.name === "string" ? owner.name : typeof item.author === "string" ? item.author : "",
    mid: typeof owner.mid === "number" ? owner.mid : typeof item.mid === "number" ? item.mid : 0,
    duration: typeof item.duration === "number" ? item.duration : 0,
    view: typeof stat.view === "number" ? stat.view : typeof item.play === "number" ? item.play : 0,
    like: typeof stat.like === "number" ? stat.like : null,
    danmaku: typeof stat.danmaku === "number" ? stat.danmaku : typeof item.video_review === "number" ? item.video_review : 0,
  };
}

const biliParameters: JsonObject = {
  type: "object",
  properties: {
    action: { type: "string", enum: [...allActions], description: "Bilibili observation action." },
    bvid: { type: "string", maxLength: 512, description: "BV id or full Bilibili video URL." },
    aid: { type: "integer", minimum: 1 },
    cid: { type: "integer", minimum: 1 },
    pageNumber: { type: "integer", minimum: 1, maximum: 200 },
    keyword: { type: "string", minLength: 1, maxLength: 200 },
    order: { type: "string", enum: ["totalrank", "click", "pubdate", "dm", "stow"] },
    rid: { type: "integer", minimum: 0, maximum: 1000 },
    mid: { type: "integer", minimum: 1 },
    sort: { type: "string", enum: ["like", "time", "reply"] },
    page: { type: "integer", minimum: 1, maximum: 100 },
    count: { type: "integer", minimum: 1, maximum: 500 },
    preferredLan: { type: "string", maxLength: 32 },
    timestampsSec: { type: "array", items: { type: "number", minimum: 0, maximum: 7200 }, maxItems: 8 },
    frameCount: { type: "integer", minimum: 1, maximum: 8 },
  },
  required: ["action"],
  additionalProperties: false,
};

const plugin: ToolPluginV2 = {
  validateConfig,
  createTools({ config }) {
    const cfg = validateConfig(config);
    const ua = cfg.userAgent || defaultUa;

    async function resolveAccountHandle(signal: AbortSignal): Promise<string | undefined> {
      const saved = await call("kv.get", { key: "biliEyes.session" }, signal);
      if (saved.state === "found" && saved.value && typeof saved.value === "object" && !Array.isArray(saved.value)) {
        const handle = (saved.value as Record<string, unknown>).accountHandle;
        if (typeof handle === "string" && handle) return handle;
      }
      if (cfg.cookie) {
        const handle = await call("secretStore.bind", {
          account: "biliEyes",
          origin: "https://api.bilibili.com",
          secret: cfg.cookie,
        }, signal);
        await call("kv.set", { key: "biliEyes.session", value: { accountHandle: handle } }, signal);
        return handle;
      }
      return undefined;
    }

    async function fetchBiliJson(url: string, handle: string | undefined, signal: AbortSignal): Promise<Record<string, unknown>> {
      const res = await call("fetch", {
        url,
        method: "GET",
        headers: { accept: "application/json", "user-agent": ua, referer: "https://www.bilibili.com/" },
        ...(handle ? { credential: { kind: "pluginAccount" as const, handle } } : {}),
      }, makeTimeoutSignal(signal, 20000));
      signal.throwIfAborted();
      if (res.status < 200 || res.status >= 300) throw new Error(`B 站接口返回异常状态（HTTP ${res.status}）`);
      const parsed: unknown = JSON.parse(decodeUtf8(res.body));
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) throw new Error("B 站接口返回了无效 JSON");
      return parsed as Record<string, unknown>;
    }

    return [{
      name: "biliEyes",
      description: "Browse Bilibili videos, popular/ranking lists, search, video detail, danmaku hotspots, subtitles, comments, uploader videos and keyframes.",
      parameters: biliParameters,
      async execute(args, signal) {
        signal.throwIfAborted();
        for (const key of Object.keys(args)) {
          if (!allowedArgKeys.has(key)) throw new Error(`biliEyes 不接受字段 ${key}`);
        }
        const action = args.action;
        if (typeof action !== "string" || !allActions.includes(action as (typeof allActions)[number])) {
          throw new Error("无效的 B 站冲浪操作 action");
        }
        const handle = await resolveAccountHandle(signal);

        if (action === "status") {
          const nav = await fetchBiliJson("https://api.bilibili.com/x/web-interface/nav", handle, signal);
          const data = (nav.data && typeof nav.data === "object" ? nav.data : {}) as Record<string, unknown>;
          const isLogin = data.isLogin === true;
          const payload: JsonObject = isLogin
            ? { phase: "ready", account: { mid: typeof data.mid === "number" ? data.mid : 0, name: typeof data.uname === "string" ? data.uname : "" } }
            : { phase: handle ? "expired" : "guest" };
          return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
        }

        const count = readInt(args.count, "count", 1, 500, cfg.defaultCount);
        const page = readInt(args.page, "page", 1, 100, 1);

        if (action === "popular" || (action === "feed" && !handle)) {
          const json = await fetchBiliJson(`https://api.bilibili.com/x/web-interface/popular?pn=${page}&ps=${Math.min(count, 30)}`, handle, signal);
          const list = Array.isArray((json.data as { list?: unknown } | undefined)?.list) ? (json.data as { list: unknown[] }).list : [];
          const payload: JsonObject = { source: "popular", page, items: list.slice(0, count).map(normalizeVideoCard) };
          return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
        }

        if (action === "feed") {
          const json = await fetchBiliJson(`https://api.bilibili.com/x/web-interface/index/top/rcmd?ps=${Math.min(count, 30)}`, handle, signal);
          const list = Array.isArray((json.data as { item?: unknown } | undefined)?.item) ? (json.data as { item: unknown[] }).item : [];
          const payload: JsonObject = { source: "feed", items: list.slice(0, count).map(normalizeVideoCard) };
          return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
        }

        if (action === "ranking") {
          const rid = readInt(args.rid, "rid", 0, 1000, 0);
          const json = await fetchBiliJson(`https://api.bilibili.com/x/web-interface/ranking/v2?rid=${rid}&type=all`, handle, signal);
          const list = Array.isArray((json.data as { list?: unknown } | undefined)?.list) ? (json.data as { list: unknown[] }).list : [];
          const payload: JsonObject = { rid, items: list.slice(0, count).map(normalizeVideoCard) };
          return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
        }

        if (action === "search") {
          if (typeof args.keyword !== "string" || !args.keyword.trim() || args.keyword.trim().length > 200) {
            throw new Error("search 必须提供 1 到 200 字符的 keyword");
          }
          if (args.order !== undefined && typeof args.order !== "string") throw new Error("无效的搜索排序 order");
          const order = args.order ?? "totalrank";
          if (!searchOrders.has(order)) throw new Error("无效的搜索排序 order");
          const url = `https://api.bilibili.com/x/web-interface/search/type?search_type=video&keyword=${encodeURIComponent(args.keyword.trim())}&order=${order}&page=${page}&page_size=${Math.min(count, 30)}`;
          const json = await fetchBiliJson(url, handle, signal);
          const list = Array.isArray((json.data as { result?: unknown } | undefined)?.result) ? (json.data as { result: unknown[] }).result : [];
          const payload: JsonObject = { keyword: args.keyword.trim(), order, page, items: list.slice(0, count).map(normalizeVideoCard) };
          return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
        }

        if (action === "userVideos") {
          const mid = readInt(args.mid, "mid", 1, Number.MAX_SAFE_INTEGER);
          const json = await fetchBiliJson(`https://api.bilibili.com/x/space/arc/search?mid=${mid}&pn=${page}&ps=${Math.min(count, 30)}`, handle, signal);
          const vlist = Array.isArray((json.data as { list?: { vlist?: unknown } } | undefined)?.list?.vlist)
            ? (json.data as { list: { vlist: unknown[] } }).list.vlist
            : [];
          const payload: JsonObject = { mid, page, items: vlist.slice(0, count).map(normalizeVideoCard) };
          return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
        }

        // 以下動作需定位影片 bvid 或 aid（danmaku 允許僅提供 cid）
        const bvid = normalizeBvid(args.bvid);
        const aid = args.aid !== undefined ? readInt(args.aid, "aid", 1, Number.MAX_SAFE_INTEGER) : undefined;
        if (!bvid && !aid && !(action === "danmaku" && args.cid !== undefined)) {
          throw new Error(action === "danmaku" ? "danmaku 必须提供 bvid、aid 或 cid" : `${action} 必须提供 bvid 或 aid`);
        }

        const resolveView = async () => {
          const query = bvid ? `bvid=${encodeURIComponent(bvid)}` : `aid=${aid}`;
          const json = await fetchBiliJson(`https://api.bilibili.com/x/web-interface/view?${query}`, handle, signal);
          const data = (json.data && typeof json.data === "object" ? json.data : {}) as Record<string, unknown>;
          if (!data.bvid && !data.aid) throw new Error("未找到指定 B 站视频");
          return data;
        };

        if (action === "videoDetail") {
          const data = await resolveView();
          const pages = Array.isArray(data.pages) ? data.pages.slice(0, 50).map(p => {
            const pr = (p && typeof p === "object" ? p : {}) as Record<string, unknown>;
            return { page: typeof pr.page === "number" ? pr.page : 1, cid: typeof pr.cid === "number" ? pr.cid : 0, part: typeof pr.part === "string" ? pr.part : "" };
          }) : [];
          const payload: JsonObject = {
            ...normalizeVideoCard(data),
            cid: typeof data.cid === "number" ? data.cid : 0,
            desc: typeof data.desc === "string" ? data.desc.slice(0, 2000) : "",
            pages,
          };
          return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
        }

        if (action === "comments") {
          if (args.sort !== undefined && typeof args.sort !== "string") throw new Error("无效的评论排序 sort");
          const sort = args.sort ?? "like";
          if (!commentSorts.has(sort)) throw new Error("无效的评论排序 sort");
          const targetAid = aid ?? (await resolveView()).aid;
          if (typeof targetAid !== "number" || targetAid < 1) throw new Error("无法解析视频 aid");
          const mode = sort === "time" ? 2 : 3;
          const json = await fetchBiliJson(`https://api.bilibili.com/x/v2/reply/main?type=1&oid=${targetAid}&mode=${mode}&ps=${Math.min(count, 30)}`, handle, signal);
          const replies = Array.isArray((json.data as { replies?: unknown } | undefined)?.replies) ? (json.data as { replies: unknown[] }).replies : [];
          const items: JsonObject[] = replies.slice(0, count).map(r => {
            const rr = (r && typeof r === "object" ? r : {}) as Record<string, unknown>;
            const member = (rr.member && typeof rr.member === "object" ? rr.member : {}) as Record<string, unknown>;
            const contentObj = (rr.content && typeof rr.content === "object" ? rr.content : {}) as Record<string, unknown>;
            return {
              author: typeof member.uname === "string" ? member.uname : "",
              like: typeof rr.like === "number" ? rr.like : 0,
              message: typeof contentObj.message === "string" ? contentObj.message.slice(0, 1000) : "",
            };
          });
          const payload: JsonObject = { aid: targetAid, sort, items };
          return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
        }

        const resolveCid = async () => {
          if (args.cid !== undefined) return { cid: readInt(args.cid, "cid", 1, Number.MAX_SAFE_INTEGER), bvid: bvid ?? "", aid: aid ?? 0 };
          const view = await resolveView();
          const pageNumber = readInt(args.pageNumber, "pageNumber", 1, 200, 1);
          const pages = Array.isArray(view.pages) ? view.pages : [];
          const chosen = pages[pageNumber - 1] as Record<string, unknown> | undefined;
          const resolvedCid = typeof chosen?.cid === "number" ? chosen.cid : typeof view.cid === "number" ? view.cid : 0;
          if (!resolvedCid) throw new Error("无法解析视频 cid");
          const rawViewBvid = typeof view.bvid === "string" ? view.bvid.trim() : "";
          const safeBvid = strictBvidPattern.test(rawViewBvid) ? rawViewBvid : (bvid ?? "");
          return { cid: resolvedCid, bvid: safeBvid, aid: typeof view.aid === "number" ? view.aid : (aid ?? 0) };
        };

        if (action === "danmaku") {
          const { cid } = await resolveCid();
          const res = await call("fetch", {
            url: `https://comment.bilibili.com/${cid}.xml`,
            method: "GET",
            headers: { "user-agent": ua, referer: "https://www.bilibili.com/" },
          }, makeTimeoutSignal(signal, 20000));
          if (res.status < 200 || res.status >= 300) throw new Error(`拉取弹幕失败（HTTP ${res.status}）`);
          const bytes = Uint8Array.fromBase64(res.body);
          if (bytes.length > maxXmlBytes) throw new Error("弹幕数据超过安全大小上限");
          const xml = new TextDecoder("utf-8").decode(bytes);
          const limit = Math.min(count, cfg.maxDanmaku);
          const payload = parseDanmakuXml(xml, limit);
          payload.cid = cid;
          return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
        }

        if (action === "subtitle") {
          const { cid, bvid: resolvedBvid, aid: resolvedAid } = await resolveCid();
          const query = resolvedBvid ? `bvid=${encodeURIComponent(resolvedBvid)}&cid=${cid}` : `aid=${resolvedAid}&cid=${cid}`;
          const json = await fetchBiliJson(`https://api.bilibili.com/x/player/wbi/v2?${query}`, handle, signal);
          const subList = Array.isArray((json.data as { subtitle?: { subtitles?: unknown } } | undefined)?.subtitle?.subtitles)
            ? (json.data as { subtitle: { subtitles: Record<string, unknown>[] } }).subtitle.subtitles
            : [];
          if (args.preferredLan !== undefined && typeof args.preferredLan !== "string") {
            throw new Error("preferredLan 必须是字符串");
          }
          const preferredLan = typeof args.preferredLan === "string" ? args.preferredLan.trim().toLowerCase() : "";
          const chosen = (preferredLan ? subList.find(s => typeof s.lan === "string" && s.lan.toLowerCase() === preferredLan) : undefined) ?? subList[0];
          if (!chosen || typeof chosen.subtitle_url !== "string" || !chosen.subtitle_url) {
            const payload: JsonObject = { cid, availableTracks: subList.length, cues: [], formattedTranscript: "" };
            return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
          }
          const rawSubUrl = chosen.subtitle_url.startsWith("//") ? `https:${chosen.subtitle_url}` : chosen.subtitle_url;
          if (!isPublicHttpsUrl(rawSubUrl)) throw new Error("字幕地址不是有效的公开 HTTPS 链接");
          const subJson = await fetchBiliJson(rawSubUrl, undefined, signal);
          const body = Array.isArray(subJson.body) ? subJson.body.slice(0, 1000) : [];
          const cues: JsonObject[] = body.map(c => {
            const cr = (c && typeof c === "object" ? c : {}) as Record<string, unknown>;
            return {
              from: typeof cr.from === "number" ? cr.from : 0,
              to: typeof cr.to === "number" ? cr.to : 0,
              content: typeof cr.content === "string" ? cr.content : "",
            };
          });
          const payload: JsonObject = {
            cid,
            selectedTrack: typeof chosen.lan === "string" ? chosen.lan : "",
            cues,
            formattedTranscript: cues.map(c => `[${c.from}s] ${c.content}`).join("\n").slice(0, 40000),
          };
          return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
        }

        // watchFrames：以 fetch.stream 有界下載前 10 MiB 並透過 C1 ffmpeg 抽幀
        let { cid, bvid: resolvedBvid } = await resolveCid();
        if (!resolvedBvid && aid !== undefined) {
          const view = await resolveView();
          const candidate = typeof view.bvid === "string" ? view.bvid.trim() : "";
          if (strictBvidPattern.test(candidate)) resolvedBvid = candidate;
        }
        if (!strictBvidPattern.test(resolvedBvid)) throw new Error("watchFrames 需要有效的视频 bvid");
        const frameCount = readInt(args.frameCount, "frameCount", 1, 8, 4);
        let timestampsSec: number[];
        if (args.timestampsSec !== undefined) {
          if (!Array.isArray(args.timestampsSec) || args.timestampsSec.length === 0 || args.timestampsSec.length > 8
            || !args.timestampsSec.every(v => typeof v === "number" && Number.isFinite(v) && v >= 0 && v <= 7200)) {
            throw new Error("timestampsSec 必须是 1 到 8 个 0–7200 之间的秒数");
          }
          timestampsSec = args.timestampsSec as number[];
        } else {
          timestampsSec = Array.from({ length: frameCount }, (_, idx) => (idx + 1) * 5);
        }

        const playJson = await fetchBiliJson(
          `https://api.bilibili.com/x/player/playurl?bvid=${encodeURIComponent(resolvedBvid)}&cid=${cid}&qn=32&platform=html5&high_quality=1`,
          handle,
          signal,
        );
        const durl = Array.isArray((playJson.data as { durl?: unknown } | undefined)?.durl)
          ? (playJson.data as { durl: Record<string, unknown>[] }).durl
          : [];
        const streamUrl = typeof durl[0]?.url === "string" ? durl[0].url : "";
        if (!streamUrl || !isPublicHttpsUrl(streamUrl)) throw new Error("未能获取到有效的公开 HTTPS 视频流地址");

        const opened = await call("fetch.stream", {
          url: streamUrl,
          method: "GET",
          headers: { "user-agent": ua, referer: "https://www.bilibili.com/", range: `bytes=0-${maxStreamBytes - 1}` },
        }, makeTimeoutSignal(signal, 30000));
        if (opened.status < 200 || opened.status >= 300) {
          await call("fetch.close", { stream: opened.stream }, timeoutOnlySignal(3000)).catch(() => {});
          throw new Error(`下载视频流失败（HTTP ${opened.status}）`);
        }

        const runId = `${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 8)}`;
        const dirRel = `.biliEyes/frames/${resolvedBvid}`;
        const streamRel = `${dirRel}/${runId}Stream.mp4`;
        await call("fs.mkdir", { path: { root: "workspace", relative: dirRel }, recursive: true }, signal);

        let totalBytes = 0;
        let writtenFirst = false;
        const writeBase64Chunk = async (b64: string) => {
          for (let off = 0; off < b64.length; off += maxWriteChunkBase64) {
            const sub = b64.slice(off, Math.min(off + maxWriteChunkBase64, b64.length));
            await call("fs.write", {
              path: { root: "workspace", relative: streamRel },
              body: sub,
              mode: writtenFirst ? "append" : "exclusive",
            }, signal);
            writtenFirst = true;
          }
        };

        try {
          while (totalBytes < maxStreamBytes) {
            signal.throwIfAborted();
            const piece = await call("fetch.read", { stream: opened.stream }, signal);
            const rawB64 = piece.data ?? "";
            if (rawB64.length > 0) {
              const chunkBytes = base64ByteLength(rawB64);
              if (chunkBytes > 0) {
                const remain = maxStreamBytes - totalBytes;
                const toWrite = chunkBytes > remain ? truncateBase64ToBytes(rawB64, remain) : rawB64;
                const writtenBytes = Math.min(chunkBytes, remain);
                if (toWrite.length > 0) {
                  await writeBase64Chunk(toWrite);
                  totalBytes += writtenBytes;
                }
              }
            }
            if (piece.end || totalBytes >= maxStreamBytes) break;
          }
        } catch (err) {
          if (writtenFirst) {
            await call("fs.remove", { path: { root: "workspace", relative: streamRel }, recursive: false }, timeoutOnlySignal(3000)).catch(() => {});
          }
          throw err;
        } finally {
          await call("fetch.close", { stream: opened.stream }, timeoutOnlySignal(3000)).catch(() => {});
        }
        if (totalBytes === 0) throw new Error("视频流为空，无法截取关键帧");

        const framePaths: string[] = [];
        try {
          for (let i = 0; i < timestampsSec.length; i++) {
            signal.throwIfAborted();
            const sec = timestampsSec[i]!;
            const outRel = `${dirRel}/${runId}_frame_${i + 1}.jpg`;
            await call("ffmpeg", {
              operation: "run",
              inputs: [{ root: "workspace", relative: streamRel }],
              outputs: [{ root: "workspace", relative: outRel }],
              options: {
                steps: [
                  { method: "input", args: [streamRel] },
                  { method: "seekInput", args: [sec] },
                  { method: "frames", args: [1] },
                  { method: "output", args: [outRel] },
                ],
                operation: { method: "run", args: [] },
              },
            }, signal);
            framePaths.push(outRel);
          }
        } finally {
          await call("fs.remove", { path: { root: "workspace", relative: streamRel }, recursive: false }, timeoutOnlySignal(3000)).catch(() => {});
        }
        const payload: JsonObject = {
          bvid: resolvedBvid,
          cid,
          downloadedBytes: totalBytes,
          timestampsSec,
          frameWorkspacePaths: framePaths,
        };
        return { content: [{ type: "text", text: JSON.stringify(payload, null, 2) }], details: payload };
      },
    }];
  },
};

export default plugin;
