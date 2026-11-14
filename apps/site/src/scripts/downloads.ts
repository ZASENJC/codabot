// 下载区：版本、大小与按钮地址都来自同源的 /api/latest（src/worker.ts 现读 R2），页面不写死版本号。
// 接口失败时按钮仍指向 /download/<平台>，由 Worker 当场重定向到最新安装包；只有接口明确说某平台没有安装包时才藏起按钮。
import { currentLocale } from "./locale";

type PlatformId = "macArm64" | "windowsX64" | "linuxX64" | "androidArm64";
type LinuxPackageFormat = "deb" | "rpm" | "flatpak";
type Installer = { version: string; size: number; uploaded: string; url: string; formats?: Partial<Record<LinuxPackageFormat, Installer>> };
type Latest = { platforms: Partial<Record<PlatformId, Installer>> };

const platformNames: Record<PlatformId, string> = { macArm64: "Mac", windowsX64: "Windows", linuxX64: "Linux", androidArm64: "Android" };
const megabyte = 1024 * 1024;

// ACT: 只按 User-Agent 粗分平台，不区分 Intel Mac（Safari 的 UA 里两者一样）；猜错只影响排序与主按钮，各平台按钮都在。
function detectPlatform(): PlatformId | undefined {
  const agent = navigator.userAgent;
  if (/Android/i.test(agent)) return "androidArm64";
  if (/iPhone|iPad|iPod/i.test(agent)) return undefined;
  if (/Mac OS X|Macintosh/i.test(agent)) return "macArm64";
  if (/Windows/i.test(agent)) return "windowsX64";
  if (/Linux|X11/i.test(agent)) return "linuxX64";
  return undefined;
}

function formatDate(iso: string): string {
  const date = new Date(iso);
  if (currentLocale === "en") return date.toLocaleDateString("en-US", { month: "short", day: "numeric" });
  return `${date.getMonth() + 1} 月 ${date.getDate()} 日`;
}

function describe(installer: Installer): string {
  return `${installer.version} · ${Math.round(installer.size / megabyte)} MB · ${formatDate(installer.uploaded)}`;
}

function markCurrent(current: PlatformId | undefined): void {
  const list = document.querySelector("[data-platform-list]");
  const row = current && list?.querySelector<HTMLElement>(`[data-platform="${current}"]`);
  if (!list || !row) return;
  row.classList.add("current");
  list.prepend(row);
}

function fillHero(current: PlatformId | undefined, latest: Latest | undefined): void {
  const link = document.querySelector<HTMLAnchorElement>("[data-hero-download]");
  const label = link?.querySelector<HTMLElement>("[data-hero-label]");
  const meta = document.querySelector<HTMLElement>("[data-hero-meta]");
  if (!link || !label || !meta || !current) return;
  const installer = latest?.platforms[current];
  if (latest && !installer) return;
  link.href = `/download/${current}`;
  if (currentLocale === "en") {
    label.textContent = `Download for ${platformNames[current]}`;
    if (installer) meta.textContent = `Latest beta ${installer.version}, updated ${formatDate(installer.uploaded)}. Also on other platforms.`;
    return;
  }
  label.textContent = `下载 ${platformNames[current]} 版`;
  if (installer) meta.textContent = `最新内测版 ${installer.version}，${formatDate(installer.uploaded)}更新。也支持其他平台。`;
}

function fillRows(latest: Latest): void {
  const isEn = currentLocale === "en";
  for (const row of document.querySelectorAll<HTMLElement>("[data-platform]")) {
    const id = row.dataset.platform as PlatformId;
    const download = row.querySelector<HTMLAnchorElement>("[data-download]");
    const meta = row.querySelector<HTMLElement>("[data-meta]");
    if (!download || !meta) continue;
    const installer = latest.platforms[id];
    if (!installer) {
      row.classList.add("unavailable");
      meta.textContent = isEn ? "Not yet released" : "暂未发布";
      continue;
    }
    download.href = installer.url;
    download.setAttribute(
      "aria-label",
      isEn ? `Download for ${platformNames[id]} (${installer.version})` : `下载 ${platformNames[id]} 版 ${installer.version}`,
    );
    meta.textContent = describe(installer);
    for (const link of row.querySelectorAll<HTMLAnchorElement>("[data-linux-format]")) {
      const format = link.dataset.linuxFormat as LinuxPackageFormat;
      const variant = installer.formats?.[format];
      link.hidden = !variant;
      if (!variant) continue;
      link.href = variant.url;
      link.setAttribute(
        "aria-label",
        isEn ? `Download Linux ${format.toUpperCase()} (${variant.version})` : `下载 Linux ${format.toUpperCase()} 版 ${variant.version}`,
      );
    }
  }
}

export async function initDownloads(): Promise<void> {
  const current = detectPlatform();
  markCurrent(current);
  let latest: Latest | undefined;
  try {
    const response = await fetch("/api/latest", { headers: { Accept: "application/json" } });
    if (response.ok) latest = await response.json() as Latest;
  } catch {
    // 接口不可用时保留 /download/<平台> 链接，由 Worker 重定向。
  }
  fillHero(current, latest);
  if (latest) fillRows(latest);
}
