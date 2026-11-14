import { prefersEnglish } from "./locale";

// 根级未知路径由 404.html 兜底：若访客落在 /en/* 或浏览器偏好英文，即时切换为英文提示。
if (location.pathname === "/en" || location.pathname.startsWith("/en/") || prefersEnglish()) {
  document.documentElement.lang = "en";
  document.title = "Page Not Found · Coda Bot";
  const heading = document.querySelector<HTMLElement>("[data-not-found-title]");
  const action = document.querySelector<HTMLAnchorElement>("[data-not-found-home]");
  if (heading) {
    const dot = document.createElement("em");
    dot.textContent = ".";
    heading.replaceChildren("Nothing here", dot);
  }
  if (action) {
    action.textContent = "Back to home";
    action.href = "/en/";
  }
}
