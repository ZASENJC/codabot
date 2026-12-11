import type {
  ChannelsResponseDto,
  D1QueryExecutor,
  EditionLatestResponseDto,
  EditionResponseDto,
  Env,
  ExecutionContext,
  FeedResponseDto,
  HealthResponseDto,
  ItemRow,
  NewsChannelDto,
  NewsEditionDto,
  PublicSourceSummaryDto,
  SourceKind,
  SourceRow,
} from "./bindings";
import { listEditionHistory, loadEditionById } from "./edition";
import { ensureSeeded } from "./seed";
import {
  channelCatalog,
  getCacheVersion,
  isNewsChannelId,
  sha256Hex,
  toNewsItemDto,
} from "./sources";

const corsHeaders: Record<string, string> = {
  "Access-Control-Allow-Origin": "*",
  "X-Content-Type-Options": "nosniff",
  "Referrer-Policy": "no-referrer",
};

function jsonResponse(
  status: number,
  body: string | null,
  headers: Record<string, string> = {},
): Response {
  return new Response(body, {
    status,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      ...corsHeaders,
      ...headers,
    },
  });
}

function errorResponse(status: number, code: string, message: string): Response {
  return jsonResponse(status, JSON.stringify({ error: { code, message } }), {
    "Cache-Control": "no-store",
  });
}

function normalizeTag(tag: string): string {
  const trimmed = tag.trim();
  return trimmed.startsWith("W/") ? trimmed.slice(2).trim() : trimmed;
}

function etagMatches(ifNoneMatch: string | null, etag: string): boolean {
  if (!ifNoneMatch) return false;
  const target = normalizeTag(etag);
  return ifNoneMatch
    .split(",")
    .map(part => normalizeTag(part))
    .some(candidate => candidate === "*" || candidate === target);
}

async function computeEtag(body: string): Promise<string> {
  const hex = await sha256Hex(body);
  return `"${hex.slice(0, 20)}"`;
}

async function serveCachedJson(
  request: Request,
  ctx: ExecutionContext,
  cachePath: string,
  maxAgeSeconds: number,
  buildPayload: () => Promise<{ status: number; payload: unknown }>,
): Promise<Response> {
  const cacheKey = new Request(`https://news.internal${cachePath}`);
  const cached = await caches.default.match(cacheKey);
  const isHead = request.method === "HEAD";

  if (cached) {
    const etag = cached.headers.get("etag") ?? "";
    const cacheControl = cached.headers.get("cache-control") ?? `public, max-age=${maxAgeSeconds}, s-maxage=${maxAgeSeconds * 2}`;
    if (etag && etagMatches(request.headers.get("if-none-match"), etag)) {
      return new Response(null, {
        status: 304,
        headers: {
          ...corsHeaders,
          ETag: etag,
          "Cache-Control": cacheControl,
        },
      });
    }
    const text = isHead ? null : await cached.text();
    return jsonResponse(cached.status, text, {
      ...(etag ? { ETag: etag } : {}),
      "Cache-Control": cacheControl,
    });
  }

  const { status, payload } = await buildPayload();
  if (status >= 400) {
    return jsonResponse(status, isHead ? null : JSON.stringify(payload), {
      "Cache-Control": "no-store",
    });
  }

  const bodyText = JSON.stringify(payload);
  const etag = await computeEtag(bodyText);
  const cacheControl = `public, max-age=${maxAgeSeconds}, s-maxage=${maxAgeSeconds * 2}`;

  const cacheable = new Response(bodyText, {
    status,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      ETag: etag,
      "Cache-Control": cacheControl,
      ...corsHeaders,
    },
  });
  ctx.waitUntil(caches.default.put(cacheKey, cacheable.clone()));

  if (etagMatches(request.headers.get("if-none-match"), etag)) {
    return new Response(null, {
      status: 304,
      headers: {
        ...corsHeaders,
        ETag: etag,
        "Cache-Control": cacheControl,
      },
    });
  }

  return jsonResponse(status, isHead ? null : bodyText, {
    ETag: etag,
    "Cache-Control": cacheControl,
  });
}

function readExecutor(env: Env): D1QueryExecutor {
  return typeof env.DB.withSession === "function" ? env.DB.withSession("first-unconstrained") : env.DB;
}

// 合并检查 seededAt 与 cacheVersion，优先命中全局 D1 读副本，仅在全新未初始化库时回写主库种子。
async function resolveReadContext(env: Env): Promise<{ db: D1QueryExecutor; seeded: boolean; cacheVersion: string }> {
  const db = readExecutor(env);
  const rows = await db
    .prepare("SELECT key, value FROM meta WHERE key IN ('seededAt', 'cacheVersion')")
    .all<{ key: string; value: string }>();
  let seededAt: string | undefined;
  let cacheVersion: string | undefined;
  for (const row of rows.results) {
    if (row.key === "seededAt") seededAt = row.value;
    else if (row.key === "cacheVersion") cacheVersion = row.value;
  }
  if (seededAt) {
    return { db, seeded: false, cacheVersion: cacheVersion ?? "1" };
  }
  const seeded = await ensureSeeded(env);
  const nextVersion = await getCacheVersion(env.DB);
  return { db: env.DB, seeded, cacheVersion: nextVersion };
}

async function handleHealth(request: Request, env: Env): Promise<Response> {
  const { db, seeded } = await resolveReadContext(env);
  const latest = await db
    .prepare("SELECT id FROM editions ORDER BY publishedAt DESC LIMIT 1")
    .first<{ id: string }>();
  const payload: HealthResponseDto = {
    ok: true,
    version: "0.1.0",
    time: Date.now(),
    seeded,
    ...(latest ? { latestEditionId: latest.id } : {}),
  };
  return jsonResponse(200, request.method === "HEAD" ? null : JSON.stringify(payload), {
    "Cache-Control": "no-store",
  });
}

async function handleChannels(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
  const { db, cacheVersion } = await resolveReadContext(env);
  return serveCachedJson(request, ctx, `/v1/channels?v=${encodeURIComponent(cacheVersion)}`, 120, async () => {
    const srcRows = await db
      .prepare("SELECT * FROM sources ORDER BY channelId ASC, id ASC")
      .all<SourceRow>();

    const countByChannel = new Map<string, number>();
    const sources: PublicSourceSummaryDto[] = srcRows.results.map(row => {
      if (row.enabled === 1) {
        countByChannel.set(row.channelId, (countByChannel.get(row.channelId) ?? 0) + 1);
      }
      const item: PublicSourceSummaryDto = {
        id: row.id,
        channelId: isNewsChannelId(row.channelId) ? row.channelId : "dev_oss",
        name: row.name,
        url: row.url,
        kind: row.kind as SourceKind,
        enabled: row.enabled === 1,
      };
      if (typeof row.lastFetchedAt === "number" && Number.isFinite(row.lastFetchedAt)) {
        item.lastFetchedAt = row.lastFetchedAt;
      }
      return item;
    });

    const channels: NewsChannelDto[] = channelCatalog.map(meta => ({
      id: meta.id,
      name: meta.name,
      description: meta.description,
      enabled: true,
      sourceCount: countByChannel.get(meta.id) ?? 0,
      official: true,
    }));

    const payload: ChannelsResponseDto = { channels, sources };
    return { status: 200, payload };
  });
}

async function handleEditionLatest(request: Request, url: URL, env: Env, ctx: ExecutionContext): Promise<Response> {
  const slotParam = url.searchParams.get("slot");
  if (slotParam !== null && slotParam !== "am" && slotParam !== "pm") {
    return errorResponse(400, "INVALID_SLOT", "slot must be 'am' or 'pm'");
  }

  const { db, cacheVersion } = await resolveReadContext(env);
  const cachePath = `/v1/edition/latest?slot=${slotParam ?? ""}&v=${encodeURIComponent(cacheVersion)}`;

  return serveCachedJson(request, ctx, cachePath, 150, async () => {
    const row = slotParam
      ? await db
          .prepare("SELECT id FROM editions WHERE slot = ?1 ORDER BY publishedAt DESC LIMIT 1")
          .bind(slotParam)
          .first<{ id: string }>()
      : await db
          .prepare("SELECT id FROM editions ORDER BY publishedAt DESC LIMIT 1")
          .first<{ id: string }>();

    const [edition, history] = await Promise.all([
      row ? loadEditionById(db, row.id) : Promise.resolve<NewsEditionDto | null>(null),
      listEditionHistory(db, 14),
    ]);
    const payload: EditionLatestResponseDto = { edition, history };
    return { status: 200, payload };
  });
}

async function handleEditionById(
  request: Request,
  editionId: string,
  env: Env,
  ctx: ExecutionContext,
): Promise<Response> {
  if (!/^[A-Za-z0-9_-]{3,64}$/.test(editionId)) {
    return errorResponse(400, "INVALID_EDITION_ID", "Invalid edition ID");
  }
  const { db, cacheVersion } = await resolveReadContext(env);
  const cachePath = `/v1/edition/${encodeURIComponent(editionId)}?v=${encodeURIComponent(cacheVersion)}`;

  return serveCachedJson(request, ctx, cachePath, 300, async () => {
    const edition = await loadEditionById(db, editionId);
    if (!edition) {
      return { status: 404, payload: { error: { code: "EDITION_NOT_FOUND", message: "Edition not found" } } };
    }
    const payload: EditionResponseDto = { edition };
    return { status: 200, payload };
  });
}

async function handleFeed(request: Request, url: URL, env: Env, ctx: ExecutionContext): Promise<Response> {
  const channelParam = url.searchParams.get("channel");
  if (channelParam !== null && channelParam !== "" && !isNewsChannelId(channelParam)) {
    return errorResponse(400, "INVALID_CHANNEL", "Unsupported channel ID");
  }
  const channel = channelParam && channelParam.length > 0 ? channelParam : "";

  const limitRaw = url.searchParams.get("limit");
  let limit = 30;
  if (limitRaw !== null && limitRaw !== "") {
    if (!/^\d+$/.test(limitRaw)) {
      return errorResponse(400, "INVALID_LIMIT", "limit must be a positive integer");
    }
    limit = Math.min(100, Math.max(1, Number(limitRaw)));
  }

  const cursorRaw = url.searchParams.get("cursor");
  let offset = 0;
  if (cursorRaw !== null && cursorRaw !== "") {
    if (!/^\d+$/.test(cursorRaw)) {
      return errorResponse(400, "INVALID_CURSOR", "cursor must be a non-negative integer");
    }
    offset = Math.min(5000, Number(cursorRaw));
  }

  const sinceRaw = url.searchParams.get("since");
  let since = 0;
  if (sinceRaw !== null && sinceRaw !== "") {
    if (!/^\d+$/.test(sinceRaw)) {
      return errorResponse(400, "INVALID_SINCE", "since must be epoch milliseconds");
    }
    since = Number(sinceRaw);
  }

  const { db, cacheVersion } = await resolveReadContext(env);
  const cachePath = `/v1/feed?channel=${encodeURIComponent(channel)}&cursor=${offset}&limit=${limit}&since=${since}&v=${encodeURIComponent(cacheVersion)}`;

  return serveCachedJson(request, ctx, cachePath, 60, async () => {
    const clauses: string[] = [];
    const binds: unknown[] = [];
    if (channel) {
      clauses.push(`channelId = ?${binds.length + 1}`);
      binds.push(channel);
    }
    if (since > 0) {
      clauses.push(`publishedAt >= ?${binds.length + 1}`);
      binds.push(since);
    }
    const whereSql = clauses.length > 0 ? `WHERE ${clauses.join(" AND ")}` : "";

    const [countBatch, listBatch] = await db.batch([
      db.prepare(`SELECT count(*) AS total FROM items ${whereSql}`).bind(...binds),
      db
        .prepare(
          `SELECT * FROM items ${whereSql}
           ORDER BY publishedAt DESC, hotScore DESC
           LIMIT ?${binds.length + 1} OFFSET ?${binds.length + 2}`,
        )
        .bind(...binds, limit + 1, offset),
    ]);
    const total = Number((countBatch?.results[0] as { total?: number } | undefined)?.total ?? 0);
    const rows = (listBatch?.results ?? []) as unknown as ItemRow[];

    const hasMore = rows.length > limit;
    const slice = hasMore ? rows.slice(0, limit) : rows;
    const payload: FeedResponseDto = {
      items: slice.map(toNewsItemDto),
      total,
      ...(hasMore ? { nextCursor: String(offset + slice.length) } : {}),
    };
    return { status: 200, payload };
  });
}

export async function handlePublicApi(
  request: Request,
  url: URL,
  env: Env,
  ctx: ExecutionContext,
): Promise<Response> {
  if (request.method === "OPTIONS") {
    return new Response(null, {
      status: 204,
      headers: {
        ...corsHeaders,
        "Access-Control-Allow-Methods": "GET, HEAD, OPTIONS",
        "Access-Control-Allow-Headers": "If-None-Match, Content-Type",
        "Access-Control-Expose-Headers": "ETag",
        "Access-Control-Max-Age": "86400",
      },
    });
  }

  if (request.method !== "GET" && request.method !== "HEAD") {
    return jsonResponse(405, JSON.stringify({ error: { code: "METHOD_NOT_ALLOWED", message: "Method not allowed" } }), {
      Allow: "GET, HEAD, OPTIONS",
      "Cache-Control": "no-store",
    });
  }

  const ip = request.headers.get("cf-connecting-ip") ?? "unknown";
  if (!(await env.IP_LIMIT.limit({ key: ip })).success) {
    return jsonResponse(
      429,
      JSON.stringify({ error: { code: "RATE_LIMITED", message: "Too many requests" } }),
      { "Retry-After": "60", "Cache-Control": "no-store" },
    );
  }

  const path = url.pathname;
  if (path === "/v1/health") return handleHealth(request, env);
  if (path === "/v1/channels") return handleChannels(request, env, ctx);
  if (path === "/v1/edition/latest") return handleEditionLatest(request, url, env, ctx);
  if (path.startsWith("/v1/edition/")) {
    let editionId: string;
    try {
      editionId = decodeURIComponent(path.slice("/v1/edition/".length));
    } catch {
      return errorResponse(400, "INVALID_EDITION_ID", "Invalid edition ID");
    }
    return handleEditionById(request, editionId, env, ctx);
  }
  if (path === "/v1/feed") return handleFeed(request, url, env, ctx);

  return errorResponse(404, "NOT_FOUND", "Endpoint not found");
}
