export type Locale = "zh" | "en";

const cookieName = "codaLang";
const cookieMaxAge = 60 * 60 * 24 * 365;

export const currentLocale: Locale = document.documentElement.lang.toLowerCase().startsWith("en") ? "en" : "zh";

export function readLangCookie(): Locale | undefined {
  for (const part of document.cookie.split(";")) {
    const [rawKey, rawValue] = part.trim().split("=");
    if (rawKey !== cookieName) continue;
    if (rawValue === "en" || rawValue === "zh") return rawValue;
  }
  return undefined;
}

export function writeLangCookie(locale: Locale): void {
  const secure = location.protocol === "https:" ? "; Secure" : "";
  document.cookie = `${cookieName}=${locale}; Path=/; Max-Age=${cookieMaxAge}; SameSite=Lax${secure}`;
}

export function prefersEnglish(): boolean {
  const saved = readLangCookie();
  if (saved) return saved === "en";
  const languages = navigator.languages?.length ? navigator.languages : [navigator.language];
  let hasSpecificTag = false;
  for (const raw of languages) {
    const tag = raw?.trim().toLowerCase();
    if (!tag || tag === "*") continue;
    hasSpecificTag = true;
    if (tag === "zh" || tag.startsWith("zh-")) return false;
    if (tag === "en" || tag.startsWith("en-")) return true;
  }
  return hasSpecificTag;
}

// 切换语言时写入 Cookie 并保留当前章节锚点（如 #download），方便访客留在原阅读位置。
export function initLangSwitch(): void {
  for (const link of document.querySelectorAll<HTMLAnchorElement>("[data-lang-switch]")) {
    link.addEventListener("click", event => {
      if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      const target = link.dataset.langSwitch;
      if (target !== "en" && target !== "zh") return;
      event.preventDefault();
      writeLangCookie(target);
      const base = target === "en" ? "/en/" : "/";
      location.assign(`${base}${location.hash}`);
    });
  }
}
