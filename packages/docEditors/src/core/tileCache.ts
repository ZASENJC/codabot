/**
 * 按字节预算 LRU 淘汰的 `ImageBitmap` Tile 缓存。
 * 每次淘汰或清空都会主动调用 `bitmap.close()` 释放 GPU / WebView 纹理内存。
 */

export interface CachedTile {
  key: string;
  revision: string;
  bitmap: ImageBitmap;
  byteSize: number;
}

export class TileCache {
  private readonly maxBytes: number;
  private readonly entries = new Map<string, CachedTile>();
  private currentBytes = 0;

  constructor(maxBytes = 128 * 1024 * 1024) {
    this.maxBytes = Math.max(4 * 1024 * 1024, maxBytes);
  }

  get sizeBytes(): number {
    return this.currentBytes;
  }

  get count(): number {
    return this.entries.size;
  }

  get(key: string): CachedTile | undefined {
    const found = this.entries.get(key);
    if (!found) return undefined;
    // 刷新 LRU 顺序
    this.entries.delete(key);
    this.entries.set(key, found);
    return found;
  }

  set(key: string, bitmap: ImageBitmap, revision: string): void {
    const existing = this.entries.get(key);
    if (existing) {
      this.currentBytes = Math.max(0, this.currentBytes - existing.byteSize);
      if (existing.bitmap !== bitmap) existing.bitmap.close();
      this.entries.delete(key);
    }

    const byteSize = Math.max(1, bitmap.width * bitmap.height * 4);
    const entry: CachedTile = { key, revision, bitmap, byteSize };
    this.entries.set(key, entry);
    this.currentBytes += byteSize;
    this.evictIfNeeded(key);
  }

  invalidatePrefix(prefix: string): void {
    for (const [key, entry] of this.entries) {
      if (key.startsWith(prefix)) {
        this.currentBytes = Math.max(0, this.currentBytes - entry.byteSize);
        entry.bitmap.close();
        this.entries.delete(key);
      }
    }
  }

  clear(): void {
    for (const entry of this.entries.values()) {
      entry.bitmap.close();
    }
    this.entries.clear();
    this.currentBytes = 0;
  }

  private evictIfNeeded(keepKey: string): void {
    while (this.currentBytes > this.maxBytes && this.entries.size > 1) {
      const oldestKey = this.entries.keys().next().value;
      if (!oldestKey || oldestKey === keepKey) break;
      const oldest = this.entries.get(oldestKey);
      if (!oldest) break;
      this.entries.delete(oldestKey);
      this.currentBytes = Math.max(0, this.currentBytes - oldest.byteSize);
      oldest.bitmap.close();
    }
  }
}

export function buildTileCacheKey(params: {
  sessionId: string;
  revision: string;
  page: number;
  zoom: number;
  dpr: number;
  tileX: number;
  tileY: number;
}): string {
  return `${params.sessionId}:${params.revision}:p${params.page}:z${params.zoom}:d${params.dpr}:${params.tileX},${params.tileY}`;
}
