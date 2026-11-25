import { readRows } from "../sessionFile";
import { convertPiSession } from "./convert";

type Row = Record<string, unknown>;

export function piVersion(header?: Row): unknown {
  if (header?.type !== "session" || Object.hasOwn(header, "format")) return undefined;
  return Object.hasOwn(header, "version") ? header.version : 1;
}

// pi v1 是线性序列，compaction 使用包含 header 的物理行索引。生成稳定 ID，使只读打开、重发、实际转换引用同一节点。
export function upgradePiRows(rows: Row[], strict: boolean): Row[] {
  const header = rows[0];
  const version = piVersion(header);
  if (!header || version !== 1 && version !== 2) return rows;
  const id = (index: number) => `v1-${index}` === header.id ? `v1-${index}-entry` : `v1-${index}`;
  return rows.map((row, index) => {
    if (!index) return { ...header, version: 3 };
    if (!row || typeof row !== "object" || row.type === "session") {
      if (strict) throw new Error(`line ${index + 1}: invalid_entry`);
      return {};
    }
    const message = row.message as Record<string, unknown> | undefined;
    if (!strict && row.type === "message" && message?.role === "hookMessage") row = { ...row, message: { ...message, role: "custom" } };
    if (version === 2) return row;
    if (strict && (Object.hasOwn(row, "id") || Object.hasOwn(row, "parentId"))) throw new Error(`line ${index + 1}: conflicting_v1_ids`);
    const entry: Row = { ...row, id: id(index), parentId: index === 1 ? null : id(index - 1) };
    if (row.type === "compaction") {
      const kept = row.firstKeptEntryIndex;
      if (typeof kept !== "number" || !Number.isInteger(kept) || kept < 1 || kept > index || Object.hasOwn(row, "firstKeptEntryId")) {
        if (strict) throw new Error(`line ${index + 1}: invalid_v1_compaction`);
      } else {
        entry.firstKeptEntryId = id(kept);
        delete entry.firstKeptEntryIndex;
      }
    }
    return entry;
  });
}

export function convertProductPiSession(input: Uint8Array): Uint8Array {
  let version: unknown;
  const rows: Row[] = [];
  readRows(input, (row, index) => {
    if (!index) version = piVersion(row);
    if (version === 1 || version === 2) rows.push(row);
  });
  if (!rows.length) return convertPiSession(input);
  const upgraded = upgradePiRows(rows, true);
  return convertPiSession(Buffer.from(upgraded.map(row => JSON.stringify(row)).join("\n") + "\n"));
}
