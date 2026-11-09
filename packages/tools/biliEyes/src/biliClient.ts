import { createHash } from "node:crypto";
import { biliRequest } from "./biliRequest";
import { loginStatus } from "./biliSession";
import { gunzipSync, inflateRawSync, inflateSync } from "node:zlib";
import type { FfmpegFactory, ToolFiles } from "@coda/tools-scaffold/runtime";
import type {
  BiliCommentSummary,
  BiliDanmakuAnalysis,
  BiliDanmakuEntry,
  BiliDanmakuHotspot,
  BiliEyesConfig,
  BiliPageItem,
  BiliSearchOrder,
  BiliSubtitleCue,
  BiliSubtitleResult,
  BiliSubtitleTrackInfo,
  BiliVideoCardItem,
  BiliVideoDetailResult,
  BiliWatchFramesResult,
} from "./biliTypes";

const biliApiBase = "https://api.bilibili.com";
const defaultUserAgent =
  "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const mixinKeyEncTab = [
  46, 47, 18, 2, 53, 8, 23, 32, 15, 50, 10, 31, 58, 3, 45, 35,
  27, 43, 5, 49, 33, 9, 42, 19, 29, 28, 14, 39, 12, 38, 41, 13,
  37, 48, 7, 16, 24, 55, 40, 61, 26, 17, 0, 1, 60, 51, 30, 4,
  22, 25, 54, 21, 56, 59, 6, 63, 57, 62, 11, 36, 20, 34, 44, 52,
];

const wbiCacheTtlMs = 30 * 60 * 1000;

type WbiCacheState = {
  imgKey: string;
  subKey: string;
  mixinKey: string;
  updatedAt: number;
};

type BiliApiEnvelope<T> = {
  code: number;
  message?: string;
  msg?: string;
  data?: T;
};

type RawViewData = {
  bvid: string;
  aid: number;
  cid: number;
  title: string;
  desc?: string;
  pubdate: number;
  duration: number;
  pic: string;
  tname?: string;
  copyright?: number;
  owner?: {
    mid: number;
    name: string;
    face: string;
  };
  stat?: {
    view: number;
    danmaku: number;
    reply: number;
    favorite: number;
    coin: number;
    share: number;
    like: number;
  };
  pages?: Array<{
    page: number;
    cid: number;
    part: string;
    duration: number;
  }>;
};

export function formatSeconds(seconds: number): string {
  const total = Math.max(0, Math.floor(Number.isFinite(seconds) ? seconds : 0));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const secs = total % 60;
  if (hours > 0) {
    return `${hours}:${String(minutes).padStart(2, "0")}:${String(secs).padStart(2, "0")}`;
  }
  return `${String(minutes).padStart(2, "0")}:${String(secs).padStart(2, "0")}`;
}

function stripHtmlTags(input: string): string {
  return input
    .replace(/<[^>]+>/g, "")
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, "\"")
    .replace(/&#39;/g, "'")
    .trim();
}

function normalizeHttpsUrl(rawUrl: string): string {
  if (!rawUrl) return "";
  if (rawUrl.startsWith("//")) return `https:${rawUrl}`;
  if (rawUrl.startsWith("http://")) return `https://${rawUrl.slice("http://".length)}`;
  return rawUrl;
}

function normalizeCookieHeader(rawCookie: string): string {
  const trimmed = rawCookie.trim();
  if (!trimmed) return "";
  if (trimmed.includes("=")) return trimmed;
  return `SESSDATA=${trimmed}`;
}

export function extractVideoTarget(bvidOrUrl?: string, aid?: number): { bvid?: string; aid?: number } {
  if (bvidOrUrl) {
    const bvMatch = bvidOrUrl.match(/BV[0-9A-Za-z]{10}/i);
    if (bvMatch) {
      const normalizedBv = `BV${bvMatch[0].slice(2)}`;
      return { bvid: normalizedBv, aid };
    }
    const avMatch = bvidOrUrl.match(/av(\d+)/i);
    if (avMatch?.[1]) {
      return { aid: Number(avMatch[1]) };
    }
    if (/^\d+$/.test(bvidOrUrl.trim())) {
      return { aid: Number(bvidOrUrl.trim()) };
    }
  }
  if (typeof aid === "number" && Number.isFinite(aid) && aid > 0) {
    return { aid: Math.floor(aid) };
  }
  return {};
}

function getMixinKey(rawKey: string): string {
  return mixinKeyEncTab
    .map(index => rawKey[index] ?? "")
    .join("")
    .slice(0, 32);
}

async function readLimitedBytes(response: Response, maxBytes: number, label: string, signal?: AbortSignal): Promise<Uint8Array> {
  if (!response.ok || Number(response.headers.get("content-length")) > maxBytes) {
    await response.body?.cancel();
    throw new Error(response.ok ? `${label}超过 ${maxBytes / 1024 / 1024} MiB 下载上限` : `${label}下载 HTTP ${response.status}`);
  }
  if (!response.body) throw new Error(`${label}响应为空`);
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    while (true) {
      signal?.throwIfAborted();
      const { done, value } = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > maxBytes) throw new Error(`${label}超过 ${maxBytes / 1024 / 1024} MiB 下载上限`);
      chunks.push(value);
    }
    if (!size) throw new Error(`${label}响应为空`);
    const bytes = new Uint8Array(size);
    let offset = 0;
    for (const chunk of chunks) {
      bytes.set(chunk, offset);
      offset += chunk.byteLength;
    }
    return bytes;
  } catch (error) {
    await reader.cancel().catch(() => {});
    throw error;
  } finally {
    reader.releaseLock();
  }
}

function requireApiSuccess(result: BiliApiEnvelope<unknown>, action: string): void {
  if (result.code !== 0) throw new Error(`${action}失败 (${result.code}): ${result.message ?? result.msg ?? "未知错误"}`);
}

function selectVideoPage(view: RawViewData, options: { cid?: number; pageNumber?: number }) {
  const pages = view.pages?.length ? view.pages : [{ page: 1, cid: view.cid, duration: view.duration }];
  const page = options.cid !== undefined
    ? pages.find(item => item.cid === options.cid)
    : pages.find(item => item.page === (options.pageNumber ?? 1));
  if (!page || (options.pageNumber !== undefined && page.page !== options.pageNumber)) {
    throw new Error("指定的分 P 或 cid 不属于该视频，或二者不匹配");
  }
  return page;
}

function decodeXmlEntities(text: string): string {
  return text
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, "\"")
    .replace(/&apos;/g, "'")
    .replace(/&#(\d+);/g, (fullMatch, decCode: string) => {
      void fullMatch;
      const code = Number(decCode);
      return Number.isFinite(code) ? String.fromCodePoint(code) : "";
    });
}

function decodeDanmakuBuffer(buffer: Buffer): string {
  const utf8Preview = buffer.subarray(0, Math.min(128, buffer.length)).toString("utf8");
  if (utf8Preview.includes("<?xml") || utf8Preview.includes("<i>")) {
    return buffer.toString("utf8");
  }
  if (buffer.length >= 2 && buffer[0] === 0x1f && buffer[1] === 0x8b) {
    return gunzipSync(buffer).toString("utf8");
  }
  try {
    return inflateRawSync(buffer).toString("utf8");
  } catch {
    try {
      return inflateSync(buffer).toString("utf8");
    } catch {
      return buffer.toString("utf8");
    }
  }
}

function parseDanmakuXml(xml: string): BiliDanmakuEntry[] {
  const entries: BiliDanmakuEntry[] = [];
  const regex = /<d p="([^"]+)">([\s\S]*?)<\/d>/g;
  let match: RegExpExecArray | null = regex.exec(xml);
  while (match !== null) {
    const attrPart = match[1] ?? "";
    const rawContent = match[2] ?? "";
    const parts = attrPart.split(",");
    const time = parseFloat(parts[0] ?? "0") || 0;
    const text = decodeXmlEntities(rawContent).trim();
    if (text) {
      entries.push({
        time: Math.round(time * 100) / 100,
        timeFormatted: formatSeconds(time),
        mode: parseInt(parts[1] ?? "1", 10) || 1,
        size: parseInt(parts[2] ?? "25", 10) || 25,
        color: parseInt(parts[3] ?? "16777215", 10) || 16777215,
        timestamp: parseInt(parts[4] ?? "0", 10) || 0,
        uidHash: parts[6] ?? "",
        dmid: parts[7] ?? "",
        text,
      });
    }
    match = regex.exec(xml);
  }
  entries.sort((first, second) => first.time - second.time);
  return entries;
}

function mapRawVideoCard(raw: Record<string, unknown>): BiliVideoCardItem {
  const owner = (raw.owner as Record<string, unknown> | undefined) ?? {};
  const stat = (raw.stat as Record<string, unknown> | undefined) ?? {};
  const rcmdReasonObj = (raw.rcmd_reason as Record<string, unknown> | undefined) ?? {};

  const bvid = String(raw.bvid ?? "");
  const aid = Number(raw.aid ?? raw.id ?? 0);
  const rawTitle = String(raw.title ?? "");
  const author = String(owner.name ?? raw.author ?? "");
  const mid = Number(owner.mid ?? raw.mid ?? 0);
  const duration = ((raw.duration ?? raw.length) as number | string | undefined) ?? 0;
  const view = Number(stat.view ?? raw.play ?? 0);
  const danmaku = Number(stat.danmaku ?? raw.video_review ?? raw.dm ?? 0);
  const rawLike = stat.like ?? raw.like;
  const like = rawLike === undefined || rawLike === null ? null : Number(rawLike);
  const pubdate = Number(raw.pubdate ?? raw.created ?? 0);
  const pic = normalizeHttpsUrl(String(raw.pic ?? ""));
  const desc = raw.desc ? String(raw.desc) : (raw.description ? String(raw.description) : undefined);
  const rcmdReason = rcmdReasonObj.content ? String(rcmdReasonObj.content) : undefined;

  return {
    bvid,
    aid,
    title: stripHtmlTags(rawTitle),
    author,
    mid,
    duration,
    view,
    danmaku,
    like,
    pubdate,
    pic,
    ...(desc ? { desc } : {}),
    ...(rcmdReason ? { rcmdReason } : {}),
  };
}

function mapRawReply(reply: Record<string, unknown>): BiliCommentSummary {
  const member = (reply.member as Record<string, unknown> | undefined) ?? {};
  const contentObj = (reply.content as Record<string, unknown> | undefined) ?? {};
  const nestedReplies = Array.isArray(reply.replies) ? (reply.replies as Array<Record<string, unknown>>) : [];

  const subReplies = nestedReplies.slice(0, 3).map(sub => {
    const subMember = (sub.member as Record<string, unknown> | undefined) ?? {};
    const subContent = (sub.content as Record<string, unknown> | undefined) ?? {};
    return {
      user: String(subMember.uname ?? "未知用户"),
      like: Number(sub.like ?? 0),
      content: String(subContent.message ?? ""),
    };
  });

  return {
    rpid: (reply.rpid_str as string | undefined) ?? Number(reply.rpid ?? 0),
    user: String(member.uname ?? "未知用户"),
    mid: Number(member.mid ?? 0),
    like: Number(reply.like ?? 0),
    rcount: Number(reply.rcount ?? 0),
    ctime: Number(reply.ctime ?? 0),
    content: String(contentObj.message ?? ""),
    ...(subReplies.length > 0 ? { subReplies } : {}),
  };
}

export class BiliClient {
  private readonly config: BiliEyesConfig;
  private wbiCache: WbiCacheState | null = null;

  constructor(config: BiliEyesConfig) {
    this.config = config;
  }

  private buildHeaders(includeCookie = true, extraHeaders?: Record<string, string>): Record<string, string> {
    const headers: Record<string, string> = {
      "User-Agent": this.config.userAgent.trim() || defaultUserAgent,
      "Referer": "https://www.bilibili.com/",
      "Origin": "https://www.bilibili.com",
      "Accept": "application/json, text/plain, */*",
      "Accept-Language": "zh-CN,zh;q=0.9,en;q=0.8",
      ...extraHeaders,
    };
    if (includeCookie) {
      const cookieHeader = normalizeCookieHeader(this.config.cookie);
      if (cookieHeader) {
        headers.Cookie = cookieHeader;
      }
    }
    return headers;
  }

  private async requestJson<T>(
    pathOrUrl: string,
    params?: Record<string, string | number | undefined>,
    options?: { includeCookie?: boolean; signal?: AbortSignal },
  ): Promise<BiliApiEnvelope<T>> {
    const url = new URL(pathOrUrl.startsWith("http") ? pathOrUrl : `${biliApiBase}${pathOrUrl}`);
    if (params) {
      for (const [key, value] of Object.entries(params)) {
        if (value !== undefined && value !== "") {
          url.searchParams.set(key, String(value));
        }
      }
    }
    const response = await biliRequest(url.toString(), {
      method: "GET",
      headers: this.buildHeaders(options?.includeCookie ?? true),
      signal: options?.signal,
    });
    if (!response.ok) {
      throw new Error(`Bilibili HTTP ${response.status}: ${url.pathname}`);
    }
    return (await response.json()) as BiliApiEnvelope<T>;
  }

  private async ensureWbiMixinKey(signal?: AbortSignal): Promise<string> {
    if (this.wbiCache && Date.now() - this.wbiCache.updatedAt < wbiCacheTtlMs) {
      return this.wbiCache.mixinKey;
    }

    const navRes = await this.requestJson<{
      wbi_img?: {
        img_url?: string;
        sub_url?: string;
      };
    }>("/x/web-interface/nav", undefined, { includeCookie: true, signal });

    const imgUrl = navRes.data?.wbi_img?.img_url ?? "";
    const subUrl = navRes.data?.wbi_img?.sub_url ?? "";
    const imgKey = imgUrl.split("/").pop()?.split(".")[0] ?? "";
    const subKey = subUrl.split("/").pop()?.split(".")[0] ?? "";
    if (!imgKey || !subKey) {
      throw new Error("无法从 Bilibili nav 接口提取 WBI 密钥");
    }

    const mixinKey = getMixinKey(imgKey + subKey);
    this.wbiCache = {
      imgKey,
      subKey,
      mixinKey,
      updatedAt: Date.now(),
    };
    return mixinKey;
  }

  public async signWbiParams(
    params: Record<string, string | number>,
    signal?: AbortSignal,
  ): Promise<Record<string, string>> {
    const mixinKey = await this.ensureWbiMixinKey(signal);
    const wts = Math.floor(Date.now() / 1000);
    const signedInput: Record<string, string> = {};
    for (const [key, value] of Object.entries(params)) {
      signedInput[key] = String(value).replace(/[!'()*]/g, "");
    }
    signedInput.wts = String(wts);

    const sortedQuery = Object.keys(signedInput)
      .sort()
      .map(key => `${encodeURIComponent(key)}=${encodeURIComponent(signedInput[key] ?? "")}`)
      .join("&");

    const wRid = createHash("md5")
      .update(sortedQuery + mixinKey)
      .digest("hex");

    return {
      ...signedInput,
      w_rid: wRid,
    };
  }

  public async getFeed(count?: number, signal?: AbortSignal): Promise<{
    source: "personalizedFeed" | "popularFallback";
    authenticated: boolean;
    items: BiliVideoCardItem[];
  }> {
    const limit = Math.min(Math.max(count ?? this.config.defaultCount, 1), 30);
    let hasCookie = false;

    if (this.config.cookie.trim()) {
      try {
        hasCookie = (await loginStatus(this.config.cookie, this.config.userAgent, signal)).phase === "ready";
        if (hasCookie) {
          const signedParams = await this.signWbiParams({
            ps: Math.min(limit, 20),
            fresh_type: 4,
            feed_version: "V8",
          }, signal);
          const res = await this.requestJson<{ item?: Array<Record<string, unknown>> }>(
            "/x/web-interface/wbi/index/top/feed/rcmd",
            signedParams,
            { includeCookie: true, signal },
          );
          const rawItems = res.data?.item ?? [];
          if (res.code === 0 && rawItems.length > 0) {
            const items = rawItems
              .filter(item => Boolean(item.bvid))
              .slice(0, limit)
              .map(mapRawVideoCard);
            if (items.length > 0) {
              return {
                source: "personalizedFeed",
                authenticated: true,
                items,
              };
            }
          }
        }
      } catch {
        signal?.throwIfAborted();
        // 个性化推荐流请求失败时自动回退到全站热门
      }
    }

    const popular = await this.getPopular(1, limit, signal);
    return {
      source: "popularFallback",
      authenticated: hasCookie,
      items: popular.items,
    };
  }

  public async getPopular(
    page = 1,
    count?: number,
    signal?: AbortSignal,
  ): Promise<{ page: number; noMore: boolean; items: BiliVideoCardItem[] }> {
    const limit = Math.min(Math.max(count ?? this.config.defaultCount, 1), 30);
    const res = await this.requestJson<{
      list?: Array<Record<string, unknown>>;
      no_more?: boolean;
    }>("/x/web-interface/popular", { pn: Math.max(1, page), ps: limit }, { signal });

    if (res.code !== 0) {
      throw new Error(`获取热门视频失败 (${res.code}): ${res.message ?? res.msg ?? "未知错误"}`);
    }

    const list = res.data?.list ?? [];
    return {
      page: Math.max(1, page),
      noMore: Boolean(res.data?.no_more),
      items: list.slice(0, limit).map(mapRawVideoCard),
    };
  }

  public async getRanking(
    rid = 0,
    count?: number,
    signal?: AbortSignal,
  ): Promise<{ rid: number; note?: string; items: BiliVideoCardItem[] }> {
    const limit = Math.min(Math.max(count ?? this.config.defaultCount, 1), 50);
    const res = await this.requestJson<{
      note?: string;
      list?: Array<Record<string, unknown>>;
    }>("/x/web-interface/ranking/v2", { rid, type: "all" }, { signal });

    if (res.code !== 0) {
      throw new Error(`获取排行榜失败 (${res.code}): ${res.message ?? res.msg ?? "未知错误"}`);
    }

    const list = res.data?.list ?? [];
    return {
      rid,
      ...(res.data?.note ? { note: res.data.note } : {}),
      items: list.slice(0, limit).map(mapRawVideoCard),
    };
  }

  public async searchVideos(
    options: {
      keyword: string;
      page?: number;
      count?: number;
      order?: BiliSearchOrder;
    },
    signal?: AbortSignal,
  ): Promise<{
    keyword: string;
    page: number;
    order: BiliSearchOrder;
    totalResults: number;
    items: BiliVideoCardItem[];
  }> {
    const keyword = options.keyword.trim();
    if (!keyword) {
      throw new Error("search 需要提供非空的 keyword");
    }
    const page = Math.max(1, options.page ?? 1);
    const limit = Math.min(Math.max(options.count ?? this.config.defaultCount, 1), 30);
    const order: BiliSearchOrder = options.order ?? "totalrank";

    const signedParams = await this.signWbiParams({
      search_type: "video",
      keyword,
      page,
      page_size: limit,
      order,
    }, signal);

    let res = await this.requestJson<{
      numResults?: number;
      result?: Array<Record<string, unknown>>;
    }>("/x/web-interface/wbi/search/type", signedParams, { includeCookie: true, signal });

    if (res.code === -412 && normalizeCookieHeader(this.config.cookie)) {
      res = await this.requestJson<{
        numResults?: number;
        result?: Array<Record<string, unknown>>;
      }>("/x/web-interface/wbi/search/type", signedParams, { includeCookie: false, signal });
    }

    if (res.code !== 0) {
      throw new Error(`搜索视频失败 (${res.code}): ${res.message ?? res.msg ?? "未知错误"}`);
    }

    const results = (res.data?.result ?? [])
      .filter(item => !item.type || item.type === "video")
      .slice(0, limit)
      .map(mapRawVideoCard);

    return {
      keyword,
      page,
      order,
      totalResults: Number(res.data?.numResults ?? results.length),
      items: results,
    };
  }

  private async fetchRawView(
    target: { bvid?: string; aid?: number },
    signal?: AbortSignal,
  ): Promise<RawViewData> {
    if (!target.bvid && !target.aid) {
      throw new Error("需要提供有效的 bvid（如 BV1xx... 或视频链接）或 aid");
    }
    const query: Record<string, string | number | undefined> = target.bvid
      ? { bvid: target.bvid }
      : { aid: target.aid };

    const res = await this.requestJson<RawViewData>("/x/web-interface/view", query, { signal });
    if (res.code !== 0 || !res.data) {
      throw new Error(`获取视频详情失败 (${res.code}): ${res.message ?? res.msg ?? "未知错误"}`);
    }
    return res.data;
  }

  public async getVideoDetail(
    options: { bvid?: string; aid?: number; pageNumber?: number },
    signal?: AbortSignal,
  ): Promise<BiliVideoDetailResult> {
    const target = extractVideoTarget(options.bvid, options.aid);
    const view = await this.fetchRawView(target, signal);

    const pages: BiliPageItem[] = (view.pages ?? []).map(p => ({
      page: p.page,
      cid: p.cid,
      part: p.part,
      duration: p.duration,
    }));

    const requestedPage = Math.max(1, options.pageNumber ?? 1);
    const matchedPage = pages.find(p => p.page === requestedPage) ?? pages[0];
    const resolvedCid = matchedPage?.cid ?? view.cid;

    const [tagsRes, repliesRes] = await Promise.allSettled([
      this.requestJson<Array<{ tag_name?: string }>>(
        "/x/tag/archive/tags",
        { bvid: view.bvid, aid: view.aid },
        { signal },
      ),
      this.requestJson<{
        top_replies?: Array<Record<string, unknown>>;
        replies?: Array<Record<string, unknown>>;
      }>(
        "/x/v2/reply/main",
        { type: 1, oid: view.aid, mode: 3, ps: 5 },
        { signal },
      ),
    ]);

    const tags: string[] =
      tagsRes.status === "fulfilled" && Array.isArray(tagsRes.value.data)
        ? tagsRes.value.data
            .map(item => String(item.tag_name ?? "").trim())
            .filter(Boolean)
        : [];

    const topComments: BiliCommentSummary[] = [];
    if (repliesRes.status === "fulfilled" && repliesRes.value.code === 0 && repliesRes.value.data) {
      const topList = repliesRes.value.data.top_replies ?? [];
      const normalList = repliesRes.value.data.replies ?? [];
      for (const item of [...topList, ...normalList].slice(0, 6)) {
        topComments.push(mapRawReply(item));
      }
    }

    return {
      bvid: view.bvid,
      aid: view.aid,
      cid: resolvedCid,
      pageNumber: matchedPage?.page ?? 1,
      title: view.title,
      desc: view.desc ?? "",
      pubdate: view.pubdate,
      duration: view.duration,
      pic: normalizeHttpsUrl(view.pic),
      tname: view.tname ?? "",
      copyright: view.copyright ?? 1,
      owner: {
        mid: view.owner?.mid ?? 0,
        name: view.owner?.name ?? "",
        face: normalizeHttpsUrl(view.owner?.face ?? ""),
      },
      stat: {
        view: view.stat?.view ?? 0,
        danmaku: view.stat?.danmaku ?? 0,
        reply: view.stat?.reply ?? 0,
        favorite: view.stat?.favorite ?? 0,
        coin: view.stat?.coin ?? 0,
        share: view.stat?.share ?? 0,
        like: view.stat?.like ?? 0,
      },
      pages,
      tags,
      topComments,
    };
  }

  public async getDanmaku(
    options: {
      bvid?: string;
      aid?: number;
      cid?: number;
      pageNumber?: number;
      maxCount?: number;
    },
    signal?: AbortSignal,
  ): Promise<BiliDanmakuAnalysis> {
    let cid = options.cid;
    if (!cid || options.bvid || options.aid || options.pageNumber !== undefined) {
      const target = extractVideoTarget(options.bvid, options.aid);
      const view = await this.fetchRawView(target, signal);
      cid = selectVideoPage(view, options).cid;
    }

    const dmUrls = [
      `https://api.bilibili.com/x/v1/dm/list.so?oid=${cid}`,
      `https://comment.bilibili.com/${cid}.xml`,
    ];

    let xmlText = "";
    let lastError: Error | null = null;
    for (const dmUrl of dmUrls) {
      try {
        const res = await biliRequest(dmUrl, {
          headers: this.buildHeaders(true),
          signal,
        });
        if (!res.ok) {
          throw new Error(`HTTP ${res.status}`);
        }
        const arrayBuf = await res.arrayBuffer();
        const decoded = decodeDanmakuBuffer(Buffer.from(arrayBuf)).trim();
        if (!/^(?:<\?xml[^>]*\?>\s*)?<i(?:\s[^>]*)?(?:\/>|>[\s\S]*<\/i>)$/.test(decoded)) {
          throw new Error("弹幕接口未返回有效 XML，可能被风控拦截");
        }
        xmlText = decoded;
        break;
      } catch (err) {
        signal?.throwIfAborted();
        lastError = err instanceof Error ? err : new Error(String(err));
      }
    }

    if (!xmlText) {
      throw new Error(`获取弹幕失败 (cid=${cid}): ${lastError?.message ?? "响应为空"}`);
    }

    const allEntries = parseDanmakuXml(xmlText);
    const totalCount = allEntries.length;
    const maxSample = Math.min(Math.max(options.maxCount ?? this.config.maxDanmaku, 1), 500);

    // 统计 15 秒窗口的弹幕密度高能时刻
    const bucketSize = 15;
    const buckets = new Map<number, BiliDanmakuEntry[]>();
    for (const entry of allEntries) {
      const bucketStart = Math.floor(entry.time / bucketSize) * bucketSize;
      const list = buckets.get(bucketStart);
      if (list) {
        list.push(entry);
      } else {
        buckets.set(bucketStart, [entry]);
      }
    }

    const hotspots: BiliDanmakuHotspot[] = Array.from(buckets.entries())
      .map(([startTime, list]) => ({
        startTime,
        endTime: startTime + bucketSize,
        rangeFormatted: `${formatSeconds(startTime)}-${formatSeconds(startTime + bucketSize)}`,
        count: list.length,
        sampleTexts: Array.from(new Set(list.map(item => item.text))).slice(0, 6),
      }))
      .sort((first, second) => second.count - first.count)
      .slice(0, 6)
      .sort((first, second) => first.startTime - second.startTime);

    // 统计高频弹幕短语
    const phraseMap = new Map<string, { count: number; firstTime: number }>();
    for (const entry of allEntries) {
      const normalized = entry.text.trim();
      if (!normalized) continue;
      const existing = phraseMap.get(normalized);
      if (existing) {
        existing.count += 1;
      } else {
        phraseMap.set(normalized, { count: 1, firstTime: entry.time });
      }
    }

    const topPhrases = Array.from(phraseMap.entries())
      .filter(pair => pair[1].count >= 2)
      .sort((first, second) => second[1].count - first[1].count)
      .slice(0, 12)
      .map(([text, stats]) => ({
        text,
        count: stats.count,
        firstTimeFormatted: formatSeconds(stats.firstTime),
      }));

    // 均匀采样代表性弹幕
    let sampledItems: BiliDanmakuEntry[] = [];
    if (totalCount <= maxSample) {
      sampledItems = allEntries;
    } else {
      const step = totalCount / maxSample;
      for (let idx = 0; idx < maxSample; idx++) {
        const picked = allEntries[Math.min(totalCount - 1, Math.floor(idx * step))];
        if (picked) {
          sampledItems.push(picked);
        }
      }
    }

    return {
      cid,
      totalCount,
      sampledCount: sampledItems.length,
      hotspots,
      topPhrases,
      items: sampledItems,
    };
  }

  public async getSubtitle(
    options: {
      bvid?: string;
      aid?: number;
      cid?: number;
      pageNumber?: number;
      preferredLan?: string;
    },
    signal?: AbortSignal,
  ): Promise<BiliSubtitleResult> {
    const target = extractVideoTarget(options.bvid, options.aid);
    const view = await this.fetchRawView(target, signal);
    const { cid } = selectVideoPage(view, options);

    type RawSubtitleTrack = {
      lan?: string;
      lan_doc?: string;
      ai_status?: number;
      ai_type?: number;
      subtitle_url?: string;
      subtitle_url_v2?: string;
    };

    let rawSubtitles: RawSubtitleTrack[] = [];

    try {
      const signed = await this.signWbiParams({
        bvid: view.bvid,
        aid: view.aid,
        cid,
      }, signal);
      const wbiRes = await this.requestJson<{
        subtitle?: { subtitles?: RawSubtitleTrack[] };
      }>("/x/player/wbi/v2", signed, { includeCookie: true, signal });
      requireApiSuccess(wbiRes, "获取 WBI 字幕轨道");
      rawSubtitles = wbiRes.data?.subtitle?.subtitles ?? [];
    } catch {
      signal?.throwIfAborted();
    }

    if (rawSubtitles.length === 0) {
      const fallbackRes = await this.requestJson<{
        subtitle?: { subtitles?: RawSubtitleTrack[] };
      }>("/x/player/v2", { bvid: view.bvid, aid: view.aid, cid }, { includeCookie: true, signal });
      requireApiSuccess(fallbackRes, "获取字幕轨道");
      rawSubtitles = fallbackRes.data?.subtitle?.subtitles ?? [];
    }

    const availableTracks: BiliSubtitleTrackInfo[] = rawSubtitles
      .map(track => ({
        lan: String(track.lan ?? ""),
        lanDoc: String(track.lan_doc ?? ""),
        aiStatus: Number(track.ai_status ?? 0),
        aiType: Number(track.ai_type ?? 0),
        subtitleUrl: normalizeHttpsUrl(String(track.subtitle_url || track.subtitle_url_v2 || "")),
      }))
      .filter(track => Boolean(track.subtitleUrl));

    if (availableTracks.length === 0) {
      return {
        bvid: view.bvid,
        aid: view.aid,
        cid,
        title: view.title,
        availableTracks: [],
        selectedTrack: null,
        totalCues: 0,
        cues: [],
        formattedTranscript: "",
        note: normalizeCookieHeader(this.config.cookie)
          ? "该视频未提供 CC 字幕或 AI 字幕。"
          : "未获取到字幕轨道（B 站 AI 字幕通常需要配置登录 Cookie SESSDATA 后才返回）。",
      };
    }

    const preferredTrack =
      (options.preferredLan
        ? availableTracks.find(t => t.lan === options.preferredLan)
        : undefined) ??
      availableTracks.find(t => t.lan.includes("zh")) ??
      availableTracks[0] ??
      null;

    if (!preferredTrack) {
      return {
        bvid: view.bvid,
        aid: view.aid,
        cid,
        title: view.title,
        availableTracks,
        selectedTrack: null,
        totalCues: 0,
        cues: [],
        formattedTranscript: "",
      };
    }

    const subResp = await biliRequest(preferredTrack.subtitleUrl, {
      headers: this.buildHeaders(false),
      signal,
    });
    if (!subResp.ok) {
      throw new Error(`下载字幕 JSON 失败: HTTP ${subResp.status}`);
    }

    const subJson = (await subResp.json()) as {
      body?: Array<{ from: number; to: number; content: string }>;
    } | null;
    if (!subJson || !Array.isArray(subJson.body) || subJson.body.some(item => !item ||
      typeof item.from !== "number" || !Number.isFinite(item.from) || item.from < 0 ||
      typeof item.to !== "number" || !Number.isFinite(item.to) || item.to < item.from || typeof item.content !== "string")) {
      throw new Error("字幕 JSON 格式无效，未返回合法的字幕内容数组");
    }

    const cues: BiliSubtitleCue[] = subJson.body
      .map(item => {
        const from = item.from;
        const to = item.to;
        const content = item.content.trim();
        return {
          from,
          to,
          fromFormatted: formatSeconds(from),
          toFormatted: formatSeconds(to),
          content,
        };
      })
      .filter(item => Boolean(item.content));

    const formattedTranscript = cues
      .map(cue => `[${cue.fromFormatted}] ${cue.content}`)
      .join("\n");

    return {
      bvid: view.bvid,
      aid: view.aid,
      cid,
      title: view.title,
      availableTracks,
      selectedTrack: preferredTrack,
      totalCues: cues.length,
      cues,
      formattedTranscript,
    };
  }

  public async getComments(
    options: {
      bvid?: string;
      aid?: number;
      sort?: "time" | "like" | "reply";
      page?: number;
      count?: number;
    },
    signal?: AbortSignal,
  ): Promise<{
    bvid?: string;
    aid: number;
    page: number;
    sort: string;
    totalCount: number;
    topComments: BiliCommentSummary[];
    comments: BiliCommentSummary[];
  }> {
    const target = extractVideoTarget(options.bvid, options.aid);
    let aid = target.aid;
    let bvid = target.bvid;

    if (!aid) {
      const view = await this.fetchRawView(target, signal);
      aid = view.aid;
      bvid = view.bvid;
    }

    const sortMode = options.sort ?? "like";
    const sortNum = sortMode === "time" ? 0 : sortMode === "reply" ? 2 : 1;
    const page = Math.max(1, options.page ?? 1);
    const pageSize = Math.min(Math.max(options.count ?? this.config.defaultCount, 1), 20);

    const res = await this.requestJson<{
      page?: { count?: number };
      upper?: { top?: Record<string, unknown> };
      top_replies?: Array<Record<string, unknown>>;
      replies?: Array<Record<string, unknown>>;
    }>(
      "/x/v2/reply",
      {
        type: 1,
        oid: aid,
        sort: sortNum,
        pn: page,
        ps: pageSize,
      },
      { signal },
    );

    if (res.code !== 0) {
      throw new Error(`获取评论失败 (${res.code}): ${res.message ?? res.msg ?? "未知错误"}`);
    }

    const rawTopList: Array<Record<string, unknown>> = [];
    if (res.data?.upper?.top) {
      rawTopList.push(res.data.upper.top);
    }
    if (Array.isArray(res.data?.top_replies)) {
      rawTopList.push(...res.data.top_replies);
    }

    const topComments = rawTopList.map(mapRawReply);
    const comments = (res.data?.replies ?? []).slice(0, pageSize).map(mapRawReply);

    return {
      ...(bvid ? { bvid } : {}),
      aid,
      page,
      sort: sortMode,
      totalCount: Number(res.data?.page?.count ?? comments.length),
      topComments,
      comments,
    };
  }

  public async getUserVideos(
    options: {
      mid: number;
      page?: number;
      count?: number;
      order?: "pubdate" | "click" | "stow";
      keyword?: string;
    },
    signal?: AbortSignal,
  ): Promise<{
    mid: number;
    page: number;
    order: string;
    totalCount: number;
    items: BiliVideoCardItem[];
  }> {
    if (!Number.isFinite(options.mid) || options.mid <= 0) {
      throw new Error("userVideos 需要提供有效的 UP 主 mid");
    }

    const page = Math.max(1, options.page ?? 1);
    const limit = Math.min(Math.max(options.count ?? this.config.defaultCount, 1), 30);
    const order = options.order ?? "pubdate";

    const signed = await this.signWbiParams({
      mid: Math.floor(options.mid),
      pn: page,
      ps: limit,
      order,
      tid: 0,
      ...(options.keyword?.trim() ? { keyword: options.keyword.trim() } : {}),
    }, signal);

    const res = await this.requestJson<{
      list?: {
        vlist?: Array<Record<string, unknown>>;
      };
      page?: {
        count?: number;
      };
    }>("/x/space/wbi/arc/search", signed, { includeCookie: true, signal });

    if (res.code !== 0) {
      throw new Error(`获取 UP 主视频列表失败 (${res.code}): ${res.message ?? res.msg ?? "未知错误"}`);
    }

    const vlist = res.data?.list?.vlist ?? [];
    return {
      mid: Math.floor(options.mid),
      page,
      order,
      totalCount: Number(res.data?.page?.count ?? vlist.length),
      items: vlist.slice(0, limit).map(mapRawVideoCard),
    };
  }

  public async watchFrames(
    options: {
      bvid?: string;
      aid?: number;
      cid?: number;
      pageNumber?: number;
      timestampsSec?: number[];
      frameCount?: number;
    },
    files: ToolFiles,
    getFfmpeg: (signal?: AbortSignal) => Promise<FfmpegFactory>,
    signal?: AbortSignal,
  ): Promise<BiliWatchFramesResult> {
    const target = extractVideoTarget(options.bvid, options.aid);
    const view = await this.fetchRawView(target, signal);
    const { cid, duration } = selectVideoPage(view, options);
    if (!Number.isFinite(duration) || duration <= 0) throw new Error("视频分 P 时长无效");
    const count = Math.min(Math.max(options.frameCount ?? 4, 1), 8);
    if (options.frameCount !== undefined && (options.timestampsSec?.length ?? 0) > options.frameCount) {
      throw new Error("frameCount 不能小于指定时间点的数量");
    }
    const timestamps = options.timestampsSec?.length
      ? [...options.timestampsSec]
      : Array.from({ length: count }, (_, index) => ((index + 1) / (count + 1)) * Math.min(duration, 45));
    if (timestamps.some(sec => !Number.isFinite(sec) || sec < 0 || sec >= duration)) {
      throw new Error(`截帧时间必须在 0 秒至 ${duration} 秒之间（不含结束时间）`);
    }

    const frameDir = `.biliEyes/frames/${view.bvid}`;
    const runId = crypto.randomUUID().replaceAll("-", "");
    await files.mkdir(frameDir, true);
    let coverWorkspacePath: string | null = null;
    let coverError = "视频未提供封面地址";
    const coverUrl = normalizeHttpsUrl(view.pic);
    if (coverUrl) {
      try {
        const coverResp = await biliRequest(coverUrl, { headers: this.buildHeaders(false), signal });
        const coverBytes = await readLimitedBytes(coverResp, 5 * 1024 * 1024, "视频封面", signal);
        const ext = new URL(coverUrl).pathname.endsWith(".png") ? "png" : "jpg";
        const coverFile = `${frameDir}/${runId}Cover.${ext}`;
        await files.writeFile(coverFile, coverBytes);
        try {
          if (!await files.detectImageMimeType(coverFile, true)) throw new Error("封面接口未返回有效图片");
        } catch (error) {
          await files.remove(coverFile);
          throw error;
        }
        coverWorkspacePath = coverFile;
      } catch (error) {
        signal?.throwIfAborted();
        coverError = error instanceof Error ? error.message : String(error);
      }
    }

    const tempVideoPath = `${frameDir}/${runId}Stream.mp4`;
    let tempVideoWritten = false;
    const frameWorkspacePaths: string[] = [];
    const extractedTimestamps: number[] = [];
    const frameErrors: string[] = [];
    try {
      const playRes = await this.requestJson<{
        durl?: Array<{ url?: string; size?: number }>;
        dash?: { video?: Array<{ baseUrl?: string; base_url?: string }> };
      }>("/x/player/playurl", {
        bvid: view.bvid,
        avid: view.aid,
        cid,
        qn: 32,
        fnval: 1,
        fnver: 0,
        fourk: 0,
        platform: "html5",
        high_quality: 0,
      }, { includeCookie: true, signal });
      requireApiSuccess(playRes, "获取视频流");
      const streamUrl = playRes.data?.durl?.[0]?.url ?? playRes.data?.dash?.video?.[0]?.baseUrl ??
        playRes.data?.dash?.video?.[0]?.base_url;
      if (!streamUrl) throw new Error("未获取到可用视频流地址");

      const maxDownloadBytes = 10 * 1024 * 1024;
      const streamResp = await biliRequest(normalizeHttpsUrl(streamUrl), {
        headers: this.buildHeaders(false, { Range: `bytes=0-${maxDownloadBytes - 1}` }),
        signal,
      });
      if (streamResp.status === 206 && !/^bytes 0-\d+\/(?:\d+|\*)$/i.test(streamResp.headers.get("content-range") ?? "")) {
        await streamResp.body?.cancel();
        throw new Error("视频流返回了无效的下载区间");
      }
      const videoBytes = await readLimitedBytes(streamResp, maxDownloadBytes, "视频流", signal);
      tempVideoWritten = true;
      await files.writeFile(tempVideoPath, videoBytes);
      const ffmpeg = await getFfmpeg(signal);
      for (let idx = 0; idx < timestamps.length; idx++) {
        const sec = timestamps[idx]!;
        const outputFramePath = `${frameDir}/${runId}Frame${idx + 1}At${sec}s.jpg`;
        try {
          signal?.throwIfAborted();
          await new Promise<void>((resolve, reject) => {
            const command = ffmpeg(tempVideoPath)
              .seekInput(sec)
              .frames(1)
              .outputOptions(["-q:v", "4"])
              .output(outputFramePath);
            const abort = () => command.kill("SIGKILL");
            const finish = (error?: Error) => {
              signal?.removeEventListener("abort", abort);
              if (error) reject(error);
              else resolve();
            };
            command.on("start", () => { if (signal?.aborted) abort(); })
              .on("end", () => finish())
              .on("error", (error: Error) => finish(error));
            signal?.addEventListener("abort", abort, { once: true });
            command.run();
          });
          signal?.throwIfAborted();
          if ((await files.stat(outputFramePath, true)).size === 0) throw new Error("截帧文件为空");
          frameWorkspacePaths.push(outputFramePath);
          extractedTimestamps.push(sec);
        } catch (error) {
          await files.remove(outputFramePath).catch((error: NodeJS.ErrnoException) => {
            if (error.code !== "ENOENT") throw error;
          });
          signal?.throwIfAborted();
          const reason = error instanceof Error ? error.message : String(error);
          frameErrors.push(`${sec} 秒：${reason.slice(0, 1000)}`);
        }
      }
      if (!frameWorkspacePaths.length) {
        throw new Error(`截帧失败：${frameErrors.join("；")}`);
      }
      return {
        bvid: view.bvid, aid: view.aid, cid, title: view.title, duration,
        coverWorkspacePath, frameWorkspacePaths, timestampsSec: extractedTimestamps, streamSource: "mp4Frames",
        ...(frameErrors.length ? { note: `以下时间点未能截帧：${frameErrors.join("；")}；未使用其他时间的画面替代。` } : {}),
      };
    } catch (error) {
      signal?.throwIfAborted();
      const reason = error instanceof Error ? error.message : String(error);
      if (!coverWorkspacePath) throw new Error(`视频画面获取失败：${reason}；封面也不可用：${coverError}`, { cause: error });
      return {
        bvid: view.bvid, aid: view.aid, cid, title: view.title, duration,
        coverWorkspacePath, frameWorkspacePaths: [], timestampsSec: [], streamSource: "coverFallback",
        note: `未取得所需视频帧：${reason}。已保存封面图，封面不代表指定时间的画面。`,
      };
    } finally {
      if (tempVideoWritten) {
        await files.remove(tempVideoPath).catch((error: NodeJS.ErrnoException) => {
          if (error.code !== "ENOENT") throw error;
        });
      }
    }
  }
}
