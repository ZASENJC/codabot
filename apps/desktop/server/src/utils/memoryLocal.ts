import { randomUUID } from "node:crypto";
import { dirname, join } from "node:path";
import { mkdirSync } from "@coda/file";
import { openDatabase, type Database } from "@coda/file/sqlite";
import conf from "@/utils/conf";

// 记忆库（docs/memoryAndContext.md）：可检索的长期记忆，与置顶的 memory.md 同在数据目录的 memories/ 下。
// 作用域键：owner（主人）、agent:<会话文件>（某个 Coda 自己）、room:<群聊会话文件>（群聊）。
// 检索用 FTS5：中文在 JS 里切成二字一组、其他文字按词，再交给 unicode61（trigram 搜不到两个字的词）。
export const memoryLimits = { content: 500, results: 8, resultLength: 2000, pinned: 500 };

export type MemoryEntry = {
  id: string; scope: string; content: string; pinned: boolean;
  speaker: string | null; writer: string; source: string | null; createdAt: string; updatedAt: string;
};
type MemoryRow = Omit<MemoryEntry, "pinned"> & { pinned: number };
export type MemoryWrite = { scope: string; content: string; pinned?: boolean; speaker?: string; writer: string; source?: string };

const schema = `
create table if not exists memories (
  seq integer primary key,
  id text not null unique,
  scope text not null,
  content text not null,
  terms text not null,
  pinned integer not null default 0,
  speaker text,
  writer text not null,
  source text,
  createdAt text not null,
  updatedAt text not null,
  invalidAt text,
  invalidReason text,
  supersededBy text
);
create index if not exists memoriesScope on memories (scope, invalidAt);
create virtual table if not exists memoriesFts using fts5 (terms, content = 'memories', content_rowid = 'seq', tokenize = 'unicode61');
create trigger if not exists memoriesInsert after insert on memories begin
  insert into memoriesFts (rowid, terms) values (new.seq, new.terms);
end;
create trigger if not exists memoriesDelete after delete on memories begin
  insert into memoriesFts (memoriesFts, rowid, terms) values ('delete', old.seq, old.terms);
end;
`;

let database: Database | undefined;

function db() {
  if (process.env.CODA_RUST_MEMORY === "1") throw new Error("桌面记忆库由 Rust 管理");
  if (database) return database;
  const directory = join(dirname(conf.path), "memories");
  mkdirSync(directory, { recursive: true });
  const opened = openDatabase(join(directory, "memory.db"));
  opened.exec(schema);
  // 向量列（Float32 归一化后的字节与生成它的模型）后加：已有的库在这里补列，可重复执行。
  const columns = (opened.query("pragma table_info(memories)").all() as { name: string }[]).map(column => column.name);
  if (!columns.includes("embedding")) opened.exec("alter table memories add column embedding blob; alter table memories add column embeddingModel text;");
  database = opened;
  return opened;
}

const cjk = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}]/u;

// ACT: 单个汉字的查询词搜不到（库里只存二字组）；需要时再加单字索引。
export function searchTerms(text: string) {
  const terms: string[] = [];
  for (const [word] of text.normalize("NFKC").toLowerCase().matchAll(/[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}]+|[\p{L}\p{N}_]+/gu)) {
    if (!cjk.test(word)) terms.push(word);
    else if (word.length === 1) terms.push(word);
    else for (let i = 0; i < word.length - 1; i++) terms.push(word.slice(i, i + 2));
  }
  return terms;
}

function entry(row: MemoryRow): MemoryEntry {
  return {
    id: row.id, scope: row.scope, content: row.content, pinned: Boolean(row.pinned),
    speaker: row.speaker, writer: row.writer, source: row.source, createdAt: row.createdAt, updatedAt: row.updatedAt,
  };
}

const columns = "id, scope, content, pinned, speaker, writer, source, createdAt, updatedAt";

function activeRow(id: string, scopes: string[]) {
  const row = db().query(`select ${columns} from memories where id = ? and invalidAt is null`).get(id) as MemoryRow | null;
  if (!row || !scopes.includes(row.scope)) throw Object.assign(new Error("找不到这条记忆，或这一轮不能改它；先用 search 确认 id"), { status: 404 });
  return row;
}

function assertContent(content: string) {
  if (!content.trim()) throw Object.assign(new Error("记忆内容不能为空"), { status: 400 });
  if (content.length > memoryLimits.content) throw Object.assign(new Error(`每条记忆最多 ${memoryLimits.content} 字，请拆成几条或写得更精炼`), { status: 413 });
}

// 置顶的条目会进提示词，每个作用域合计有上限；写满时拒绝，让模型先合并或取消置顶旧条目，不会悄悄变长。
function assertPinnedBudget(scope: string, content: string, except?: string) {
  const rows = db().query("select id, content from memories where scope = ? and pinned = 1 and invalidAt is null").all(scope) as { id: string; content: string }[];
  const used = rows.filter(row => row.id !== except).reduce((total, row) => total + row.content.length, 0);
  if (used + content.length > memoryLimits.pinned) {
    throw Object.assign(new Error(`置顶记忆最多 ${memoryLimits.pinned} 字（已用 ${used} 字），请先合并或失效旧的置顶条目，或改为不置顶`), { status: 413 });
  }
}

function insert(write: MemoryWrite, now: string) {
  const id = randomUUID();
  db().query(`insert into memories (id, scope, content, terms, pinned, speaker, writer, source, createdAt, updatedAt)
    values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`).run(
    id, write.scope, write.content, searchTerms(write.content).join(" "), write.pinned ? 1 : 0,
    write.speaker ?? null, write.writer, write.source ?? null, now, now,
  );
  return id;
}

export function addMemory(write: MemoryWrite) {
  assertContent(write.content);
  if (write.pinned) assertPinnedBudget(write.scope, write.content);
  const id = insert(write, new Date().toISOString());
  return entry(db().query(`select ${columns} from memories where id = ?`).get(id) as MemoryRow);
}

// 更新不覆盖原条目：旧条目标记失效并指向新条目，保留可追溯。
export function updateMemory(id: string, scopes: string[], write: Omit<MemoryWrite, "scope" | "pinned">) {
  assertContent(write.content);
  const old = activeRow(id, scopes);
  if (old.pinned) assertPinnedBudget(old.scope, write.content, id);
  const now = new Date().toISOString();
  const next = db().transaction(() => {
    const created = insert({ ...write, scope: old.scope, pinned: Boolean(old.pinned) }, now);
    db().query("update memories set invalidAt = ?, invalidReason = ?, supersededBy = ? where id = ?").run(now, "更新", created, id);
    return created;
  })();
  return entry(db().query(`select ${columns} from memories where id = ?`).get(next) as MemoryRow);
}

export function invalidateMemory(id: string, scopes: string[], reason: string) {
  activeRow(id, scopes);
  db().query("update memories set invalidAt = ?, invalidReason = ? where id = ?").run(new Date().toISOString(), reason, id);
}

function keywordRows(scopes: string[], query: string, limit: number) {
  const terms = [...new Set(searchTerms(query))].slice(0, 32);
  return (terms.length
    ? db().query(`select ${columns.split(", ").map(name => `m.${name}`).join(", ")} from memoriesFts f join memories m on m.seq = f.rowid
        where memoriesFts match ? and m.invalidAt is null and m.scope in (select value from json_each(?))
        order by bm25(memoriesFts) limit ?`).all(terms.map(term => `"${term.replaceAll("\"", "\"\"")}"`).join(" OR "), JSON.stringify(scopes), limit)
    : db().query(`select ${columns} from memories where invalidAt is null and scope in (select value from json_each(?))
        order by updatedAt desc limit ?`).all(JSON.stringify(scopes), limit)) as MemoryRow[];
}

// 有查询词时按 BM25 排序，没有时取最近更新的；条数与合计字数都有上限，至少返回一条。
export function searchMemories(scopes: string[], query = "") {
  if (!scopes.length) return [];
  return limitResults(keywordRows(scopes, query, memoryLimits.results));
}

// 向量检索（utils/memoryVector.ts）：关键词与向量各取候选，按 RRF（k = 60）融合排序；只用同一个模型生成的向量。
const rrfK = 60;
const candidates = 20;
const minSimilarity = 0.2;
// ACT: 个人记忆量级直接逐条算点积；条目多到变慢时再加近似索引。
const maxVectorRows = 20000;

function vectorOf(blob: Uint8Array) {
  return new Float32Array(blob.buffer.slice(blob.byteOffset, blob.byteOffset + blob.byteLength));
}

export function hybridSearch(scopes: string[], query: string, model: string, vector: Float32Array) {
  if (!scopes.length) return [];
  const rows = db().query(`select id, embedding from memories where invalidAt is null and embeddingModel = ? and embedding is not null
    and scope in (select value from json_each(?)) limit ?`).all(model, JSON.stringify(scopes), maxVectorRows) as { id: string; embedding: Uint8Array }[];
  const similar = rows.flatMap(row => {
    const other = vectorOf(row.embedding);
    if (other.length !== vector.length) return [];
    let score = 0;
    for (let i = 0; i < vector.length; i++) score += vector[i]! * other[i]!;
    return score >= minSimilarity ? [{ id: row.id, score }] : [];
  }).sort((left, right) => right.score - left.score).slice(0, candidates);
  const scores = new Map<string, number>();
  const rank = (ids: string[]) => ids.forEach((id, index) => scores.set(id, (scores.get(id) ?? 0) + 1 / (rrfK + index + 1)));
  const keyword = keywordRows(scopes, query, candidates);
  rank(keyword.map(row => row.id));
  rank(similar.map(item => item.id));
  const ids = [...scores].sort((left, right) => right[1] - left[1]).slice(0, memoryLimits.results).map(([id]) => id);
  const byId = new Map<string, MemoryRow>(keyword.map(row => [row.id, row]));
  const missing = ids.filter(id => !byId.has(id));
  if (missing.length) {
    for (const row of db().query(`select ${columns} from memories where id in (select value from json_each(?))`).all(JSON.stringify(missing)) as MemoryRow[]) byId.set(row.id, row);
  }
  return limitResults(ids.flatMap(id => byId.has(id) ? [byId.get(id)!] : []));
}

// 还没有向量、或向量来自别的模型的有效条目，供后台按批补齐。
export function pendingEmbeddings(model: string, limit: number) {
  return db().query(`select id, content from memories where invalidAt is null and (embeddingModel is null or embeddingModel != ?)
    order by seq limit ?`).all(model, limit) as { id: string; content: string }[];
}

// 条目在请求向量期间被删掉或更新失效时，更新不到任何行，直接跳过。
export function saveEmbeddings(model: string, items: { id: string; vector: Float32Array }[]) {
  const update = db().query("update memories set embedding = ?, embeddingModel = ? where id = ? and invalidAt is null");
  db().transaction(() => {
    for (const item of items) update.run(new Uint8Array(item.vector.buffer, item.vector.byteOffset, item.vector.byteLength), model, item.id);
  })();
}

export function embeddingStats(model: string) {
  return db().query(`select count(*) as total, sum(case when embeddingModel = ? then 1 else 0 end) as indexed from memories where invalidAt is null`)
    .get(model) as { total: number; indexed: number | null };
}

function limitResults(rows: MemoryRow[]) {
  const results: MemoryEntry[] = [];
  let total = 0;
  for (const row of rows) {
    if (results.length && total + row.content.length > memoryLimits.resultLength) break;
    results.push(entry(row));
    total += row.content.length;
  }
  return results;
}

export function pinnedMemories(scope: string) {
  return (db().query("select content from memories where scope = ? and pinned = 1 and invalidAt is null order by createdAt").all(scope) as { content: string }[])
    .map(row => row.content);
}

// 含已失效的历史：只剩失效条目时，设置里的“删除本地记忆”也要能清掉。
export function countMemories() {
  return (db().query("select count(*) as count from memories").get() as { count: number }).count;
}

// 删除作用域或清空时加一。压缩后的整理在后台等模型回复，回来时版本变了就放弃写入，不把刚删掉的内容写回来。
let generation = 0;

export function memoryGeneration() {
  return generation;
}

// 删除 Coda 或群聊时删掉它自己的作用域；设置里删除本地记忆时清空整个库（含失效的历史）。
export function removeMemoryScopes(scopes: string[]) {
  generation++;
  db().query("delete from memories where scope in (select value from json_each(?))").run(JSON.stringify(scopes));
}

export function clearMemories() {
  generation++;
  const { changes } = db().query("delete from memories").run();
  return changes;
}
