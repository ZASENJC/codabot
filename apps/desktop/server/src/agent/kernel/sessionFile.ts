import { parseKernelInput } from "@coda/contracts/kernelEvent";
import { sessionEntrySchema, sessionHeaderSchema, type SessionEntry, type SessionHeader } from "@coda/contracts/sessionFile";

type Fields = Record<string, unknown>;
export function fields(value: unknown): Fields {
  if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("invalid_format");
  return value as Fields;
}

// 比較十進位有效數字與位數，不把已被 JS 四捨五入的 ID、用量或審計值當成無損。
function decimal(raw: string) {
  const [mantissa, exp] = raw.toLowerCase().split("e");
  const [whole, fraction = ""] = mantissa!.replace(/^-/, "").split(".");
  const digits = (whole + fraction).replace(/^0+/, "");
  if (!digits) return raw.startsWith("-") ? "-0" : "0";
  return `${raw.startsWith("-") ? "-" : ""}${digits.replace(/0+$/, "")}e${digits.length + Number(exp || 0) - fraction.length}`;
}

export function strictRow(line: string): Fields {
  let row: unknown;
  try { row = JSON.parse(line); } catch { throw new Error("C3_INVALID_JSON"); }
  // JSON.parse 會蓋掉重複的鍵並捨入數字。語法已驗證，這裡只檢查會被它抹掉的差異。
  const levels: (Set<string> | null)[] = [];
  for (let i = 0; i < line.length;) {
    const start = i, ch = line[i++];
    if (ch === "{") levels.push(new Set());
    else if (ch === "[") levels.push(null);
    else if (ch === "}" || ch === "]") levels.pop();
    else if (ch === '"') {
      while (line[i] !== '"') i += line[i] === "\\" ? 2 : 1;
      const end = ++i;
      while (line[i] === " " || line[i] === "\t" || line[i] === "\r") i++;
      if (line[i] !== ":") continue;
      const key = JSON.parse(line.slice(start, end)) as string;
      if (!key.isWellFormed()) throw new Error("C3_INVALID_IDENTIFIER");
      const keys = levels.at(-1)!;
      if (keys.has(key)) throw new Error("duplicate_key");
      keys.add(key);
    } else if (ch === "-" || (ch! >= "0" && ch! <= "9")) {
      while (i < line.length && /[.eE0-9+-]/.test(line[i]!)) i++;
      const raw = line.slice(start, i), n = Number(raw), rendered = String(n);
      if (!Number.isFinite(n) || (rendered !== raw && decimal(raw) !== decimal(rendered))) throw new Error("lossy_number");
    }
  }
  return fields(row);
}

export function readRows(input: Uint8Array, visit: (row: Fields, index: number) => void) {
  const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
  let start = 0, index = 0;
  while (start < input.length) {
    const end = input.indexOf(10, start);
    if (end < 0) throw new Error(`line ${index + 1}: missing_final_newline`);
    try {
      let line: string;
      try { line = decoder.decode(input.subarray(start, end)); } catch { throw new Error("invalid_utf8"); }
      visit(strictRow(line), index);
    } catch (error) {
      const reason = error instanceof RangeError ? "resource_limit" : error instanceof Error ? error.message : "invalid_format";
      throw new Error(`line ${index + 1}: ${reason}`);
    }
    index++;
    start = end + 1;
  }
  if (!index) throw new Error("line 1: missing_header");
}

export function readCodaSession(input: Uint8Array, readLegacy = false) {
  let header!: SessionHeader;
  const entries: SessionEntry[] = [];
  const byId = new Map<string, SessionEntry>();
  readRows(input, (row, index) => {
    if (!index) {
      header = parseKernelInput(sessionHeaderSchema, readLegacy && row.version === 1 ? { ...row, version: 2 } : row);
      return;
    }
    const entry = parseKernelInput(sessionEntrySchema, row);
    if (entry.id === header.id || byId.has(entry.id)) throw new Error("duplicate_id");
    const previous = (id: string) => { if (!byId.has(id)) throw new Error("unknown_reference"); };
    if (entry.parentId !== null) previous(entry.parentId);
    if ("targetId" in entry) previous(entry.targetId);
    if (entry.type === "branchSummary" && entry.fromId !== "root") previous(entry.fromId);
    if (entry.type === "compaction" && entry.firstKeptEntryId !== entry.id) {
      let id = entry.parentId;
      while (id !== null && id !== entry.firstKeptEntryId) id = byId.get(id)!.parentId;
      if (id === null) throw new Error("invalid_compaction_ancestor");
    }
    entries.push(entry);
    byId.set(entry.id, entry);
  });
  return { header, entries };
}
