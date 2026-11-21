import type { FileEntry } from "@earendil-works/pi-coding-agent";

// 舊 pi 歷史的唯讀投影。略過損壞行，不代表完整有效；不可用於轉檔或寫回。
export function parseSessionEntries(content: string): FileEntry[] {
  const entries: FileEntry[] = [];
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
