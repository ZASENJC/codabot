import type { HarnessRemoteFileEntry } from "@coda/contracts/harnessRemote";

// 远端文件栏的纯格式化与路径小工具（远端路径一律是 `/` 分隔的绝对路径）。

const units = ["B", "KB", "MB", "GB", "TB"];

export function formatSize(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value >= 100 ? Math.round(value) : value.toFixed(1)} ${units[unit]}`;
}

const pad = (value: number) => String(value).padStart(2, "0");

/** 同年显示「月-日 时:分」，跨年显示「年-月-日」。 */
export function formatMtime(seconds: number) {
  if (!seconds) return "";
  const date = new Date(seconds * 1000);
  const day = `${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
  return date.getFullYear() === new Date().getFullYear() ? `${day} ${pad(date.getHours())}:${pad(date.getMinutes())}` : `${date.getFullYear()}-${day}`;
}

export function joinRemote(dir: string, name: string) {
  return dir === "/" ? `/${name}` : `${dir}/${name}`;
}

export function baseName(path: string) {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
}

export type Crumb = { label: string; path: string };

/** 面包屑：根目录加逐级目录。 */
export function pathCrumbs(path: string): Crumb[] {
  const parts = path.split("/").filter(Boolean);
  return [{ label: "/", path: "/" }, ...parts.map((label, index) => ({ label, path: `/${parts.slice(0, index + 1).join("/")}` }))];
}

const imageExtensions = new Set(["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svg"]);
const archiveExtensions = new Set(["zip", "tar", "gz", "tgz", "zst", "xz", "bz2", "7z", "rar"]);
const textExtensions = new Set(["txt", "md", "log", "json", "yaml", "yml", "toml", "ini", "conf", "csv", "xml", "html", "css", "js", "ts", "vue", "py", "rs", "go", "java", "c", "h", "cpp", "sh", "sql"]);

export type FileIconKind = "dir" | "link" | "image" | "archive" | "text" | "file";

export function iconKind(entry: HarnessRemoteFileEntry): FileIconKind {
  if (entry.kind === "dir") return "dir";
  if (entry.kind === "symlink") return "link";
  const extension = entry.name.includes(".") ? entry.name.split(".").pop()!.toLowerCase() : "";
  if (imageExtensions.has(extension)) return "image";
  if (archiveExtensions.has(extension)) return "archive";
  return textExtensions.has(extension) ? "text" : "file";
}

/** 本机路径是否位于某个顶层路径之下（含自身）；兼容两种分隔符。 */
export function isUnder(path: string, root: string) {
  return path === root || path.startsWith(`${root}/`) || path.startsWith(`${root}\\`);
}
