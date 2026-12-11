import type { D1Database, D1PreparedStatement, Env, SourceKind, SourceRow } from "./bindings";
import { canonicalizeUrl, clampText, makeItemId, parseTimestampMs } from "./sources";

export interface ParsedFeedItem {
  url: string;
  originalTitle: string;
  summary?: string;
  author?: string;
  publishedAt: number;
  upstreamScore?: number;
  tags?: string[];
}

export interface CrawlReport {
  sourcesChecked: number;
  itemsUpserted: number;
  errors: number;
}

const maxFeedBytes = 2 * 1024 * 1024;
const fetchTimeoutMs = 10_000;
const maxSubrequestsPerTick = 120;
const sourceCrawlConcurrency = 4;
const hnFetchConcurrency = 5;
const hnMaxItems = 15;

const htmlEntities: Record<string, string> = {
  amp: "&",
  lt: "<",
  gt: ">",
  quot: '"',
  apos: "'",
  nbsp: " ",
  rsquo: "\u2019",
  lsquo: "\u2018",
  rdquo: "\u201D",
  ldquo: "\u201C",
  mdash: "\u2014",
  ndash: "\u2013",
  hellip: "\u2026",
  copy: "\u00A9",
  reg: "\u00AE",
  trade: "\u2122",
  bull: "\u2022",
  middot: "\u00B7",
  laquo: "\u00AB",
  raquo: "\u00BB",
  deg: "\u00B0",
  plusmn: "\u00B1",
  times: "\u00D7",
  divide: "\u00F7",
  euro: "\u20AC",
};

function isValidCodePoint(code: number): boolean {
  return Number.isInteger(code) && code > 0 && code <= 0x10FFFF && !(code >= 0xD800 && code <= 0xDFFF);
}

function decodeEntities(text: string): string {
  return text.replace(/&(#x[\da-fA-F]+|#\d+|[a-zA-Z]+);/g, (_match, entity: string) => {
    if (entity.startsWith("#x") || entity.startsWith("#X")) {
      const code = Number.parseInt(entity.slice(2), 16);
      return isValidCodePoint(code) ? String.fromCodePoint(code) : "";
    }
    if (entity.startsWith("#")) {
      const code = Number.parseInt(entity.slice(1), 10);
      return isValidCodePoint(code) ? String.fromCodePoint(code) : "";
    }
    return htmlEntities[entity.toLowerCase()] ?? "";
  });
}

function stripCdata(text: string): string {
  return text.replace(/<!\[CDATA\[([\s\S]*?)\]\]>/g, "$1");
}

function stripHtml(raw: string): string {
  const withoutCdata = stripCdata(raw);
  const stripped = withoutCdata
    .replace(/<script[\s\S]*?<\/script>/gi, " ")
    .replace(/<style[\s\S]*?<\/style>/gi, " ")
    .replace(/<[^>]+>/g, " ");
  return decodeEntities(stripped);
}

function readTagText(block: string, tagNames: string[]): string | undefined {
  for (const tag of tagNames) {
    const escaped = tag.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const match = new RegExp(`<${escaped}(?:\\s+[^>]*(?<!\\/))?>([\\s\\S]*?)<\\/${escaped}>`, "i").exec(block);
    if (match && match[1]) {
      const text = clampText(stripHtml(match[1]), 500);
      if (text) return text;
    }
  }
  return undefined;
}

function readAtomLink(block: string): string | undefined {
  const tags = block.match(/<link\b[^>]*>/gi) ?? [];
  let fallback: string | undefined;
  for (const tag of tags) {
    const hrefMatch = /\bhref\s*=\s*["']([^"']+)["']/i.exec(tag);
    if (!hrefMatch?.[1]) continue;
    const relMatch = /\brel\s*=\s*["']([^"']+)["']/i.exec(tag);
    const rel = relMatch?.[1]?.toLowerCase() ?? "alternate";
    if (rel === "alternate") return decodeEntities(hrefMatch[1]);
    if (!fallback) fallback = decodeEntities(hrefMatch[1]);
  }
  return fallback;
}

export function parseRssOrAtom(xml: string, fallbackNow: number): ParsedFeedItem[] {
  const items: ParsedFeedItem[] = [];
  const rssMatches = xml.match(/<item\b[^>]*>[\s\S]*?<\/item>/gi) ?? [];
  if (rssMatches.length > 0) {
    for (const block of rssMatches.slice(0, 30)) {
      const rawUrl = readTagText(block, ["link", "guid"]);
      const title = readTagText(block, ["title"]);
      if (!rawUrl || !title) continue;
      const summary = readTagText(block, ["description", "content:encoded", "summary"]);
      const author = readTagText(block, ["dc:creator", "author"]);
      const dateRaw = readTagText(block, ["pubDate", "published", "updated", "dc:date"]);
      items.push({
        url: rawUrl,
        originalTitle: title,
        summary: clampText(summary, 360),
        author: clampText(author, 80),
        publishedAt: parseTimestampMs(dateRaw, fallbackNow),
      });
    }
    return items;
  }

  const atomMatches = xml.match(/<entry\b[^>]*>[\s\S]*?<\/entry>/gi) ?? [];
  for (const block of atomMatches.slice(0, 30)) {
    const rawUrl = readAtomLink(block) ?? readTagText(block, ["id"]);
    const title = readTagText(block, ["title"]);
    if (!rawUrl || !title) continue;
    const summary = readTagText(block, ["summary", "content"]);
    const authorBlock = /<author\b[^>]*>([\s\S]*?)<\/author>/i.exec(block)?.[1] ?? block;
    const author = readTagText(authorBlock, ["name"]);
    const dateRaw = readTagText(block, ["published", "updated"]);
    items.push({
      url: rawUrl,
      originalTitle: title,
      summary: clampText(summary, 360),
      author: clampText(author, 80),
      publishedAt: parseTimestampMs(dateRaw, fallbackNow),
    });
  }
  return items;
}

function parseJsonFeed(data: unknown, fallbackNow: number): ParsedFeedItem[] {
  if (!data || typeof data !== "object") return [];
  const root = data as Record<string, unknown>;
  const list = Array.isArray(root.items) ? root.items : [];
  const items: ParsedFeedItem[] = [];
  for (const entry of list.slice(0, 30)) {
    if (!entry || typeof entry !== "object") continue;
    const obj = entry as Record<string, unknown>;
    const rawUrl = typeof obj.url === "string" ? obj.url : typeof obj.external_url === "string" ? obj.external_url : "";
    const title = typeof obj.title === "string" ? clampText(obj.title, 260) : undefined;
    if (!rawUrl || !title) continue;
    const rawSummary = typeof obj.summary === "string"
      ? obj.summary
      : typeof obj.content_text === "string"
        ? obj.content_text
        : typeof obj.content_html === "string"
          ? stripHtml(obj.content_html)
          : undefined;
    const authors = Array.isArray(obj.authors) ? obj.authors : [];
    const firstAuthor = authors[0] && typeof authors[0] === "object" ? (authors[0] as Record<string, unknown>).name : undefined;
    items.push({
      url: rawUrl,
      originalTitle: title,
      summary: clampText(rawSummary, 360),
      author: typeof firstAuthor === "string" ? clampText(firstAuthor, 80) : undefined,
      publishedAt: parseTimestampMs(obj.date_published ?? obj.date_modified, fallbackNow),
      tags: Array.isArray(obj.tags) ? obj.tags.filter((tag): tag is string => typeof tag === "string").slice(0, 4) : undefined,
    });
  }
  return items;
}

function parseHfPapers(data: unknown, fallbackNow: number): ParsedFeedItem[] {
  if (!Array.isArray(data)) return [];
  const items: ParsedFeedItem[] = [];
  for (const entry of data.slice(0, 20)) {
    if (!entry || typeof entry !== "object") continue;
    const row = entry as Record<string, unknown>;
    const paper = row.paper && typeof row.paper === "object" ? (row.paper as Record<string, unknown>) : row;
    const id = typeof paper.id === "string" ? paper.id : undefined;
    const title = typeof paper.title === "string" ? clampText(paper.title, 260) : undefined;
    if (!id || !title) continue;
    const upvotes = typeof paper.upvotes === "number" ? paper.upvotes : 0;
    items.push({
      url: `https://huggingface.co/papers/${encodeURIComponent(id)}`,
      originalTitle: title,
      summary: clampText(typeof paper.summary === "string" ? paper.summary : undefined, 360),
      publishedAt: parseTimestampMs(row.publishedAt ?? paper.publishedAt, fallbackNow),
      upstreamScore: upvotes,
      tags: ["Paper", "AI"],
    });
  }
  return items;
}

function parseGithubApi(data: unknown, fallbackNow: number): ParsedFeedItem[] {
  if (!data || typeof data !== "object") return [];
  const list = Array.isArray((data as Record<string, unknown>).items) ? ((data as Record<string, unknown>).items as unknown[]) : [];
  const items: ParsedFeedItem[] = [];
  for (const entry of list.slice(0, 15)) {
    if (!entry || typeof entry !== "object") continue;
    const repo = entry as Record<string, unknown>;
    const url = typeof repo.html_url === "string" ? repo.html_url : "";
    const fullName = typeof repo.full_name === "string" ? repo.full_name : "";
    const desc = typeof repo.description === "string" ? repo.description : "";
    if (!url || !fullName) continue;
    const stars = typeof repo.stargazers_count === "number" ? repo.stargazers_count : 0;
    const owner = repo.owner && typeof repo.owner === "object" ? (repo.owner as Record<string, unknown>).login : undefined;
    const language = typeof repo.language === "string" ? repo.language : undefined;
    const title = desc ? `${fullName}: ${desc}` : fullName;
    items.push({
      url,
      originalTitle: clampText(title, 240) ?? fullName,
      summary: clampText(desc, 360),
      author: typeof owner === "string" ? owner : undefined,
      publishedAt: parseTimestampMs(repo.pushed_at ?? repo.updated_at ?? repo.created_at, fallbackNow),
      upstreamScore: Math.min(200, Math.round(Math.log10(Math.max(1, stars)) * 30)),
      tags: language ? ["OpenSource", language] : ["OpenSource"],
    });
  }
  return items;
}

function parseLobsters(data: unknown, fallbackNow: number): ParsedFeedItem[] {
  if (!Array.isArray(data)) return [];
  const items: ParsedFeedItem[] = [];
  for (const entry of data.slice(0, 20)) {
    if (!entry || typeof entry !== "object") continue;
    const post = entry as Record<string, unknown>;
    const url = typeof post.url === "string" && post.url ? post.url : typeof post.short_id_url === "string" ? post.short_id_url : "";
    const title = typeof post.title === "string" ? clampText(post.title, 260) : undefined;
    if (!url || !title) continue;
    items.push({
      url,
      originalTitle: title,
      summary: clampText(typeof post.description === "string" ? stripHtml(post.description) : undefined, 360),
      author: typeof post.submitter_user === "string" ? post.submitter_user : undefined,
      publishedAt: parseTimestampMs(post.created_at, fallbackNow),
      upstreamScore: typeof post.score === "number" ? post.score : 0,
      tags: Array.isArray(post.tags) ? post.tags.filter((tag): tag is string => typeof tag === "string").slice(0, 4) : undefined,
    });
  }
  return items;
}

function parseV2ex(data: unknown, fallbackNow: number): ParsedFeedItem[] {
  if (!Array.isArray(data)) return [];
  const items: ParsedFeedItem[] = [];
  for (const entry of data.slice(0, 20)) {
    if (!entry || typeof entry !== "object") continue;
    const topic = entry as Record<string, unknown>;
    const url = typeof topic.url === "string" ? topic.url : "";
    const title = typeof topic.title === "string" ? clampText(topic.title, 260) : undefined;
    if (!url || !title) continue;
    const member = topic.member && typeof topic.member === "object" ? (topic.member as Record<string, unknown>).username : undefined;
    items.push({
      url,
      originalTitle: title,
      summary: clampText(typeof topic.content === "string" ? topic.content : undefined, 360),
      author: typeof member === "string" ? member : undefined,
      publishedAt: parseTimestampMs(topic.last_touched ?? topic.created, fallbackNow),
      upstreamScore: typeof topic.replies === "number" ? topic.replies : 0,
    });
  }
  return items;
}

function parseReddit(data: unknown, fallbackNow: number): ParsedFeedItem[] {
  if (!data || typeof data !== "object") return [];
  const listing = (data as Record<string, unknown>).data;
  if (!listing || typeof listing !== "object") return [];
  const children = Array.isArray((listing as Record<string, unknown>).children) ? ((listing as Record<string, unknown>).children as unknown[]) : [];
  const items: ParsedFeedItem[] = [];
  for (const child of children.slice(0, 20)) {
    if (!child || typeof child !== "object") continue;
    const post = (child as Record<string, unknown>).data;
    if (!post || typeof post !== "object") continue;
    const row = post as Record<string, unknown>;
    if (row.stickied === true) continue;
    const permalink = typeof row.permalink === "string" && row.permalink.startsWith("/")
      ? `https://www.reddit.com${row.permalink}`
      : "";
    const url = typeof row.url === "string" && row.url.startsWith("http") ? row.url : permalink;
    const title = typeof row.title === "string" ? clampText(decodeEntities(row.title), 260) : undefined;
    if (!url || !title) continue;
    items.push({
      url,
      originalTitle: title,
      summary: clampText(typeof row.selftext === "string" ? decodeEntities(row.selftext) : undefined, 360),
      author: typeof row.author === "string" ? row.author : undefined,
      publishedAt: parseTimestampMs(row.created_utc, fallbackNow),
      upstreamScore: typeof row.score === "number" ? row.score : 0,
    });
  }
  return items;
}

function parseBilibili(data: unknown, fallbackNow: number): ParsedFeedItem[] {
  if (!data || typeof data !== "object") return [];
  const payload = (data as Record<string, unknown>).data;
  if (!payload || typeof payload !== "object") return [];
  const list = Array.isArray((payload as Record<string, unknown>).list) ? ((payload as Record<string, unknown>).list as unknown[]) : [];
  const items: ParsedFeedItem[] = [];
  for (const entry of list.slice(0, 15)) {
    if (!entry || typeof entry !== "object") continue;
    const video = entry as Record<string, unknown>;
    const bvid = typeof video.bvid === "string" ? video.bvid : "";
    const title = typeof video.title === "string" ? clampText(video.title, 260) : undefined;
    if (!bvid || !title) continue;
    const owner = video.owner && typeof video.owner === "object" ? (video.owner as Record<string, unknown>).name : undefined;
    const stat = video.stat && typeof video.stat === "object" ? (video.stat as Record<string, unknown>).view : 0;
    items.push({
      url: `https://www.bilibili.com/video/${encodeURIComponent(bvid)}`,
      originalTitle: title,
      summary: clampText(typeof video.desc === "string" ? video.desc : undefined, 360),
      author: typeof owner === "string" ? owner : undefined,
      publishedAt: parseTimestampMs(video.pubdate, fallbackNow),
      upstreamScore: typeof stat === "number" ? Math.min(150, Math.round(stat / 5000)) : 0,
    });
  }
  return items;
}

async function readBoundedText(response: Response): Promise<string | null> {
  const declared = Number(response.headers.get("content-length") ?? 0);
  if (Number.isFinite(declared) && declared > maxFeedBytes) return null;
  if (!response.body) return "";
  const reader = response.body.getReader();
  const chunks: Uint8Array<ArrayBuffer>[] = [];
  let size = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.byteLength;
    if (size > maxFeedBytes) {
      await reader.cancel();
      return null;
    }
    chunks.push(value);
  }
  return new Blob(chunks).text();
}

async function fetchHnItems(
  idsData: unknown,
  userAgent: string,
  budget: { remaining: number },
  fallbackNow: number,
): Promise<ParsedFeedItem[]> {
  if (!Array.isArray(idsData)) return [];
  const ids = idsData
    .filter((id): id is number => typeof id === "number" && Number.isInteger(id))
    .slice(0, Math.min(hnMaxItems, budget.remaining));
  const items: ParsedFeedItem[] = [];
  for (let start = 0; start < ids.length; start += hnFetchConcurrency) {
    const batch = ids.slice(start, start + hnFetchConcurrency);
    const settled = await Promise.all(
      batch.map(async id => {
        if (budget.remaining <= 0) return null;
        budget.remaining -= 1;
        try {
          const res = await fetch(`https://hacker-news.firebaseio.com/v0/item/${id}.json`, {
            headers: { "User-Agent": userAgent, Accept: "application/json" },
            signal: AbortSignal.timeout(6_000),
          });
          if (!res.ok) return null;
          const story = (await res.json()) as Record<string, unknown>;
          const title = typeof story.title === "string" ? clampText(story.title, 260) : undefined;
          if (!title) return null;
          const url = typeof story.url === "string" && story.url ? story.url : `https://news.ycombinator.com/item?id=${id}`;
          return {
            url,
            originalTitle: title,
            author: typeof story.by === "string" ? story.by : undefined,
            publishedAt: parseTimestampMs(story.time, fallbackNow),
            upstreamScore: typeof story.score === "number" ? story.score : 0,
          } satisfies ParsedFeedItem;
        } catch {
          return null;
        }
      }),
    );
    for (const item of settled) {
      if (item) items.push(item);
    }
  }
  return items;
}

function acceptForKind(kind: SourceKind): string {
  if (kind === "rss" || kind === "atom") {
    return "application/rss+xml, application/atom+xml, application/xml, text/xml;q=0.9, */*;q=0.5";
  }
  return "application/json, application/feed+json;q=0.9, */*;q=0.5";
}

function computeBackoffMs(pollIntervalMs: number, failCount: number, retryAfterHeader: string | null): number {
  const exp = Math.min(16 * 3_600_000, pollIntervalMs * Math.pow(2, Math.min(failCount, 6)));
  if (retryAfterHeader && /^\d+$/.test(retryAfterHeader.trim())) {
    return Math.max(exp, Number(retryAfterHeader.trim()) * 1000);
  }
  return exp;
}

async function parsePayload(
  kind: SourceKind,
  rawText: string,
  userAgent: string,
  budget: { remaining: number },
  now: number,
): Promise<ParsedFeedItem[]> {
  if (kind === "rss" || kind === "atom") {
    return parseRssOrAtom(rawText, now);
  }
  const json = JSON.parse(rawText) as unknown;
  switch (kind) {
    case "jsonFeed":
      return parseJsonFeed(json, now);
    case "hfPapers":
      return parseHfPapers(json, now);
    case "hnApi":
      return fetchHnItems(json, userAgent, budget, now);
    case "githubApi":
      return parseGithubApi(json, now);
    case "lobstersJson":
      return parseLobsters(json, now);
    case "v2exJson":
      return parseV2ex(json, now);
    case "redditJson":
      return parseReddit(json, now);
    case "bilibiliJson":
      return parseBilibili(json, now);
    default:
      return [];
  }
}

async function fetchWithRetry(url: string, headers: Record<string, string>, budget: { remaining: number }): Promise<Response> {
  const attempt = async () => fetch(url, { headers, signal: AbortSignal.timeout(fetchTimeoutMs) });
  try {
    const response = await attempt();
    if (response.status >= 500 && response.status <= 504 && budget.remaining > 0) {
      budget.remaining -= 1;
      await new Promise(resolve => setTimeout(resolve, 400));
      return await attempt();
    }
    return response;
  } catch (error) {
    if (budget.remaining > 0) {
      budget.remaining -= 1;
      await new Promise(resolve => setTimeout(resolve, 400));
      return await attempt();
    }
    throw error;
  }
}

// 日报类订阅（如橘鸦 AI 早报）每期标题只有日期：改成「来源 月-日｜摘要第一条」，卡片上才看得出当天讲什么。
function displayTitle(sourceName: string, parsed: ParsedFeedItem): string {
  const date = /^\d{4}-(\d{2})-(\d{2})$/.exec(parsed.originalTitle.trim());
  if (!date) return parsed.originalTitle;
  const lead = parsed.summary?.split(/[；;]/)[0]?.trim();
  return clampText(`${sourceName} ${date[1]}-${date[2]}${lead ? `｜${lead}` : ""}`, 260) ?? parsed.originalTitle;
}

async function crawlSingleSource(
  db: D1Database,
  source: SourceRow,
  userAgent: string,
  budget: { remaining: number },
  now: number,
): Promise<{ itemsUpserted: number; error: boolean }> {
  if (budget.remaining <= 0) return { itemsUpserted: 0, error: false };
  budget.remaining -= 1;

  const kind = source.kind as SourceKind;
  const headers: Record<string, string> = {
    "User-Agent": userAgent,
    Accept: acceptForKind(kind),
  };
  if (source.etag) headers["If-None-Match"] = source.etag;
  if (source.lastModified) headers["If-Modified-Since"] = source.lastModified;

  try {
    const response = await fetchWithRetry(source.url, headers, budget);

    if (response.status === 304) {
      await db
        .prepare(
          `UPDATE sources
           SET failCount = 0, lastError = NULL, lastFetchedAt = ?1, nextFetchAt = ?2, updatedAt = ?1
           WHERE id = ?3`,
        )
        .bind(now, now + source.pollIntervalMs, source.id)
        .run();
      return { itemsUpserted: 0, error: false };
    }

    if (!response.ok) {
      const nextFail = source.failCount + 1;
      const backoff = computeBackoffMs(source.pollIntervalMs, nextFail, response.headers.get("retry-after"));
      await db
        .prepare(
          `UPDATE sources
           SET failCount = ?1, lastError = ?2, nextFetchAt = ?3, updatedAt = ?4
           WHERE id = ?5`,
        )
        .bind(nextFail, `HTTP ${response.status}`, now + backoff, now, source.id)
        .run();
      return { itemsUpserted: 0, error: true };
    }

    const rawText = await readBoundedText(response);
    if (rawText === null) {
      const nextFail = source.failCount + 1;
      await db
        .prepare(
          `UPDATE sources
           SET failCount = ?1, lastError = ?2, nextFetchAt = ?3, updatedAt = ?4
           WHERE id = ?5`,
        )
        .bind(nextFail, "Response exceeded size limit", now + computeBackoffMs(source.pollIntervalMs, nextFail, null), now, source.id)
        .run();
      return { itemsUpserted: 0, error: true };
    }

    const parsedItems = await parsePayload(kind, rawText, userAgent, budget, now);
    const statements: D1PreparedStatement[] = [];
    let sourceUpserts = 0;
    for (const parsed of parsedItems) {
      const canonical = canonicalizeUrl(parsed.url);
      if (!canonical) continue;
      sourceUpserts += 1;
      const id = await makeItemId("cloud", canonical);
      const baseHot = Math.min(95, 25 + Math.max(0, parsed.upstreamScore ?? 0) * 0.2);
      const baseFun = source.channelId === "fun_toys" ? 65 : 15;
      const tagsJson = JSON.stringify(parsed.tags ?? []);
      statements.push(
        db
          .prepare(
            `INSERT INTO items (
               id, origin, channelId, sourceId, sourceName, url, canonicalUrl,
               originalTitle, summary, author, publishedAt, fetchedAt,
               hotScore, funScore, tagsJson, clusterCount, llmEnriched, updatedAt
             ) VALUES (?1, 'cloud', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, 1, 0, ?11)
             ON CONFLICT (canonicalUrl) DO UPDATE SET
               hotScore = max(items.hotScore, excluded.hotScore),
               summary = coalesce(items.summary, excluded.summary),
               author = coalesce(items.author, excluded.author),
               updatedAt = excluded.updatedAt`,
          )
          .bind(
            id,
            source.channelId,
            source.id,
            source.name,
            canonical,
            canonical,
            displayTitle(source.name, parsed),
            parsed.summary ?? null,
            parsed.author ?? null,
            parsed.publishedAt,
            now,
            baseHot,
            baseFun,
            tagsJson,
          ),
      );
    }

    const nextEtag = response.headers.get("etag")?.trim() || source.etag;
    const nextLastMod = response.headers.get("last-modified")?.trim() || source.lastModified;
    statements.push(
      db
        .prepare(
          `UPDATE sources
           SET etag = ?1, lastModified = ?2, failCount = 0, lastError = NULL,
               lastFetchedAt = ?3, nextFetchAt = ?4, updatedAt = ?3
           WHERE id = ?5`,
        )
        .bind(nextEtag, nextLastMod, now, now + source.pollIntervalMs, source.id),
    );

    for (let i = 0; i < statements.length; i += 20) {
      await db.batch(statements.slice(i, i + 20));
    }
    return { itemsUpserted: sourceUpserts, error: false };
  } catch (error) {
    const nextFail = source.failCount + 1;
    const message = clampText(error instanceof Error ? error.message : String(error), 200) ?? "Fetch failed";
    await db
      .prepare(
        `UPDATE sources
         SET failCount = ?1, lastError = ?2, nextFetchAt = ?3, updatedAt = ?4
         WHERE id = ?5`,
      )
      .bind(nextFail, message, now + computeBackoffMs(source.pollIntervalMs, nextFail, null), now, source.id)
      .run();
    return { itemsUpserted: 0, error: true };
  }
}

export async function runCrawlCycle(
  db: D1Database,
  env: Env,
  now: number,
  maxSources = 24,
): Promise<CrawlReport> {
  const userAgent = env.NEWS_USER_AGENT?.trim() || "CodaNews/0.1 (+https://codabot.app)";
  const due = await db
    .prepare(
      `SELECT * FROM sources
       WHERE enabled = 1 AND kind != 'curatedX' AND nextFetchAt <= ?1
       ORDER BY nextFetchAt ASC
       LIMIT ?2`,
    )
    .bind(now, maxSources)
    .all<SourceRow>();

  const budget = { remaining: maxSubrequestsPerTick };
  let itemsUpserted = 0;
  let errors = 0;

  for (let start = 0; start < due.results.length; start += sourceCrawlConcurrency) {
    if (budget.remaining <= 0) break;
    const batch = due.results.slice(start, start + sourceCrawlConcurrency);
    const results = await Promise.all(batch.map(source => crawlSingleSource(db, source, userAgent, budget, now)));
    for (const res of results) {
      itemsUpserted += res.itemsUpserted;
      if (res.error) errors += 1;
    }
  }

  return {
    sourcesChecked: due.results.length,
    itemsUpserted,
    errors,
  };
}
