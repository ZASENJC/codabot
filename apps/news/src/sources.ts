import type {
  D1Database,
  D1QueryExecutor,
  ItemRow,
  NewsChannelId,
  NewsClusterLinkDto,
  NewsItemDto,
  NewsItemOrigin,
  SourceKind,
} from "./bindings";
import { newsChannelIds } from "./bindings";

export interface ChannelMeta {
  id: NewsChannelId;
  name: string;
  description: string;
}

export interface InitialSourceSpec {
  id: string;
  channelId: NewsChannelId;
  name: string;
  url: string;
  kind: SourceKind;
  pollIntervalMs: number;
}

export const channelCatalog: readonly ChannelMeta[] = [
  { id: "ai_frontier", name: "AI 模型与前沿", description: "主流 AI 实验室、研究动态与每日 AI 简报" },
  { id: "dev_oss", name: "开源与开发", description: "开发者工具、GitHub 与 HN 热帖" },
  { id: "cn_tech", name: "中文科技与开发", description: "中文社区深度与产品观察" },
  { id: "global_buzz", name: "海外社区热议", description: "海外 AI 博主与工程技术观点" },
  { id: "x_radar", name: "X 圈 AI 热点", description: "云端合规精选的 X 一线动态" },
  { id: "fun_toys", name: "今日玩具与梗", description: "好玩开源小项目与轻松科技梗" },
];

const halfHourMs = 1_800_000;
const hourMs = 3_600_000;

// 官方信源目录以本表为准，经 seed.ts 的 syncSourceCatalog() 同步到 D1；只收有官方公开订阅地址的源，不绕反爬或风控。
// 轮询间隔按更新频率给：每轮最多抓 24 个源，30 分钟的源只留更新快的，周更博客放宽到 3 小时。
// GitHub 两个源按最近推送排序，每轮几乎都是新仓库，会占满按时间排的快讯，所以每 6 小时只取 3 条和 2 条。
export const initialSources: readonly InitialSourceSpec[] = [
  { id: "src_juya_daily", channelId: "ai_frontier", name: "橘鸦 AI 早报", url: "https://daily.juya.uk/rss.xml", kind: "rss", pollIntervalMs: halfHourMs },
  { id: "src_tldr_ai", channelId: "ai_frontier", name: "TLDR AI", url: "https://tldr.tech/api/rss/ai", kind: "rss", pollIntervalMs: 2 * hourMs },
  { id: "src_hf_daily_papers", channelId: "ai_frontier", name: "Hugging Face Daily Papers", url: "https://huggingface.co/api/daily_papers", kind: "hfPapers", pollIntervalMs: hourMs },
  { id: "src_openai_news", channelId: "ai_frontier", name: "OpenAI News", url: "https://openai.com/news/rss.xml", kind: "rss", pollIntervalMs: halfHourMs },
  { id: "src_hf_blog", channelId: "ai_frontier", name: "Hugging Face Blog", url: "https://huggingface.co/blog/feed.xml", kind: "rss", pollIntervalMs: 3 * hourMs },
  { id: "src_deepmind_blog", channelId: "ai_frontier", name: "Google DeepMind Blog", url: "https://deepmind.google/blog/rss.xml", kind: "rss", pollIntervalMs: 3 * hourMs },
  { id: "src_simon_willison", channelId: "ai_frontier", name: "Simon Willison", url: "https://simonwillison.net/atom/everything/", kind: "atom", pollIntervalMs: halfHourMs },
  { id: "src_hn_top", channelId: "dev_oss", name: "Hacker News", url: "https://hacker-news.firebaseio.com/v0/topstories.json", kind: "hnApi", pollIntervalMs: halfHourMs },
  { id: "src_github_ai_oss", channelId: "dev_oss", name: "GitHub AI & Dev Repos", url: "https://api.github.com/search/repositories?q=topic:ai+stars:%3E100&sort=updated&order=desc&per_page=3", kind: "githubApi", pollIntervalMs: 6 * hourMs },
  { id: "src_lobsters", channelId: "dev_oss", name: "Lobsters", url: "https://lobste.rs/hottest.json", kind: "lobstersJson", pollIntervalMs: halfHourMs },
  { id: "src_product_hunt", channelId: "dev_oss", name: "Product Hunt", url: "https://www.producthunt.com/feed", kind: "atom", pollIntervalMs: hourMs },
  { id: "src_v2ex_hot", channelId: "cn_tech", name: "V2EX Hot", url: "https://www.v2ex.com/api/topics/hot.json", kind: "v2exJson", pollIntervalMs: halfHourMs },
  { id: "src_sspai", channelId: "cn_tech", name: "少数派", url: "https://sspai.com/feed", kind: "rss", pollIntervalMs: hourMs },
  { id: "src_qbitai", channelId: "cn_tech", name: "量子位", url: "https://www.qbitai.com/feed", kind: "rss", pollIntervalMs: hourMs },
  { id: "src_latent_space", channelId: "global_buzz", name: "Latent Space", url: "https://latent.space/feed", kind: "rss", pollIntervalMs: 3 * hourMs },
  { id: "src_interconnects", channelId: "global_buzz", name: "Interconnects", url: "https://www.interconnects.ai/feed", kind: "rss", pollIntervalMs: 3 * hourMs },
  { id: "src_one_useful_thing", channelId: "global_buzz", name: "One Useful Thing", url: "https://www.oneusefulthing.org/feed", kind: "rss", pollIntervalMs: 3 * hourMs },
  { id: "src_curated_x", channelId: "x_radar", name: "X 精选雷达", url: "https://news.codabot.app/curated-x", kind: "curatedX", pollIntervalMs: 86_400_000 },
  { id: "src_hn_show", channelId: "fun_toys", name: "Show HN", url: "https://hacker-news.firebaseio.com/v0/showstories.json", kind: "hnApi", pollIntervalMs: halfHourMs },
  { id: "src_github_toys", channelId: "fun_toys", name: "GitHub Fun Toys", url: "https://api.github.com/search/repositories?q=topic:cli+stars:%3E50&sort=updated&order=desc&per_page=2", kind: "githubApi", pollIntervalMs: 6 * hourMs },
];

const trackingParams = new Set([
  "fbclid",
  "gclid",
  "spm",
  "from",
  "ref",
  "ref_src",
  "mc_cid",
  "mc_eid",
  "igshid",
  "si",
]);

const dayMs = 86_400_000;
const beijingOffsetMs = 8 * 3_600_000;

export function isNewsChannelId(value: string): value is NewsChannelId {
  return (newsChannelIds as readonly string[]).includes(value);
}

export function beijingDay(nowMs: number): string {
  return new Date(nowMs + beijingOffsetMs).toISOString().slice(0, 10);
}

export function beijingHour(nowMs: number): number {
  return new Date(nowMs + beijingOffsetMs).getUTCHours();
}

export function beijingMinuteOfDay(nowMs: number): number {
  const date = new Date(nowMs + beijingOffsetMs);
  return date.getUTCHours() * 60 + date.getUTCMinutes();
}

export function canonicalizeUrl(rawUrl: string, httpsOnly = false): string | null {
  const trimmed = rawUrl.trim();
  if (!trimmed || trimmed.length > 2048 || /[\u0000-\u001f\u007f]/.test(trimmed)) return null;
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }
  if (parsed.username || parsed.password) return null;
  if (httpsOnly && parsed.protocol !== "https:") return null;
  if (parsed.protocol !== "https:" && parsed.protocol !== "http:") return null;
  const host = parsed.hostname.toLowerCase().replace(/\.+$/, "");
  if (!host || host === "localhost" || host.endsWith(".localhost") || host.endsWith(".local")) return null;
  if (/^\d{1,3}(?:\.\d{1,3}){3}$/.test(host) || host.includes(":")) return null;
  if (parsed.port && parsed.port !== "443" && parsed.port !== "80") return null;

  parsed.protocol = "https:";
  parsed.port = "";
  parsed.hostname = host;
  parsed.hash = "";

  const kept: Array<[string, string]> = [];
  for (const [key, val] of parsed.searchParams.entries()) {
    const lower = key.toLowerCase();
    if (lower.startsWith("utm_") || trackingParams.has(lower)) continue;
    kept.push([key, val]);
  }
  kept.sort((a, b) => (a[0] === b[0] ? a[1].localeCompare(b[1]) : a[0].localeCompare(b[0])));
  parsed.search = "";
  for (const [key, val] of kept) parsed.searchParams.append(key, val);

  if (parsed.pathname.length > 1 && parsed.pathname.endsWith("/")) {
    parsed.pathname = parsed.pathname.slice(0, -1);
  }
  return parsed.toString();
}

export async function sha256Hex(input: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(input));
  return Array.from(new Uint8Array(digest), byte => byte.toString(16).padStart(2, "0")).join("");
}

export async function makeItemId(prefix: "cloud" | "x", canonicalUrl: string): Promise<string> {
  const hex = await sha256Hex(canonicalUrl);
  return `${prefix}_${hex.slice(0, 24)}`;
}

export function parseTimestampMs(value: unknown, fallbackMs: number): number {
  if (typeof value === "number" && Number.isFinite(value) && value > 0) {
    const ms = value < 10_000_000_000 ? Math.round(value * 1000) : Math.round(value);
    return Math.min(ms, fallbackMs + dayMs);
  }
  if (typeof value === "string") {
    const trimmed = value.trim();
    if (/^\d+$/.test(trimmed)) {
      return parseTimestampMs(Number(trimmed), fallbackMs);
    }
    const parsed = Date.parse(trimmed);
    if (Number.isFinite(parsed) && parsed > 0) {
      return Math.min(parsed, fallbackMs + dayMs);
    }
  }
  return fallbackMs;
}

export function clampText(text: string | null | undefined, maxLen: number): string | undefined {
  if (!text) return undefined;
  const cleaned = text.replace(/\s+/g, " ").trim();
  if (!cleaned) return undefined;
  return cleaned.length > maxLen ? `${cleaned.slice(0, maxLen - 1).trimEnd()}…` : cleaned;
}

export function finiteNumber(value: unknown, fallback = 0): number {
  return typeof value === "number" && Number.isFinite(value) ? value : fallback;
}

export function parseStringArray(jsonText: string | null | undefined): string[] {
  if (!jsonText) return [];
  try {
    const parsed = JSON.parse(jsonText);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter((item): item is string => typeof item === "string" && item.trim().length > 0).slice(0, 8);
  } catch {
    return [];
  }
}

export function parseClusterLinks(jsonText: string | null | undefined): NewsClusterLinkDto[] | undefined {
  if (!jsonText) return undefined;
  try {
    const parsed = JSON.parse(jsonText);
    if (!Array.isArray(parsed) || parsed.length === 0) return undefined;
    const links: NewsClusterLinkDto[] = [];
    for (const raw of parsed) {
      if (!raw || typeof raw !== "object") continue;
      const entry = raw as Record<string, unknown>;
      if (typeof entry.title !== "string" || typeof entry.url !== "string" || typeof entry.sourceName !== "string") continue;
      const link: NewsClusterLinkDto = {
        title: entry.title,
        url: entry.url,
        sourceName: entry.sourceName,
      };
      if (typeof entry.publishedAt === "number" && Number.isFinite(entry.publishedAt)) {
        link.publishedAt = Math.round(entry.publishedAt);
      }
      links.push(link);
    }
    return links.length > 0 ? links : undefined;
  } catch {
    return undefined;
  }
}

export function toNewsItemDto(row: ItemRow): NewsItemDto {
  const origin: NewsItemOrigin = row.origin === "curatedX" ? "curatedX" : "cloud";
  const channelId: NewsChannelId = isNewsChannelId(row.channelId) ? row.channelId : "dev_oss";
  const dto: NewsItemDto = {
    id: row.id,
    origin,
    channelId,
    sourceId: row.sourceId,
    sourceName: row.sourceName,
    url: row.url,
    canonicalUrl: row.canonicalUrl,
    originalTitle: row.originalTitle,
    publishedAt: Math.round(finiteNumber(row.publishedAt, Date.now())),
    fetchedAt: Math.round(finiteNumber(row.fetchedAt, Date.now())),
    hotScore: Math.round(finiteNumber(row.hotScore, 0) * 100) / 100,
    funScore: Math.round(finiteNumber(row.funScore, 0) * 100) / 100,
    tags: parseStringArray(row.tagsJson),
    clusterCount: Math.max(1, Math.round(finiteNumber(row.clusterCount, 1))),
  };
  if (row.zhTitle) dto.zhTitle = row.zhTitle;
  if (row.oneLiner) dto.oneLiner = row.oneLiner;
  if (row.summary) dto.summary = row.summary;
  if (row.author) dto.author = row.author;
  if (row.clusterId) dto.clusterId = row.clusterId;
  const links = parseClusterLinks(row.clusterLinksJson);
  if (links) dto.clusterLinks = links;
  return dto;
}

export async function getMeta(db: D1QueryExecutor, key: string): Promise<string | null> {
  const row = await db.prepare("SELECT value FROM meta WHERE key = ?1").bind(key).first<{ value: string }>();
  return row ? row.value : null;
}

export async function setMeta(db: D1Database, key: string, value: string, now: number): Promise<void> {
  await db
    .prepare(
      `INSERT INTO meta (key, value, updatedAt) VALUES (?1, ?2, ?3)
       ON CONFLICT (key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt`,
    )
    .bind(key, value, now)
    .run();
}

export async function getCacheVersion(db: D1QueryExecutor): Promise<string> {
  return (await getMeta(db, "cacheVersion")) ?? "1";
}

export async function bumpCacheVersion(db: D1Database, now: number): Promise<string> {
  const row = await db
    .prepare(
      `INSERT INTO meta (key, value, updatedAt) VALUES ('cacheVersion', ?1, ?2)
       ON CONFLICT (key) DO UPDATE SET
         value = CAST(max(?3, COALESCE(CAST(meta.value AS INTEGER), 0) + 1) AS TEXT),
         updatedAt = excluded.updatedAt
       RETURNING value`,
    )
    .bind(String(now), now, now)
    .first<{ value: string }>();
  if (row?.value) return row.value;
  const prevRaw = await getMeta(db, "cacheVersion");
  const prevNumeric = prevRaw !== null && /^\d+$/.test(prevRaw) ? Number(prevRaw) : 0;
  const next = String(Math.max(now, prevNumeric + 1));
  await setMeta(db, "cacheVersion", next, now);
  return next;
}
