import type { D1Database, D1PreparedStatement, ItemRow, NewsClusterLinkDto } from "./bindings";
import { sha256Hex } from "./sources";

const stopwords = new Set([
  "the", "and", "for", "with", "that", "this", "from", "into", "your", "have",
  "are", "was", "were", "has", "will", "how", "why", "what", "when", "new",
  "show", "ask", "using", "via", "open", "source", "model", "models", "ai",
]);

const funKeywords = [
  "toy", "game", "retro", "pixel", "ascii", "terminal", "cli", "viz", "shader",
  "3d", "synth", "music", "meme", "bot", "arcade", "tiny", "playground", "玩具", "像素", "趣味", "梗",
];

function extractTopicKey(canonicalUrl: string): string | null {
  try {
    const parsed = new URL(canonicalUrl);
    const parts = parsed.pathname.split("/").filter(Boolean);
    if (parsed.hostname === "github.com" && parts.length >= 2) {
      return `gh:${parts[0]!.toLowerCase()}/${parts[1]!.toLowerCase()}`;
    }
    if (parsed.hostname === "huggingface.co" && parts[0] === "papers" && parts[1]) {
      return `paper:${parts[1].toLowerCase()}`;
    }
    if (parsed.hostname === "arxiv.org" && parts.length >= 2) {
      const id = parts[1]!.replace(/v\d+$/, "").toLowerCase();
      return `paper:${id}`;
    }
  } catch {
    return null;
  }
  return null;
}

function tokenizeTitle(title: string): Set<string> {
  const tokens = new Set<string>();
  const lower = title.toLowerCase();
  for (const word of lower.match(/[a-z0-9]{2,}/g) ?? []) {
    if (!stopwords.has(word)) tokens.add(word);
  }
  const cjkRuns = lower.match(/[\u4e00-\u9fff]{2,}/g) ?? [];
  for (const run of cjkRuns) {
    for (let i = 0; i < run.length - 1; i++) {
      tokens.add(run.slice(i, i + 2));
    }
  }
  return tokens;
}

function jaccardSimilarity(a: Set<string>, b: Set<string>): number {
  if (a.size === 0 || b.size === 0) return 0;
  let intersection = 0;
  for (const token of a) {
    if (b.has(token)) intersection += 1;
  }
  const union = a.size + b.size - intersection;
  return union === 0 ? 0 : intersection / union;
}

export function computeFunScore(row: ItemRow): number {
  let score = row.channelId === "fun_toys" ? 65 : 15;
  const hay = `${row.originalTitle} ${row.summary ?? ""}`.toLowerCase();
  if (hay.includes("show hn")) score += 25;
  for (const kw of funKeywords) {
    if (hay.includes(kw)) score += 10;
  }
  return Math.min(100, Math.max(0, Math.round(score)));
}

function computeHotScore(row: ItemRow, clusterCount: number, now: number): number {
  const ageHours = Math.max(0, (now - row.publishedAt) / 3_600_000);
  const recency = Math.max(0, 60 - ageHours * 1.4);
  const channelBoost = row.origin === "curatedX" ? 22 : row.channelId === "ai_frontier" ? 16 : 10;
  const clusterBoost = Math.min(25, (clusterCount - 1) * 9);
  return Math.round(Math.min(100, Math.max(5, recency + channelBoost + clusterBoost)) * 100) / 100;
}

export async function clusterAndScoreItems(db: D1Database, now: number): Promise<number> {
  const windowStart = now - 48 * 3_600_000;
  const recent = await db
    .prepare(
      `SELECT * FROM items
       WHERE publishedAt >= ?1
       ORDER BY publishedAt DESC
       LIMIT 200`,
    )
    .bind(windowStart)
    .all<ItemRow>();

  const rows = recent.results;
  if (rows.length === 0) return 0;

  const topicKeys = rows.map(row => extractTopicKey(row.canonicalUrl));
  const tokenSets = rows.map(row => tokenizeTitle(row.originalTitle));
  const assigned = new Array<number>(rows.length).fill(-1);
  const groups: number[][] = [];

  for (let i = 0; i < rows.length; i++) {
    if (assigned[i] !== -1) continue;
    const group = [i];
    assigned[i] = groups.length;
    for (let j = i + 1; j < rows.length; j++) {
      if (assigned[j] !== -1) continue;
      const sameTopic = topicKeys[i] !== null && topicKeys[i] === topicKeys[j];
      const similarTitle = jaccardSimilarity(tokenSets[i]!, tokenSets[j]!) >= 0.45;
      if (sameTopic || similarTitle) {
        assigned[j] = groups.length;
        group.push(j);
      }
    }
    groups.push(group);
  }

  const statements: D1PreparedStatement[] = [];
  let clustersUpdated = 0;

  for (const group of groups) {
    group.sort((a, b) => {
      const scoreDiff = rows[b]!.hotScore - rows[a]!.hotScore;
      if (scoreDiff !== 0) return scoreDiff;
      return rows[a]!.publishedAt - rows[b]!.publishedAt;
    });

    const rep = rows[group[0]!]!;
    const clusterCount = group.length;
    const topicKey = topicKeys[group[0]!] ?? `title:${rep.id}`;
    const clusterId = clusterCount > 1 ? `cl_${(await sha256Hex(topicKey)).slice(0, 16)}` : null;

    const links: NewsClusterLinkDto[] = group
      .slice(1, 6)
      .map(idx => ({
        title: rows[idx]!.originalTitle,
        url: rows[idx]!.url,
        sourceName: rows[idx]!.sourceName,
        publishedAt: rows[idx]!.publishedAt,
      }));
    const linksJson = links.length > 0 ? JSON.stringify(links) : null;

    if (clusterId && links.length > 0) {
      clustersUpdated += 1;
      statements.push(
        db
          .prepare(
            `INSERT INTO clusters (id, repItemId, topicKey, linkCount, linksJson, updatedAt)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (id) DO UPDATE SET
               repItemId = excluded.repItemId,
               linkCount = excluded.linkCount,
               linksJson = excluded.linksJson,
               updatedAt = excluded.updatedAt`,
          )
          .bind(clusterId, rep.id, topicKey, clusterCount, linksJson, now),
      );
    }

    for (const idx of group) {
      const item = rows[idx]!;
      const nextFun = Math.max(item.funScore, computeFunScore(item));
      const nextHot = computeHotScore(item, clusterCount, now);
      const siblingLinks = idx === group[0]! ? linksJson : null;
      statements.push(
        db
          .prepare(
            `UPDATE items
             SET clusterId = ?1, clusterCount = ?2, clusterLinksJson = ?3,
                 hotScore = ?4, funScore = ?5, updatedAt = ?6
             WHERE id = ?7`,
          )
          .bind(clusterId, clusterCount, siblingLinks, nextHot, nextFun, now, item.id),
      );
    }
  }

  for (let i = 0; i < statements.length; i += 25) {
    await db.batch(statements.slice(i, i + 25));
  }
  return clustersUpdated;
}
