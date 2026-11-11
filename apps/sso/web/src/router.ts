import { computed, ref } from "vue";
import { ssoAdminSections } from "./adminApi";
import type { SsoAdminApiSection, SsoAdminSection } from "./adminApi";

export type AccountView = "overview" | "wallet" | "usage" | "security";
export type PageRoute =
  | { name: "account"; view: AccountView }
  | { name: "admin"; section: SsoAdminSection };

const adminSections = new Set<SsoAdminSection>(ssoAdminSections);

// 单项配置并入所属页面展示，旧地址打开所在页面。
export const adminMergedSections: Partial<Record<SsoAdminSection, SsoAdminApiSection[]>> = {
  users: ["registration"],
  packages: ["points", "rechargeOptions", "payment", "payAlipay", "payWechat", "payStripe"],
  clients: ["mail", "turnstile", "relay"],
};
const adminSectionHost = new Map<SsoAdminSection, SsoAdminSection>(
  Object.entries(adminMergedSections).flatMap(([host, items]) => items.map(item => [item, host as SsoAdminSection] as const)),
);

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
    if (!adminSections.has(admin as SsoAdminSection)) return { name: "admin", section: "users" };
    const section = admin as SsoAdminSection;
    return { name: "admin", section: adminSectionHost.get(section) ?? section };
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
