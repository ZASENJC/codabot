import { computed, ref } from "vue";
import { ssoAdminSections } from "./adminApi";
import type { SsoAdminSection } from "./adminApi";

export type AccountView = "overview" | "wallet" | "usage" | "security";
export type PageRoute =
  | { name: "account"; view: AccountView }
  | { name: "admin"; section: SsoAdminSection };

const adminSections = new Set<SsoAdminSection>(ssoAdminSections);

const currentPath = ref(window.location.pathname);
let currentLocation = `${window.location.pathname}${window.location.search}${window.location.hash}`;
let navigationBlocked = false;

function handleBeforeUnload(event: BeforeUnloadEvent) {
  event.preventDefault();
  event.returnValue = "";
}

function readRoute(pathname = window.location.pathname): PageRoute {
  if (pathname === "/sso/admin" || pathname === "/sso/admin/") return { name: "admin", section: "users" };
  const admin = pathname.match(/^\/sso\/admin\/([^/]+)\/?$/)?.[1];
  if (admin) {
    return adminSections.has(admin as SsoAdminSection)
      ? { name: "admin", section: admin as SsoAdminSection }
      : { name: "admin", section: "users" };
  }
  if (pathname === "/sso/wallet" || pathname === "/sso/wallet/") return { name: "account", view: "wallet" };
  if (pathname === "/sso/usage" || pathname === "/sso/usage/") return { name: "account", view: "usage" };
  if (pathname === "/sso/security" || pathname === "/sso/security/") return { name: "account", view: "security" };
  return { name: "account", view: "overview" };
}

export const route = computed(() => readRoute(currentPath.value));

export function currentRoute() {
  return readRoute();
}

export function navigate(path: string, replace = false) {
  if (navigationBlocked) return;
  const target = new URL(path, window.location.origin);
  if (target.origin !== window.location.origin) return;
  if (replace) window.history.replaceState({}, "", target);
  else window.history.pushState({}, "", target);
  currentLocation = `${target.pathname}${target.search}${target.hash}`;
  currentPath.value = target.pathname;
}

export function setNavigationBlocked(blocked: boolean) {
  if (navigationBlocked === blocked) return;
  navigationBlocked = blocked;
  if (blocked) window.addEventListener("beforeunload", handleBeforeUnload);
  else window.removeEventListener("beforeunload", handleBeforeUnload);
}

const onPopState = () => {
  if (navigationBlocked) {
    // 保留仍在显示的一次性恢复码或客户端密钥，避免后退卸载页面。
    window.history.pushState({}, "", currentLocation);
    return;
  }
  currentLocation = `${window.location.pathname}${window.location.search}${window.location.hash}`;
  currentPath.value = window.location.pathname;
};
window.addEventListener("popstate", onPopState);
if (import.meta.hot) import.meta.hot.dispose(() => window.removeEventListener("popstate", onPopState));
