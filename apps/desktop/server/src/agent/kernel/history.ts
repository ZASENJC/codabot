import { createHash } from "node:crypto";
import { dirname, join, resolve } from "node:path";
import { mkdirSync, readdir, writeAtomicSync } from "@coda/file";
import type { HostHistory, HostHistoryEntry, HostHistoryRow } from "@coda/agent-kernel";
import { holdsSessionFileLock, withSessionFileLock } from "@/utils/workspace/locks";
import { appendPending, pendingHistory, pendingView, recoverPending, removePending, savePending, sealPending } from "./pendingHistory";
import { bindTree, newHeader, type HistoryHeader } from "./historyTree";
import { codaHistoryVersion, encodeHistoryRows, oldPiHistory, readHistoryRows } from "./historyRows";
import { appendHistoryRow, assertHistoryRevision, convertedBytes, convertHistoryFile, historyConflict, historyLocation, readHistoryFile, writeUpgradedPi } from "./historyStorage";
import { readCodaSession } from "./sessionFile";
import { convertPiEntry } from "./legacyPi/mapping";
import type { SessionEntry } from "@coda/contracts/sessionFile";

type NativeTurn = { leaf: string | null; pending: SessionEntry[]; journal?: Uint8Array };
type Document = { cwd: string; path?: string; bytes: Uint8Array; legacy?: Uint8Array; readonly?: Error; turn?: NativeTurn };
const documents = new WeakMap<HostHistory, Document>();

// 新对话在出现首条用户或助手消息时才落盘；已有的空对话由创建接口显式保存。
function freshFile(header: HistoryHeader, path: string): HostHistory {
  let document: Document | undefined;
  const history = bindTree([header], path, entry => {
    if (document) {
      const next = appendHistoryRow(document.bytes, entry);
      assertHistoryRevision(path, document.bytes);
      writeAtomicSync(path, next);
      document.bytes = next;
    } else if (entry.type === "message" && (entry.message.role === "user" || entry.message.role === "assistant")) {
      historyLocation(header.cwd, path);
      const bytes = Buffer.from(encodeHistoryRows([...history.snapshot(), entry]));
      writeAtomicSync(path, bytes, { exclusive: true });
      document = { cwd: header.cwd, path, bytes };
      documents.set(history, document);
    }
  });
  return history;
}

export function createHistory(cwd: string, directory: string, parentSession?: string): HostHistory {
  const header = newHeader(cwd, parentSession);
  mkdirSync(directory, { recursive: true });
  return freshFile(header, resolve(directory, `${header.timestamp.replace(/[:.]/g, "-")}_${header.id}.jsonl`));
}

export function memoryHistory(cwd: string, rows: HostHistoryRow[] = []): HostHistory {
  return bindTree(rows[0]?.type === "session" ? rows : [newHeader(cwd), ...rows]);
}

// 仅完整验证且按原字节打开的 pi 文件可以交给 SDK 直接打开；v1/v2 的内存升级和只读视图除外。
export function piFileView(history: HostHistory): { original?: string; directory?: string } {
  const doc = documents.get(history);
  const path = history.getSessionFile();
  if (!doc && path) return { directory: dirname(path) };
  if (!doc?.path || doc.readonly || doc.legacy || codaHistoryVersion(doc.bytes) !== undefined) return {};
  assertHistoryRevision(doc.path, doc.bytes);
  return { original: doc.path, directory: dirname(doc.path) };
}

function bindHistory(document: Document, history?: HostHistory, leaf?: string | null, view = document.bytes) {
  const rows = readHistoryRows(view);
  if (rows[0]?.type !== "session") throw new Error("会话文件无效");
  const sessionId = rows[0].id;
  if (history && sessionId !== history.getSessionId()) throw historyConflict();
  if (leaf && !rows.some(row => row.type !== "session" && row.id === leaf)) throw historyConflict();
  const result = bindTree(rows, document.path, (entry: HostHistoryEntry) => {
    if (document.readonly) throw document.readonly;
    if (document.turn) {
      const turn = document.turn;
      const rows = [...turn.pending, convertPiEntry(JSON.parse(JSON.stringify(entry)))];
      if (document.path) turn.journal = savePending(document.path, document.bytes, sessionId, turn.leaf, rows, turn.journal);
      turn.pending = rows;
      return;
    }
    const bytes = appendHistoryRow(document.bytes, entry);
    if (document.path) {
      if (document.legacy) {
        if (!holdsSessionFileLock(document.path)) throw historyConflict();
        writeUpgradedPi(document.path, document.legacy, bytes);
        document.legacy = undefined;
      } else {
        assertHistoryRevision(document.path, document.bytes);
        writeAtomicSync(document.path, bytes);
      }
    }
    document.bytes = bytes;
  }, history);
  if (leaf === null) result.resetLeaf();
  else if (leaf) result.branch(leaf);
  documents.set(result, document);
  return result;
}

export function readStoredRows(cwd: string, path: string): HostHistoryRow[] {
  const source = readHistoryFile(path);
  const journal = pendingHistory(path);
  return readHistoryRows(journal ? pendingView(cwd, source, journal) : source);
}

export function recoverHistoryBeforeWrite(cwd: string, path: string): void {
  const journal = pendingHistory(path);
  if (journal) {
    if (!holdsSessionFileLock(path)) throw historyConflict();
    recoverPending(cwd, path, journal);
  }
}

export function openHistory(cwd: string, path: string): HostHistory {
  historyLocation(cwd, path);
  recoverHistoryBeforeWrite(cwd, path);
  let bytes: Uint8Array;
  try { bytes = readHistoryFile(path); }
  catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return freshFile(newHeader(cwd), resolve(path));
    throw error;
  }
  const document: Document = { cwd, path, bytes };
  try {
    const checked = convertedBytes(bytes, cwd);
    if (oldPiHistory(bytes)) {
      document.bytes = Buffer.from(encodeHistoryRows(readHistoryRows(checked)));
      document.legacy = bytes;
      return bindHistory(document);
    }
  } catch (error) {
    if (!(error instanceof Error) || (error as NodeJS.ErrnoException).code !== "HISTORY_READONLY") throw error;
    document.readonly = error;
  }
  return bindHistory(document);
}

export function codacliHistoryBytes(history: HostHistory): Uint8Array {
  const doc = documents.get(history);
  if (doc?.readonly) throw doc.readonly;
  if (doc && codaHistoryVersion(doc.bytes) === 2) return Uint8Array.from(doc.bytes);
  const header = history.snapshot()[0];
  if (header?.type !== "session") throw new Error("会话文件无效");
  return convertedBytes(doc?.bytes ?? Buffer.from(encodeHistoryRows(history.snapshot())), header.cwd);
}

export type CodacliHistoryHandle = { directory: string; file?: string; sessionId: string; leafId?: string };

export async function ensureCodacliHistory(history: HostHistory, cwd: string): Promise<CodacliHistoryHandle> {
  const path = history.getSessionFile();
  const sessionId = history.getSessionId();
  const leaf = history.getLeafId();
  const handle = { sessionId, ...(leaf === null ? {} : { leafId: leaf }) };
  const current = documents.get(history);
  if (current?.readonly) throw current.readonly;
  if (current && current.cwd !== cwd) throw historyConflict();
  if (!path) {
    if (!current) bindHistory({ cwd, bytes: codacliHistoryBytes(history) }, history, leaf);
    return { ...handle, directory: ".agent/sessions" };
  }
  return withSessionFileLock(path, () => {
    const location = historyLocation(cwd, path);
    if (current && codaHistoryVersion(current.bytes) === 2) {
      assertHistoryRevision(path, current.bytes);
      return { ...handle, ...location };
    }
    let bytes: Uint8Array;
    if (current) bytes = convertHistoryFile(cwd, path, current.legacy ?? current.bytes).bytes;
    else {
      // 新 SDK 会话可以已有模型选择、重发锚点等宿主条目，即使它还没生成磁盘文件。
      const seed = Buffer.from(encodeHistoryRows(history.snapshot()));
      let existing: Buffer | undefined;
      try { existing = readHistoryFile(path); }
      catch (error) { if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error; }
      if (existing) bytes = convertHistoryFile(cwd, path, seed).bytes;
      else {
        bytes = convertedBytes(seed, cwd);
        writeAtomicSync(path, bytes, { exclusive: true });
      }
    }
    bindHistory({ cwd, path, bytes }, history, leaf);
    return { ...handle, ...location };
  });
}

export function invalidateCodacliMemory(history: HostHistory): void {
  const doc = documents.get(history);
  if (!doc || doc.path) throw historyConflict();
  doc.turn = undefined;
  doc.readonly = Object.assign(new Error("内存会话最终快照无法确认，请关闭此会话并新建会话"), { status: 409, code: "HISTORY_READONLY" });
}

export function beginCodacliTurn(history: HostHistory): void {
  const doc = documents.get(history);
  if (!doc || doc.readonly || doc.turn || codaHistoryVersion(doc.bytes) !== 2) throw historyConflict();
  doc.turn = { leaf: history.getLeafId(), pending: [] };
}

function refreshNative(history: HostHistory, finish: boolean, leafId?: string, bytes?: Uint8Array, expectedSha256?: string): void {
  const doc = documents.get(history);
  if (!doc || doc.readonly || (doc.path ? !!bytes : !bytes) || finish && !doc.turn) throw historyConflict();
  const fresh = doc.path ? readHistoryFile(doc.path) : Buffer.from(bytes!);
  if (finish && doc.path) {
    if (doc.turn?.journal) doc.turn.journal = sealPending(doc.path, doc.turn.journal, expectedSha256 ?? "");
    if (createHash("sha256").update(fresh).digest("hex") !== expectedSha256) {
      doc.readonly = historyConflict();
      throw doc.readonly;
    }
  }
  // Rust codec 保留原始行；回灌一个过期快照、改写旧行或拿错会话时都不得替换宿主历史。
  if (!fresh.subarray(0, doc.bytes.length).equals(doc.bytes)) throw historyConflict();
  const { header, entries } = readCodaSession(fresh);
  if (header.id !== history.getSessionId() || header.workspace !== doc.cwd) throw historyConflict();
  const turn = doc.turn;
  const nativeLeaf = leafId !== undefined ? leafId : turn && fresh.length === doc.bytes.length ? turn.leaf : entries.at(-1)?.id ?? null;
  if (nativeLeaf !== null && !entries.some(entry => entry.id === nativeLeaf)) throw historyConflict();
  // 运行中 Rust 独占 CAS 写入权。附件、授权、工具组等宿主条目仍实时显示；终态一次接到最终 leaf。
  const { leaf, bytes: view } = appendPending(fresh, turn?.pending ?? [], nativeLeaf);
  if (finish && turn?.journal && doc.path) {
    assertHistoryRevision(doc.path, fresh);
    assertHistoryRevision(`${doc.path}.pending`, turn.journal);
    writeAtomicSync(doc.path, view);
    removePending(doc.path, turn.journal);
  }
  bindHistory({ ...doc, bytes: finish ? view : fresh, turn: turn && !finish ? { ...turn, leaf: nativeLeaf } : undefined }, history, leaf, view);
}

// 磁盘会话重读已提交文件；内存会话只接受由原生句柄导出的整份 JSONL。
export function refreshCodacliHistory(history: HostHistory, leafId?: string, bytes?: Uint8Array): void {
  refreshNative(history, false, leafId, bytes);
}

export function finishCodacliTurn(history: HostHistory, leafId?: string, bytes?: Uint8Array, expectedSha256?: string): void {
  refreshNative(history, true, leafId, bytes, expectedSha256);
}

export async function listHistories(cwd: string, directory: string) {
  const result: { path: string; name?: string; modified: Date; firstMessage: string; messageCount: number; parentSessionPath?: string }[] = [];
  for (const item of await readdir(directory, { withFileTypes: true })) {
    if (!item.isFile() || !/^[\w-]+\.jsonl$/.test(item.name)) continue;
    const path = join(directory, item.name);
    try {
      const rows = readStoredRows(cwd, path);
      if (rows[0]?.type !== "session") continue;
      const history = memoryHistory(cwd, rows);
      const messages = history.getEntries().filter(row => row.type === "message");
      const user = messages.find(row => row.message.role === "user")?.message;
      const firstMessage = user?.role === "user" ? typeof user.content === "string" ? user.content : user.content.flatMap(block => block.type === "text" ? [block.text] : []).join(" ") : "";
      const name = history.getSessionName();
      result.push({ path, name, modified: new Date(messages.at(-1)?.timestamp ?? rows[0].timestamp), firstMessage,
        messageCount: messages.length, parentSessionPath: history.getParentSession() });
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "ENOENT") console.warn("无法读取单个工作区会话摘要", item.name);
    }
  }
  return result;
}
