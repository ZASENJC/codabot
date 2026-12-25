import type {
  D1Database,
  D1QueryExecutor,
  EditionRow,
  ItemRow,
  NewsEditionDto,
  NewsEditionSectionDto,
  NewsEditionSectionKey,
  NewsEditionSlot,
  NewsEditionSummaryDto,
  NewsItemDto,
} from "./bindings";
import { beijingDay, beijingMinuteOfDay, bumpCacheVersion, getMeta, setMeta, toNewsItemDto } from "./sources";

const sectionTitles: Record<NewsEditionSectionKey, string> = {
  headline: "今日头条",
  modelsTools: "模型与工具动态",
  funToys: "今日好玩开源玩具",
  communityBuzz: "社区热议 & 科技梗",
};

// OF-D3 每日 AI 简报官方 RSS 源（橘鸦 AI 早报、TLDR AI）：每期早晚报最多各收最新 1 条并优先排入「今日头条」，
// 避免因日期零点 pubDate（如 TLDR AI 00:00 UTC）或高频源刷屏被挤出早晚报。
export const dailyBriefingSourceIds: readonly string[] = ["src_juya_daily", "src_tldr_ai"];
const dailyBriefingSourceSet = new Set<string>(dailyBriefingSourceIds);
const maxPerSourcePerSection = 2;

function dedupCandidates(rows: ItemRow[]): NewsItemDto[] {
  const seenCluster = new Set<string>();
  const seenUrl = new Set<string>();
  const result: NewsItemDto[] = [];
  for (const row of rows) {
    if (seenUrl.has(row.canonicalUrl)) continue;
    if (row.clusterId && seenCluster.has(row.clusterId)) continue;
    seenUrl.add(row.canonicalUrl);
    if (row.clusterId) seenCluster.add(row.clusterId);
    result.push(toNewsItemDto(row));
  }
  return result;
}

export function buildEditionSections(candidates: NewsItemDto[]): NewsEditionSectionDto[] {
  const picked = new Set<string>();
  const buckets: Record<NewsEditionSectionKey, NewsItemDto[]> = {
    headline: [],
    modelsTools: [],
    funToys: [],
    communityBuzz: [],
  };

  // OF-D3 一期一条：每个每日 AI 简报源仅保留最新 1 期（按 publishedAt 优先，其次 hotScore）。
  const latestDailyBriefing = new Map<string, NewsItemDto>();
  for (const item of candidates) {
    if (!dailyBriefingSourceSet.has(item.sourceId)) continue;
    const prev = latestDailyBriefing.get(item.sourceId);
    if (
      !prev ||
      item.publishedAt > prev.publishedAt ||
      (item.publishedAt === prev.publishedAt && item.hotScore > prev.hotScore)
    ) {
      latestDailyBriefing.set(item.sourceId, item);
    }
  }
  const latestBriefingIds = new Set(Array.from(latestDailyBriefing.values(), item => item.id));
  const eligibleCandidates = candidates.filter(
    item => !dailyBriefingSourceSet.has(item.sourceId) || latestBriefingIds.has(item.id),
  );

  for (const sourceId of dailyBriefingSourceIds) {
    if (buckets.headline.length >= 3) break;
    const item = latestDailyBriefing.get(sourceId);
    if (!item || picked.has(item.id)) continue;
    picked.add(item.id);
    buckets.headline.push(item);
  }

  const pickInto = (
    key: NewsEditionSectionKey,
    limit: number,
    predicate: (item: NewsItemDto) => boolean,
    sortByFun = false,
  ) => {
    const pool = eligibleCandidates.filter(item => !picked.has(item.id) && predicate(item));
    if (sortByFun) {
      pool.sort((a, b) => b.funScore - a.funScore || b.hotScore - a.hotScore);
    }
    const sourceCounts = new Map<string, number>();
    for (const existing of buckets[key]) {
      sourceCounts.set(existing.sourceId, (sourceCounts.get(existing.sourceId) ?? 0) + 1);
    }
    for (const item of pool) {
      if (buckets[key].length >= limit) break;
      const count = sourceCounts.get(item.sourceId) ?? 0;
      if (count >= maxPerSourcePerSection) continue;
      picked.add(item.id);
      buckets[key].push(item);
      sourceCounts.set(item.sourceId, count + 1);
    }
    if (buckets[key].length < limit) {
      for (const item of pool) {
        if (buckets[key].length >= limit) break;
        if (picked.has(item.id)) continue;
        picked.add(item.id);
        buckets[key].push(item);
      }
    }
  };

  pickInto("headline", 3, item =>
    item.channelId === "ai_frontier" ||
    item.channelId === "dev_oss" ||
    item.channelId === "cn_tech" ||
    item.channelId === "x_radar",
  );
  pickInto("modelsTools", 3, item =>
    item.channelId === "ai_frontier" ||
    item.channelId === "dev_oss" ||
    item.channelId === "x_radar",
  );
  pickInto(
    "funToys",
    3,
    item => item.channelId === "fun_toys" || item.funScore >= 40,
    true,
  );
  pickInto("communityBuzz", 3, item =>
    item.channelId === "global_buzz" ||
    item.channelId === "cn_tech" ||
    item.channelId === "x_radar",
  );

  const countAll = () =>
    buckets.headline.length +
    buckets.modelsTools.length +
    buckets.funToys.length +
    buckets.communityBuzz.length;

  const targetMin = Math.min(eligibleCandidates.length, 10);
  const targetMax = 12;
  const order: NewsEditionSectionKey[] = ["headline", "modelsTools", "funToys", "communityBuzz"];
  for (const item of eligibleCandidates) {
    if (countAll() >= targetMax) break;
    if (countAll() >= targetMin && order.every(key => buckets[key].length >= 2)) break;
    if (picked.has(item.id)) continue;
    const shortest = order.reduce((best, key) =>
      buckets[key].length < buckets[best].length ? key : best,
    );
    if (buckets[shortest].length >= 4) continue;
    picked.add(item.id);
    buckets[shortest].push(item);
  }

  return order.map(key => ({
    key,
    title: sectionTitles[key],
    items: buckets[key],
  }));
}

export async function loadEditionById(db: D1QueryExecutor, id: string): Promise<NewsEditionDto | null> {
  const row = await db
    .prepare("SELECT payloadJson FROM editions WHERE id = ?1")
    .bind(id)
    .first<{ payloadJson: string }>();
  if (!row) return null;
  try {
    const parsed = JSON.parse(row.payloadJson) as NewsEditionDto;
    parsed.readCount = 0;
    return parsed;
  } catch {
    return null;
  }
}

export async function listEditionHistory(db: D1QueryExecutor, limit = 14): Promise<NewsEditionSummaryDto[]> {
  const rows = await db
    .prepare(
      `SELECT id, slot, publishedAt, title, intro, itemCount
       FROM editions
       ORDER BY publishedAt DESC
       LIMIT ?1`,
    )
    .bind(limit)
    .all<Pick<EditionRow, "id" | "slot" | "publishedAt" | "title" | "intro" | "itemCount">>();

  return rows.results.map(row => ({
    id: row.id,
    slot: row.slot === "pm" ? "pm" : "am",
    publishedAt: row.publishedAt,
    title: row.title,
    intro: row.intro,
    itemCount: row.itemCount,
    readCount: 0,
  }));
}

export async function composeAndSaveEdition(
  db: D1Database,
  slot: NewsEditionSlot,
  now: number,
  force = false,
  degradedHint = false,
  freeze = true,
): Promise<NewsEditionDto | null> {
  const dayKey = beijingDay(now);
  const id = `${dayKey}-${slot}`;
  const freezeKey = `editionFreeze:${id}`;

  if (!force) {
    const frozen = await getMeta(db, freezeKey);
    if (frozen) {
      return loadEditionById(db, id);
    }
  }

  const briefingWindowStart = now - 80 * 3_600_000;
  const briefingRows = await db
    .prepare(
      `SELECT * FROM items
       WHERE sourceId IN ('src_juya_daily', 'src_tldr_ai')
         AND publishedAt >= ?1
       ORDER BY publishedAt DESC
       LIMIT 10`,
    )
    .bind(briefingWindowStart)
    .all<ItemRow>();

  const latestBriefingRows: ItemRow[] = [];
  const seenBriefingSource = new Set<string>();
  for (const row of briefingRows.results) {
    if (seenBriefingSource.has(row.sourceId)) continue;
    seenBriefingSource.add(row.sourceId);
    latestBriefingRows.push(row);
  }

  const windowStart = now - 36 * 3_600_000;
  const recentRows = await db
    .prepare(
      `SELECT * FROM items
       WHERE publishedAt >= ?1
       ORDER BY hotScore DESC, publishedAt DESC
       LIMIT 120`,
    )
    .bind(windowStart)
    .all<ItemRow>();

  let candidates = dedupCandidates([...latestBriefingRows, ...recentRows.results]);
  if (candidates.length < 12) {
    const fallbackRows = await db
      .prepare(
        `SELECT * FROM items
         ORDER BY hotScore DESC, publishedAt DESC
         LIMIT 60`,
      )
      .all<ItemRow>();
    candidates = dedupCandidates([...latestBriefingRows, ...fallbackRows.results]);
  }

  if (candidates.length === 0) return null;

  const sections = buildEditionSections(candidates);
  const itemCount = sections.reduce((sum, sec) => sum + sec.items.length, 0);
  const slotLabel = slot === "am" ? "早报" : "晚报";
  const title = `${dayKey} AI 与开源${slotLabel}`;
  const intro = `精选 ${itemCount} 条高信噪比科技动态，涵盖头条要闻、模型与工具、今日开源玩具及社区热议。`;

  const edition: NewsEditionDto = {
    id,
    slot,
    publishedAt: now,
    title,
    intro,
    sections,
    itemCount,
    readCount: 0,
  };
  if (degradedHint) {
    edition.degraded = true;
  }

  await db
    .prepare(
      `INSERT INTO editions (id, slot, dayKey, publishedAt, title, intro, payloadJson, itemCount, degraded, createdAt)
       VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?4)
       ON CONFLICT (id) DO UPDATE SET
         publishedAt = excluded.publishedAt,
         title = excluded.title,
         intro = excluded.intro,
         payloadJson = excluded.payloadJson,
         itemCount = excluded.itemCount,
         degraded = excluded.degraded`,
    )
    .bind(
      id,
      slot,
      dayKey,
      now,
      title,
      intro,
      JSON.stringify(edition),
      itemCount,
      degradedHint ? 1 : 0,
    )
    .run();

  if (freeze) await setMeta(db, freezeKey, String(now), now);
  await bumpCacheVersion(db, now);
  return edition;
}

// 早报北京时间 10:15（橘鸦 AI 早报约 9:30 发布，赶得上当天早报），晚报 18:15；与 wrangler.jsonc 的 crons 保持一致。
export const amFreezeCron = "15 2 * * *";
export const pmFreezeCron = "15 10 * * *";
const amFreezeMinuteBjt = 10 * 60 + 15;
const pmFreezeMinuteBjt = 18 * 60 + 15;

export function isEditionDue(slot: NewsEditionSlot, now: number): boolean {
  return beijingMinuteOfDay(now) >= (slot === "am" ? amFreezeMinuteBjt : pmFreezeMinuteBjt);
}

export async function maybeFreezeDueEditions(
  db: D1Database,
  cronExpr: string | undefined,
  now: number,
  degradedHint = false,
): Promise<void> {
  if (cronExpr === amFreezeCron) {
    await composeAndSaveEdition(db, "am", now, false, degradedHint);
    return;
  }
  if (cronExpr === pmFreezeCron) {
    await composeAndSaveEdition(db, "pm", now, false, degradedHint);
    return;
  }

  // 定时冻结漏跑时由 30 分钟抓取补上，按分钟比较，避免整点抓取抢在 :15 之前冻结。
  if (isEditionDue("am", now)) {
    await composeAndSaveEdition(db, "am", now, false, degradedHint);
  }
  if (isEditionDue("pm", now)) {
    await composeAndSaveEdition(db, "pm", now, false, degradedHint);
  }
}
