import { isDesktop } from "./platform";

const externalProtocols = new Set(["http:", "https:", "mailto:"]);

export function openExternalUrl(url: string): boolean {
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return false;
  }
  if (!externalProtocols.has(parsed.protocol)) return false;
  const opened = window.open(parsed.href, "_blank");
  if (opened) opened.opener = null;
  return true;
}

function selectionIntersects(anchor: HTMLAnchorElement): boolean {
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed || !selection.toString().trim() || !selection.rangeCount) return false;
  return selection.getRangeAt(0).intersectsNode(anchor);
}

function findExternalLink(event: MouseEvent): { anchor: HTMLAnchorElement; url: URL } | undefined {
  const anchor = event.composedPath().find((node): node is HTMLAnchorElement => node instanceof HTMLAnchorElement);
  if (!anchor || anchor.hasAttribute("download")) return undefined;
  const rawHref = anchor.getAttribute("href")?.trim();
  if (!rawHref || rawHref.startsWith("#")) return undefined;
  let url: URL;
  try {
    url = new URL(anchor.href);
  } catch {
    return undefined;
  }
  if (!externalProtocols.has(url.protocol)) return undefined;
  const isSameOrigin = url.origin === window.location.origin;
  if (isSameOrigin && anchor.target.toLowerCase() !== "_blank") return undefined;
  return { anchor, url };
}

/**
 * 桌面外壳（Tauri 2）关闭了 opener 插件的 JS 链接注入；在 macOS WKWebView 中点击 `<a target="_blank">`
 * 会先触发 `on_navigation` 并被回环导航白名单取消，永远到不了 `on_new_window`。
 * 在桌面页冒泡阶段统一接管未被业务组件消费的外部 `<a>` 点击（含中键与 ⌘/Ctrl 点击），
 * 经 `window.open(..., "_blank")` 交由外壳 `on_new_window` 直接用本机默认外部浏览器打开。
 */
export function registerExternalLinks(): () => void {
  if (!isDesktop) return () => {};

  const handleClick = (event: MouseEvent) => {
    if (event.defaultPrevented || event.button !== 0 || event.altKey) return;
    const hit = findExternalLink(event);
    if (!hit) return;
    // 可编辑区（TipTap 等编辑器）里单击链接是为了放光标改文字，只有 ⌘/Ctrl 点击才外开。
    if (hit.anchor.isContentEditable && !event.metaKey && !event.ctrlKey) return;
    event.preventDefault();
    if (event.detail > 0 && selectionIntersects(hit.anchor)) return;
    openExternalUrl(hit.url.href);
  };

  const handleAuxClick = (event: MouseEvent) => {
    if (event.defaultPrevented || event.button !== 1 || event.altKey) return;
    const hit = findExternalLink(event);
    if (!hit) return;
    event.preventDefault();
    openExternalUrl(hit.url.href);
  };

  document.addEventListener("click", handleClick);
  document.addEventListener("auxclick", handleAuxClick);
  return () => {
    document.removeEventListener("click", handleClick);
    document.removeEventListener("auxclick", handleAuxClick);
  };
}
