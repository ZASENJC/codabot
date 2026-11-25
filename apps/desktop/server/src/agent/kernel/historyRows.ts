import type { HostHistoryRow } from "@coda/agent-kernel";

// 舊 pi 歷史的唯讀投影。略過損壞行，不代表完整有效；不可用於轉檔或寫回。
export function readHistoryRows(content: string): HostHistoryRow[] {
  const entries: HostHistoryRow[] = [];
  for (const line of content.trim().split("\n")) {
    if (!line.trim()) continue;
    try {
      entries.push(JSON.parse(line));
    } catch {
      // 不讓單一損壞行遮住後續歷史。
    }
  }
  return entries;
}

export function encodeHistoryRows(rows: HostHistoryRow[]): string {
  return rows.map(entry => JSON.stringify(entry)).join("\n") + "\n";
}
