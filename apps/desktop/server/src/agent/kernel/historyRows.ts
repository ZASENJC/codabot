import type { HostHistoryRow } from "@coda/agent-kernel";
import { projectSession } from "./legacyPi/projection";
import { piVersion, upgradePiRows } from "./legacyPi/legacy";
import { readCodaSession } from "./sessionFile";

export function historyHeader(input: Uint8Array): Record<string, unknown> | undefined {
  const end = input.indexOf(10);
  try { return JSON.parse(new TextDecoder().decode(end < 0 ? input : input.subarray(0, end))); }
  catch { return undefined; }
}

export function codaHistoryVersion(input: Uint8Array): number | undefined {
  const header = historyHeader(input);
  return header?.format === "codaSession" ? Number(header.version) : undefined;
}

export function oldPiHistory(input: Uint8Array): boolean {
  const version = piVersion(historyHeader(input));
  return version === 1 || version === 2;
}

// 旧 pi 以只读方式尽量显示，忽略损坏行；转换和写入必须单独对原始字节做严格预检。
export function readHistoryRows(content: string | Uint8Array): HostHistoryRow[] {
  const bytes = typeof content === "string" ? new TextEncoder().encode(content) : content;
  const version = codaHistoryVersion(bytes);
  if (version !== undefined) {
    const { header, entries } = readCodaSession(bytes, version === 1);
    return projectSession(header, entries);
  }
  const rows: HostHistoryRow[] = [];
  for (const line of (typeof content === "string" ? content : new TextDecoder().decode(content)).split("\n")) {
    if (!line.trim()) continue;
    try { rows.push(JSON.parse(line)); } catch { /* 单行损坏不遮住后续消息。 */ }
  }
  // 损坏的环或重复 ID 绝不能交给 SDK 遍历；只读时仍能显示不受影响的分支。
  if (rows[0]?.type !== "session") return [];
  const upgraded = upgradePiRows(rows as Record<string, unknown>[], false) as HostHistoryRow[];
  const seen = new Set<string>();
  return upgraded.filter((row, index) => {
    if (!index) return true;
    if (!row || row.type === "session" || !row.id || seen.has(row.id) || row.parentId !== null && !seen.has(row.parentId)) return false;
    seen.add(row.id);
    return true;
  });
}

export function encodeHistoryRows(rows: HostHistoryRow[]): string {
  return rows.map(entry => JSON.stringify(entry)).join("\n") + "\n";
}
