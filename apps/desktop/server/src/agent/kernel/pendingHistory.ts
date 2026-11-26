import { createHash } from "node:crypto";
import { rmSync, writeAtomicSync } from "@coda/file";
import { z } from "zod";
import { sessionEntrySchema, type SessionEntry } from "@coda/contracts/sessionFile";
import { assertHistoryRevision, convertedBytes, historyConflict, readHistoryFile } from "./historyStorage";
import { readCodaSession, strictRow } from "./sessionFile";

const journalSchema = z.strictObject({ version: z.literal(1), sessionId: z.string(), offset: z.int().positive(),
  sha256: z.string().regex(/^[0-9a-f]{64}$/), finalSha256: z.string().regex(/^[0-9a-f]{64}$/).optional(),
  leaf: z.string().nullable(), rows: z.array(sessionEntrySchema).min(1) });
const hash = (bytes: Uint8Array) => createHash("sha256").update(bytes).digest("hex");
const journalPath = (path: string) => `${path}.pending`;

export function pendingHistory(path: string): Buffer | undefined {
  try { return readHistoryFile(journalPath(path)); }
  catch (error) { if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error; }
}

export function savePending(path: string, source: Uint8Array, sessionId: string, leaf: string | null, rows: SessionEntry[], expected?: Uint8Array): Uint8Array {
  const journal = journalPath(path);
  if (expected) assertHistoryRevision(journal, expected);
  const bytes = Buffer.from(JSON.stringify({ version: 1, sessionId, offset: source.length, sha256: hash(source), leaf, rows }));
  writeAtomicSync(journal, bytes, { exclusive: !expected });
  return bytes;
}

export function sealPending(path: string, expected: Uint8Array, finalSha256: string): Uint8Array {
  if (!/^[0-9a-f]{64}$/.test(finalSha256)) throw historyConflict();
  const record = journalSchema.parse(strictRow(new TextDecoder("utf-8", { fatal: true }).decode(expected)));
  if (record.finalSha256 !== undefined && record.finalSha256 !== finalSha256) throw historyConflict();
  const bytes = Buffer.from(JSON.stringify({ ...record, finalSha256 }));
  assertHistoryRevision(journalPath(path), expected);
  writeAtomicSync(journalPath(path), bytes);
  return bytes;
}

export function appendPending(source: Uint8Array, rows: SessionEntry[], parentId: string | null) {
  let leaf = parentId;
  const lines = rows.map(row => {
    const line = JSON.stringify({ ...row, parentId: leaf });
    leaf = row.id;
    return line;
  });
  const bytes = lines.length ? Buffer.concat([source, Buffer.from(`${lines.join("\n")}\n`)]) : source;
  if (lines.length) readCodaSession(bytes);
  return { bytes, leaf };
}

export function removePending(path: string, expected: Uint8Array): void {
  assertHistoryRevision(journalPath(path), expected);
  rmSync(journalPath(path));
}

// 仅在产品会话锁下恢复。必须是记录的那份字节前缀，后续原生行形成从所选 leaf 出发的单链；
// 已提交但还没删日志时，逐个核对 ID、内容与分支后只清理日志。任一冲突均保留两个文件。
export function pendingView(cwd: string, source: Buffer, journal: Uint8Array): Uint8Array {
  const record = journalSchema.parse(strictRow(new TextDecoder("utf-8", { fatal: true }).decode(journal)));
  const prefix = source.subarray(0, record.offset);
  if (prefix.length !== record.offset || hash(prefix) !== record.sha256) throw historyConflict();
  const base = readCodaSession(prefix);
  if (base.header.id !== record.sessionId || base.header.workspace !== cwd || record.leaf !== null && !base.entries.some(e => e.id === record.leaf)) throw historyConflict();
  const { entries } = readCodaSession(source);
  const ids = new Set(record.rows.map(row => row.id));
  if (ids.size !== record.rows.length || base.entries.some(row => ids.has(row.id))) throw historyConflict();
  let leaf = record.leaf;
  const tail = entries.slice(base.entries.length);
  let index = 0;
  for (; index < tail.length && !ids.has(tail[index]!.id); index++) {
    const row = tail[index]!;
    if (row.parentId !== leaf) throw historyConflict();
    leaf = row.id;
  }
  if (record.finalSha256) {
    let end = record.offset;
    for (let i = 0; i < index; i++) end = source.indexOf(10, end) + 1;
    if (hash(source.subarray(0, end)) !== record.finalSha256) throw historyConflict();
  }
  if (index < tail.length) {
    for (const pending of record.rows) {
      const actual = tail[index++];
      if (!actual || JSON.stringify(actual) !== JSON.stringify(sessionEntrySchema.parse({ ...pending, parentId: leaf }))) throw historyConflict();
      leaf = actual.id;
    }
    return source;
  }
  return appendPending(source, record.rows, leaf).bytes;
}

export function recoverPending(cwd: string, path: string, journal: Uint8Array): void {
  const source = readHistoryFile(path);
  const merged = pendingView(cwd, source, journal);
  convertedBytes(merged, cwd);
  assertHistoryRevision(path, source);
  assertHistoryRevision(journalPath(path), journal);
  if (source !== merged) writeAtomicSync(path, merged);
  removePending(path, journal);
}
