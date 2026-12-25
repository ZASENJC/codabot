import type { D1PreparedStatement, Env, NewsEditionSlot } from "./bindings";
import { clusterAndScoreItems } from "./cluster";
import { composeAndSaveEdition, isEditionDue } from "./edition";
import { runCrawlCycle } from "./fetcher";
import { preprocessPendingItems } from "./preprocess";
import { ensureSeeded } from "./seed";
import {
  beijingHour,
  bumpCacheVersion,
  canonicalizeUrl,
  clampText,
  makeItemId,
  parseTimestampMs,
} from "./sources";

const adminHeaders: Record<string, string> = {
  "Content-Type": "application/json; charset=utf-8",
  "Cache-Control": "no-store",
  "X-Content-Type-Options": "nosniff",
  "Referrer-Policy": "no-referrer",
};

const maxIngestBodyBytes = 256 * 1024;
const maxTriggerBodyBytes = 16 * 1024;

function adminJson(status: number, body: unknown, extra: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { ...adminHeaders, ...extra },
  });
}

function adminError(status: number, code: string, message: string, extra: Record<string, string> = {}): Response {
  return adminJson(status, { error: { code, message } }, extra);
}

async function secretMatches(given: string, expected: string): Promise<boolean> {
  const encoder = new TextEncoder();
  const [a, b] = await Promise.all(
    [given, expected].map(value => crypto.subtle.digest("SHA-256", encoder.encode(value))),
  );
  const left = new Uint8Array(a!);
  const right = new Uint8Array(b!);
  let diff = 0;
  for (let i = 0; i < left.length; i++) {
    diff |= left[i]! ^ right[i]!;
  }
  return diff === 0;
}

async function readBoundedBody(request: Request, maxBytes: number): Promise<string | undefined> {
  const declared = Number(request.headers.get("content-length") ?? 0);
  if (Number.isFinite(declared) && declared > maxBytes) return undefined;
  if (!request.body) return "";
  const reader = request.body.getReader();
  const chunks: Uint8Array<ArrayBuffer>[] = [];
  let size = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.byteLength;
    if (size > maxBytes) {
      await reader.cancel();
      return undefined;
    }
    chunks.push(value);
  }
  return new Blob(chunks).text();
}

function validateHttpsUrlStrict(rawUrl: unknown): string | null {
  if (typeof rawUrl !== "string") return null;
  const trimmed = rawUrl.trim();
  if (!trimmed || trimmed.length > 2048 || /[\u0000-\u001f\u007f\s]/.test(trimmed)) return null;
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }
  if (parsed.protocol !== "https:") return null;
  if (parsed.username || parsed.password) return null;
  return canonicalizeUrl(trimmed, true);
}

async function handleXIngest(request: Request, env: Env): Promise<Response> {
  const rawBody = await readBoundedBody(request, maxIngestBodyBytes);
  if (rawBody === undefined) {
    return adminError(413, "PAYLOAD_TOO_LARGE", "Request body exceeds 256 KiB");
  }

  let parsedBody: unknown;
  try {
    parsedBody = JSON.parse(rawBody);
  } catch {
    return adminError(400, "INVALID_JSON", "Request body must be valid JSON");
  }

  if (!parsedBody || typeof parsedBody !== "object" || Array.isArray(parsedBody)) {
    return adminError(400, "INVALID_INPUT", "Body must be a JSON object");
  }
  const rawItems = (parsedBody as Record<string, unknown>).items;
  if (!Array.isArray(rawItems) || rawItems.length === 0 || rawItems.length > 50) {
    return adminError(400, "INVALID_ITEMS", "items must be a non-empty array of at most 50 entries");
  }

  await ensureSeeded(env);
  const now = Date.now();
  const statements: D1PreparedStatement[] = [];
  const processedIds: string[] = [];

  for (let index = 0; index < rawItems.length; index++) {
    const entry = rawItems[index];
    if (!entry || typeof entry !== "object" || Array.isArray(entry)) {
      return adminError(400, "INVALID_ITEM", `items[${index}] must be an object`);
    }
    const obj = entry as Record<string, unknown>;
    const canonical = validateHttpsUrlStrict(obj.url);
    if (!canonical) {
      return adminError(400, "INVALID_URL", `items[${index}].url must be a valid https:// URL without userinfo`);
    }
    const originalTitle = clampText(typeof obj.originalTitle === "string" ? obj.originalTitle : undefined, 260);
    if (!originalTitle) {
      return adminError(400, "INVALID_TITLE", `items[${index}].originalTitle is required`);
    }

    const zhTitle = clampText(typeof obj.zhTitle === "string" ? obj.zhTitle : undefined, 120) ?? null;
    const oneLiner = clampText(typeof obj.oneLiner === "string" ? obj.oneLiner : undefined, 180) ?? null;
    const summary = clampText(typeof obj.summary === "string" ? obj.summary : undefined, 400) ?? null;
    const author = clampText(typeof obj.author === "string" ? obj.author : undefined, 80) ?? null;
    const publishedAt = obj.publishedAt !== undefined ? parseTimestampMs(obj.publishedAt, now) : now;
    const hotScore = typeof obj.hotScore === "number" && Number.isFinite(obj.hotScore)
      ? Math.min(100, Math.max(0, obj.hotScore))
      : 82;
    const funScore = typeof obj.funScore === "number" && Number.isFinite(obj.funScore)
      ? Math.min(100, Math.max(0, obj.funScore))
      : 30;
    const tags = Array.isArray(obj.tags)
      ? obj.tags.filter((tag): tag is string => typeof tag === "string" && tag.trim().length > 0).slice(0, 6)
      : ["X热点"];

    const id = await makeItemId("x", canonical);
    processedIds.push(id);
    const tagsJson = JSON.stringify(tags);

    statements.push(
      env.DB
        .prepare(
          `INSERT INTO curated_x_items (
             id, canonicalUrl, url, author, originalTitle, zhTitle, oneLiner,
             summary, hotScore, funScore, tagsJson, publishedAt, ingestedAt
           ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
           ON CONFLICT (canonicalUrl) DO UPDATE SET
             author = coalesce(excluded.author, curated_x_items.author),
             originalTitle = excluded.originalTitle,
             zhTitle = coalesce(excluded.zhTitle, curated_x_items.zhTitle),
             oneLiner = coalesce(excluded.oneLiner, curated_x_items.oneLiner),
             summary = coalesce(excluded.summary, curated_x_items.summary),
             hotScore = excluded.hotScore,
             funScore = excluded.funScore,
             tagsJson = excluded.tagsJson,
             publishedAt = excluded.publishedAt,
             ingestedAt = excluded.ingestedAt`,
        )
        .bind(id, canonical, canonical, author, originalTitle, zhTitle, oneLiner, summary, hotScore, funScore, tagsJson, publishedAt, now),
    );

    statements.push(
      env.DB
        .prepare(
          `INSERT INTO items (
             id, origin, channelId, sourceId, sourceName, url, canonicalUrl,
             originalTitle, zhTitle, oneLiner, summary, author, publishedAt, fetchedAt,
             hotScore, funScore, tagsJson, clusterCount, llmEnriched, updatedAt
           ) VALUES (?1, 'curatedX', 'x_radar', 'src_curated_x', 'X 精选雷达', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 1, ?14, ?10)
           ON CONFLICT (canonicalUrl) DO UPDATE SET
             originalTitle = excluded.originalTitle,
             zhTitle = coalesce(excluded.zhTitle, items.zhTitle),
             oneLiner = coalesce(excluded.oneLiner, items.oneLiner),
             summary = coalesce(excluded.summary, items.summary),
             author = coalesce(excluded.author, items.author),
             hotScore = max(items.hotScore, excluded.hotScore),
             funScore = max(items.funScore, excluded.funScore),
             tagsJson = excluded.tagsJson,
             llmEnriched = max(items.llmEnriched, excluded.llmEnriched),
             updatedAt = excluded.updatedAt`,
        )
        .bind(
          id,
          canonical,
          canonical,
          originalTitle,
          zhTitle,
          oneLiner,
          summary,
          author,
          publishedAt,
          now,
          hotScore,
          funScore,
          tagsJson,
          zhTitle && oneLiner ? 1 : 0,
        ),
    );
  }

  for (let i = 0; i < statements.length; i += 20) {
    await env.DB.batch(statements.slice(i, i + 20));
  }
  await preprocessPendingItems(env.DB, env, now);
  await bumpCacheVersion(env.DB, now);

  return adminJson(200, {
    ok: true,
    ingested: processedIds.length,
    ids: processedIds,
  });
}

async function handleEditionTrigger(request: Request, env: Env): Promise<Response> {
  const rawBody = await readBoundedBody(request, maxTriggerBodyBytes);
  if (rawBody === undefined) {
    return adminError(413, "PAYLOAD_TOO_LARGE", "Request body exceeds 16 KiB");
  }

  let parsed: Record<string, unknown> = {};
  if (rawBody.trim().length > 0) {
    let raw: unknown;
    try {
      raw = JSON.parse(rawBody);
    } catch {
      return adminError(400, "INVALID_JSON", "Request body must be valid JSON");
    }
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
      return adminError(400, "INVALID_INPUT", "Body must be a JSON object");
    }
    parsed = raw as Record<string, unknown>;
  }

  const now = Date.now();
  let slot: NewsEditionSlot = beijingHour(now) >= 16 ? "pm" : "am";
  if (parsed.slot !== undefined) {
    if (parsed.slot !== "am" && parsed.slot !== "pm") {
      return adminError(400, "INVALID_SLOT", "slot must be 'am' or 'pm'");
    }
    slot = parsed.slot;
  }
  const crawl = parsed.crawl === true;
  const force = parsed.force !== false;

  await ensureSeeded(env);
  let degraded = !env.LLM_API_KEY?.trim() || !env.LLM_BASE_URL?.trim();

  if (crawl) {
    await runCrawlCycle(env.DB, env, now, 24);
    await clusterAndScoreItems(env.DB, now);
    const prep = await preprocessPendingItems(env.DB, env, now);
    degraded = degraded || prep.degraded;
  } else {
    const prep = await preprocessPendingItems(env.DB, env, now);
    degraded = degraded || prep.degraded;
  }

  // 未到定稿时间的预热只生成、不定稿，到点后由定时任务重新编排并冻结。
  const frozen = isEditionDue(slot, now);
  const edition = await composeAndSaveEdition(env.DB, slot, now, force, degraded, frozen);
  if (!edition) {
    return adminError(503, "NO_ITEMS", "No items available to compose edition");
  }

  return adminJson(200, {
    ok: true,
    editionId: edition.id,
    slot: edition.slot,
    itemCount: edition.itemCount,
    frozen,
    degraded: Boolean(edition.degraded),
  });
}

export async function handleAdmin(request: Request, url: URL, env: Env): Promise<Response> {
  if (request.method !== "POST") {
    return adminError(405, "METHOD_NOT_ALLOWED", "Method not allowed", { Allow: "POST" });
  }

  if (!env.ADMIN_TOKEN || env.ADMIN_TOKEN.length < 32) {
    return adminError(503, "ADMIN_NOT_CONFIGURED", "Admin token is not configured");
  }

  const ip = request.headers.get("cf-connecting-ip") ?? "unknown";
  if (!(await env.ADMIN_LIMIT.limit({ key: ip })).success) {
    return adminError(429, "RATE_LIMITED", "Too many admin requests", { "Retry-After": "60" });
  }

  const token = /^Bearer ([\w.~+/=-]{32,256})$/.exec(request.headers.get("authorization") ?? "")?.[1];
  if (!token || !(await secretMatches(token, env.ADMIN_TOKEN))) {
    return adminError(401, "UNAUTHORIZED", "Unauthorized");
  }

  if (url.pathname === "/admin/x/ingest") return handleXIngest(request, env);
  if (url.pathname === "/admin/edition/trigger") return handleEditionTrigger(request, env);

  return adminError(404, "NOT_FOUND", "Admin endpoint not found");
}
