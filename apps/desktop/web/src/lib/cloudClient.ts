import { clientApi } from "@coda/contracts/clientApi";
import axios from "axios";
import { watch } from "vue";
import type { SiteEntitlement } from "@coda/identity/types";
import useWorkspaceFiles from "./workspaceFiles";
import { isWeb } from "./host";
import { mobileConnection } from "./mobile";
import { logout, sessionTenant, sessionUser } from "./webSession";
import { readManifest, type TenantId } from "./projectManifest";

// 账号状态、租户选择与联网生产前的清单校验。线上接手与导出到云端已下线，工程只保存在本地文件夹。
export type { TenantId };
export type SiteId = TenantId;
export type DesktopAccount = { enabled: boolean; signedIn: boolean; tenant?: TenantId; user?: { id: string; username: string; displayName: string; email?: string; tenant?: TenantId } };

// 桌面本机接口只接受同源本机页面并校验两个头；设备令牌与云端地址都由本机服务保管，页面拿不到。
const localHeaders = { "x-coda-desktop": "1", "x-coda-workspace": "1" };
type DesktopAccountUser = NonNullable<DesktopAccount["user"]>;

let accountEpoch = 0;
let cachedDesktopAccount: { epoch: number; scopeKey: string; account: DesktopAccount } | undefined;
let invalidatedScopeKey = "";

function createStaleAccountError() {
  return Object.assign(new Error("账号查询已过期"), { name: "CanceledError", staleAccount: true as const });
}

export function isStaleAccountError(error: unknown): boolean {
  return Boolean(error && typeof error === "object" && (error as { staleAccount?: unknown }).staleAccount === true);
}

export function accountCacheRevision(): number {
  return accountEpoch;
}

export function currentAccountScopeKey(): string {
  if (isWeb) return "web";
  const conn = mobileConnection.value;
  if (conn.mode === "remote") {
    return `remote:${conn.kind ?? ""}:${conn.deviceId ?? ""}:${conn.url ?? ""}`;
  }
  return "local";
}

// 仅返回与当前连接后端与登录代次匹配的已确认展示快照；不作为权益、改绑或接力授权依据。
export function peekDesktopAccount(): DesktopAccount | undefined {
  if (isWeb) {
    const user = sessionUser();
    return user ? { enabled: true, signedIn: true, tenant: user.tenant, user } : { enabled: true, signedIn: false };
  }
  const scopeKey = currentAccountScopeKey();
  if (cachedDesktopAccount && cachedDesktopAccount.epoch === accountEpoch && cachedDesktopAccount.scopeKey === scopeKey) {
    return cachedDesktopAccount.account;
  }
  return undefined;
}

export function invalidateDesktopAccountCache(notifyModels = false) {
  accountEpoch += 1;
  cachedDesktopAccount = undefined;
  invalidatedScopeKey = "";
  if (notifyModels && typeof window !== "undefined") {
    window.dispatchEvent(new Event("coda:account-scope-changed"));
  }
}

// 幂等标记当前作用域的登录态已失效：只广播清理展示与网关模型缓存，不触发新的自动重查循环。
export function markDesktopAccountInvalidated(scopeKey = currentAccountScopeKey()) {
  const hadSignedIn = cachedDesktopAccount?.scopeKey === scopeKey && cachedDesktopAccount.account.signedIn;
  if (!hadSignedIn && invalidatedScopeKey === scopeKey) {
    return;
  }
  accountEpoch += 1;
  cachedDesktopAccount = undefined;
  invalidatedScopeKey = scopeKey;
  if (typeof window !== "undefined") {
    window.dispatchEvent(new Event("coda:account-invalidated"));
  }
}

export function syncDesktopAccountSnapshot(account: DesktopAccount, expectedRevision?: number, expectedScopeKey = currentAccountScopeKey()) {
  if (isWeb) return;
  if (expectedScopeKey !== currentAccountScopeKey()) return;
  if (expectedRevision !== undefined && expectedRevision !== accountEpoch) return;
  const hadSnapshot = cachedDesktopAccount?.scopeKey === expectedScopeKey;
  const previousUser = hadSnapshot ? cachedDesktopAccount?.account.user?.id : undefined;
  const previousTenant = hadSnapshot ? cachedDesktopAccount?.account.tenant : undefined;
  const wasSignedIn = hadSnapshot && cachedDesktopAccount?.account.signedIn === true;
  invalidatedScopeKey = account.signedIn ? "" : expectedScopeKey;
  if (!account.signedIn) {
    if (!hadSnapshot) {
      // 首次从未知状态确认为未登录：递增代次作废更早的并发在途查询，之后保持幂等。
      accountEpoch += 1;
      cachedDesktopAccount = { epoch: accountEpoch, scopeKey: expectedScopeKey, account };
      return;
    }
    if (wasSignedIn) {
      accountEpoch += 1;
      cachedDesktopAccount = { epoch: accountEpoch, scopeKey: expectedScopeKey, account };
      if (typeof window !== "undefined") window.dispatchEvent(new Event("coda:account-invalidated"));
      return;
    }
    cachedDesktopAccount = { epoch: accountEpoch, scopeKey: expectedScopeKey, account };
    return;
  }
  if (previousUser && (previousUser !== account.user?.id || previousTenant !== account.tenant)) {
    accountEpoch += 1;
    cachedDesktopAccount = { epoch: accountEpoch, scopeKey: expectedScopeKey, account };
    if (typeof window !== "undefined") window.dispatchEvent(new Event("coda:account-replaced"));
    return;
  }
  if (!wasSignedIn) {
    // 从未知或已确认未登录跃迁为已确认登录：推进代次作废更早的慢未登录响应，并同步其余已挂载组件。
    accountEpoch += 1;
    cachedDesktopAccount = { epoch: accountEpoch, scopeKey: expectedScopeKey, account };
    if (typeof window !== "undefined") window.dispatchEvent(new Event("coda:account-replaced"));
    return;
  }
  cachedDesktopAccount = { epoch: accountEpoch, scopeKey: expectedScopeKey, account };
}

// 账号状态只用于展示和清单绑定，不作为授权；真正的权限在云端按会话判定。
export async function readAccount(siteId?: TenantId): Promise<DesktopAccount> {
  // 线上 Web 的账号即页面 SSO 会话；站点由登录结果决定，不能切换。
  if (isWeb) {
    const user = sessionUser();
    return user ? { enabled: true, signedIn: true, tenant: user.tenant, user } : { enabled: true, signedIn: false };
  }
  const requestEpoch = accountEpoch;
  const scopeKey = currentAccountScopeKey();
  const client = axios.create({ baseURL: "/api/desktop/account", headers: localHeaders, timeout: 20000 });
  const params = siteId ? { siteId } : undefined;
  try {
    const { data } = await client.get<{
      data: { enabled: boolean; signedIn?: boolean; tenant?: TenantId | null; user?: DesktopAccountUser };
    }>("/status", { params });
    if (requestEpoch !== accountEpoch || scopeKey !== currentAccountScopeKey()) {
      throw createStaleAccountError();
    }
    const responseTenant = data.data.tenant ?? undefined;
    if (!data.data.enabled) {
      const disabledResult: DesktopAccount = { enabled: false, signedIn: false, tenant: responseTenant };
      syncDesktopAccountSnapshot(disabledResult, requestEpoch, scopeKey);
      return disabledResult;
    }
    if (!data.data.signedIn) {
      const signedOutResult: DesktopAccount = { enabled: true, signedIn: false, tenant: responseTenant };
      syncDesktopAccountSnapshot(signedOutResult, requestEpoch, scopeKey);
      return signedOutResult;
    }
    const user = data.data.user ?? (await client.get<{ data: DesktopAccountUser }>("/me", { params })).data.data;
    if (requestEpoch !== accountEpoch || scopeKey !== currentAccountScopeKey()) {
      throw createStaleAccountError();
    }
    const actualTenant = user.tenant ?? responseTenant;
    const signedInResult: DesktopAccount = { enabled: true, signedIn: true, tenant: actualTenant, user };
    if (actualTenant && selectedSite() !== actualTenant) {
      try { localStorage.setItem(siteKey, actualTenant); } catch { /* 存储不可用时仅本次会话有效 */ }
    }
    syncDesktopAccountSnapshot(signedInResult, requestEpoch, scopeKey);
    return signedInResult;
  } catch (error) {
    if (isStaleAccountError(error)) throw error;
    if (requestEpoch !== accountEpoch || scopeKey !== currentAccountScopeKey()) {
      throw createStaleAccountError();
    }
    if (axios.isAxiosError(error) && error.response?.status === 401) {
      markDesktopAccountInvalidated(scopeKey);
    }
    throw error;
  }
}

// 账号的实时权益（积分、套餐与充值地址），只用于展示。
export async function readEntitlement(siteId?: TenantId): Promise<SiteEntitlement | null> {
  if (isWeb) {
    try {
      const { data } = await axios.get<{ data: SiteEntitlement }>("/api/cloud/account/entitlement", { timeout: 30000 });
      return data.data;
    } catch {
      return null;
    }
  }
  const { data } = await axios.get<{ data: SiteEntitlement }>("/api/desktop/account/entitlement", {
    headers: localHeaders,
    params: siteId ? { siteId } : undefined,
    timeout: 30000,
  });
  return data.data;
}

// 退出当前账号，返回云端是否确认撤销；线上 Web 退出后整页回到登录。
export async function signOutAccount(siteId: TenantId) {
  if (isWeb) {
    await logout();
    return true;
  }
  const { data } = await axios.post<{ data: { upstreamSignedOut: boolean } }>(clientApi.desktopAccountLogout.path, { siteId }, { headers: localHeaders, timeout: 30000 });
  invalidateDesktopAccountCache();
  selectSite(siteId);
  window.dispatchEvent(new Event("coda:account-authenticated"));
  return data.data.upstreamSignedOut;
}

// 联网生产前确认清单存在；桌面来源工程跟随当前租户，以前线上接手的工程固定为清单绑定租户。
export async function prepareCloudProject(directory: string) {
  const manifest = await readManifest(useWorkspaceFiles(directory));
  if (!manifest) throw new Error("项目清单缺失，不能进行联网生产");
  return { siteId: manifest.origin === "desktop" ? selectedSite() : manifest.siteId ?? selectedSite(), manifest };
}

const siteKey = "coda.cloudSite";
// localStorage 只保存上次已知租户的展示提示，不构成身份、租户归属或授权；真实租户由已验证账号决定。
export function selectedSite(): TenantId {
  if (isWeb) return sessionTenant();
  const value = (() => { try { return localStorage.getItem(siteKey); } catch { return null; } })();
  return value === "siteA" || value === "siteB" || value === "coda" ? value : "coda";
}
export function selectSite(siteId: TenantId) {
  const changed = selectedSite() !== siteId;
  try { localStorage.setItem(siteKey, siteId); } catch { /* 存储不可用时仅本次会话有效 */ }
  if (!changed) return;
  invalidateDesktopAccountCache();
  window.dispatchEvent(new Event("coda:cloud-site-changed"));
}

if (typeof window !== "undefined") {
  window.addEventListener("coda:account-authenticated", () => invalidateDesktopAccountCache(), { capture: true });
  watch(
    () => currentAccountScopeKey(),
    (next, prev) => {
      if (next !== prev) invalidateDesktopAccountCache(true);
    },
    { flush: "sync" },
  );
}
