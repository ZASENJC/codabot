export function formatShortPath(directory: string): string {
  const normalized = directory.replace(/\\/g, "/").replace(/\/+$/, "");
  if (!normalized) return directory;
  const homeMatch = /^(?:\/Users\/[^/]+|\/home\/[^/]+|[A-Za-z]:\/Users\/[^/]+)(?:\/(.*))?$/.exec(normalized);
  if (homeMatch) {
    const rest = homeMatch[1];
    if (!rest) return "~";
    const segments = rest.split("/").filter(Boolean);
    return segments.length <= 2 ? `~/${segments.join("/")}` : `~/…/${segments.slice(-2).join("/")}`;
  }
  const segments = normalized.split("/").filter(Boolean);
  if (segments.length <= 3) return normalized;
  return `…/${segments.slice(-2).join("/")}`;
}

export function projectBaseName(directory: string): string {
  if (!directory) return "";
  return directory.split(/[\\/]/).filter(Boolean).at(-1) || directory;
}

export function splitFilePath(relPath: string): { name: string; dir: string } {
  const normalized = relPath.replace(/\\/g, "/").replace(/^\/+/, "");
  const idx = normalized.lastIndexOf("/");
  if (idx < 0) return { name: normalized, dir: "" };
  return { name: normalized.slice(idx + 1), dir: normalized.slice(0, idx) };
}

export function formatShortTime(iso?: string): string {
  if (!iso) return "";
  const ts = Date.parse(iso);
  if (!Number.isFinite(ts)) return "";
  const diffSec = Math.max(0, Math.floor((Date.now() - ts) / 1000));
  if (diffSec < 60) return "now";
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin}m`;
  const diffHour = Math.floor(diffMin / 60);
  if (diffHour < 24) return `${diffHour}h`;
  const diffDay = Math.floor(diffHour / 24);
  if (diffDay < 7) return `${diffDay}d`;
  const diffWeek = Math.floor(diffDay / 7);
  if (diffDay < 30) return `${diffWeek}w`;
  const diffMonth = Math.floor(diffDay / 30);
  if (diffDay < 365) return `${diffMonth}mo`;
  return `${Math.floor(diffDay / 365)}y`;
}

export function mediaKindForPath(path: string): "image" | "video" | "audio" | null {
  const ext = path.split(".").pop()?.toLowerCase() ?? "";
  if (["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico", "avif"].includes(ext)) return "image";
  if (["mp4", "webm", "mov", "m4v", "ogv"].includes(ext)) return "video";
  if (["mp3", "wav", "ogg", "m4a", "flac", "aac", "opus"].includes(ext)) return "audio";
  return null;
}

export function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}
