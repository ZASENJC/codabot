import axios from "axios";
import type { SiteEntitlement } from "@coda/identity/types";
import useWorkspaceFiles from "./workspaceFiles";
import { isWeb } from "./host";
import { logout, sessionTenant, sessionUser } from "./webSession";
import { readManifest, type TenantId } from "./projectManifest";

// 账号状态、租户选择与联网生产前的清单校验。线上接手与导出到云端已下线，工程只保存在本地文件夹。
export type { TenantId };
export type SiteId = TenantId;
export type DesktopAccount = { enabled: boolean; signedIn: boolean; tenant?: TenantId; user?: { id: string; username: string; displayName: string; email?: string; tenant?: TenantId } };

// 桌面本机接口只接受同源本机页面并校验两个头；设备令牌与云端地址都由本机服务保管，页面拿不到。
const localHeaders = { "x-coda-desktop": "1", "x-coda-workspace": "1" };

// 账号状态只用于展示和清单绑定，不作为授权；真正的权限在云端按会话判定。
export async function readAccount(siteId?: TenantId): Promise<DesktopAccount> {
  // 线上 Web 的账号即页面 SSO 会话；站点由登录结果决定，不能切换。
  if (isWeb) {
    const user = sessionUser();
    return user ? { enabled: true, signedIn: true, tenant: user.tenant, user } : { enabled: true, signedIn: false };
  }
  const client = axios.create({ baseURL: "/api/desktop/account", headers: localHeaders, timeout: 20000 });
  const params = siteId ? { siteId } : undefined;
  const { data } = await client.get<{ data: { enabled: boolean; signedIn?: boolean; tenant?: TenantId } }>("/status", { params });
  if (!data.data.enabled) return { enabled: false, signedIn: false, tenant: data.data.tenant };
  if (!data.data.signedIn) return { enabled: true, signedIn: false, tenant: data.data.tenant };
  const { data: me } = await client.get<{ data: { id: string; username: string; displayName: string; email?: string; tenant?: TenantId } }>("/me", { params });
  const actualTenant = me.data.tenant ?? data.data.tenant;
  if (actualTenant && selectedSite() !== actualTenant) {
    try { localStorage.setItem(siteKey, actualTenant); } catch { /* 存储不可用时仅本次会话有效 */ }
  }
  return { enabled: true, signedIn: true, tenant: actualTenant, user: me.data };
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
  const { data } = await axios.post<{ data: { upstreamSignedOut: boolean } }>("/api/desktop/account/logout", { siteId }, { headers: localHeaders, timeout: 30000 });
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
  try { localStorage.setItem(siteKey, siteId); } catch { /* 存储不可用时仅本次会话有效 */ }
  window.dispatchEvent(new Event("coda:cloud-site-changed"));
}
