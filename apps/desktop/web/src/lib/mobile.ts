import { clientApi } from "@coda/contracts/clientApi";
import { computed, ref } from "vue";
import axios from "axios";
import { t, translate } from "@coda/i18n/vue";
import { isMobile, isDesktop, isRemoteConnection } from "./platform";
import { hostCapabilities } from "./host";

export type PairedConnectionSummary = {
  deviceId?: string;
  name: string;
  url: string;
  isPublic: boolean;
  shortFingerprint?: string;
};

export type MobileConnection = {
  mode: "local" | "remote";
  kind?: "direct" | "relay";
  transport?: "direct" | "lan" | "relay";
  deviceId?: string;
  name?: string;
  url?: string;
  primary?: boolean;
  primaryDirectory?: string;
  lanAddresses?: string[];
  online?: boolean | null;
  appVersion?: string;
  remoteAppVersion?: string;
  manualDisconnect?: boolean;
  pairedConnection?: PairedConnectionSummary | null;
  allowCustomModels?: boolean;
};

export type AccountRelayDevice = {
  deviceId: string;
  name: string;
  platform: string;
  appVersion: string;
  enabled: boolean;
  online: boolean;
  primary: boolean;
  primaryDirectory: string;
  lanAddresses: string[];
  connectedAt: number;
  lastSeenAt: number;
};

export type AccountRelayClient = {
  id: string;
  name: string;
  platform: string;
  appVersion: string;
  online: boolean;
  connectedDeviceId?: string;
  connectedDeviceName?: string;
  transport?: "lan" | "relay" | "direct" | "local";
  lastSeenAt: number;
};

export type AccountDevicesResponse = {
  signedIn: boolean;
  tenant: "coda" | "siteA" | "siteB" | null;
  user?: { id: string; username: string; displayName: string; email?: string; tenant?: "coda" | "siteA" | "siteB" };
  selfDevice?: AccountRelayDevice;
  localDeviceId?: string;
  localPrimary?: boolean;
  localPrimaryDirectory?: string;
  pairedConnection?: PairedConnectionSummary | null;
  devices: AccountRelayDevice[];
  clients?: AccountRelayClient[];
  error?: string;
};

export const mobileConnection = ref<MobileConnection>({ mode: isRemoteConnection ? "remote" : "local" });
export const deviceHubEnabled = ref(false);
export const deviceConnectionSupported = ref(true);
const skipAutoSyncKey = "coda.skipAutoPrimarySync";

export function getDeviceVersionWarning(appVersion?: string, remoteAppVersion?: string) {
  if (appVersion && remoteAppVersion && appVersion === remoteAppVersion) return "";
  const label = translate("内测开发版");
  const localVersion = appVersion ? `${appVersion} · ${label}` : translate("未知");
  const remoteVersion = remoteAppVersion ? `${remoteAppVersion} · ${label}` : translate("未知");
  if (!appVersion || !remoteAppVersion) return t`无法确认设备版本（本机：${localVersion}，对方：${remoteVersion}），建议双方升级到同一版本。`;
  return t`设备版本不一致（本机：${localVersion}，对方：${remoteVersion}），可能影响部分功能，建议双方升级到同一版本。`;
}
export const mobileConnectionVersionWarning = computed(() => mobileConnection.value.mode === "remote" && mobileConnection.value.online === true
  ? getDeviceVersionWarning(mobileConnection.value.appVersion, mobileConnection.value.remoteAppVersion) : "");
export const mobileConnectionLabel = computed(() => {
  if (mobileConnection.value.mode !== "remote") return deviceHubEnabled.value ? translate("设备互联 · 共享中") : translate("设备互联");
  if (mobileConnection.value.online && mobileConnectionVersionWarning.value) {
    return mobileConnection.value.appVersion && mobileConnection.value.remoteAppVersion ? translate("已连接设备 · 版本不一致") : translate("已连接设备 · 版本待确认");
  }
  if (mobileConnection.value.online === true) {
    if (mobileConnection.value.kind === "relay") {
      return mobileConnection.value.transport === "lan"
        ? translate("内网接力 · 已连接")
        : translate("云端接力 · 已连接");
    }
    return translate("已连接设备");
  }
  return mobileConnection.value.online === false ? translate("连接已断开") : translate("正在连接设备");
});
let connectionRequest: Promise<MobileConnection> | undefined;
let connectionTimer: ReturnType<typeof setTimeout> | undefined;

export async function refreshMobileConnection() {
  if (connectionRequest) return connectionRequest;
  clearTimeout(connectionTimer);
  connectionRequest = (async () => {
    const request = new AbortController();
    const requestTimeout = setTimeout(() => request.abort(), 8000);
    try {
      let data: MobileConnection = { mode: "local" };
      if (deviceConnectionSupported.value) {
        const response = await fetch(clientApi.connectionConnection.path, { cache: "no-store", signal: request.signal });
        if (response.status === 404 && !isMobile && !isDesktop) deviceConnectionSupported.value = false;
        else {
          if (!response.ok) throw new Error("无法读取设备连接状态，请重试");
          data = await response.json() as MobileConnection;
        }
      }
      if (data.mode !== "local" && data.mode !== "remote") throw new Error("设备连接状态无效，请重试");
      mobileConnection.value = data;
      if (!isMobile && data.mode === "local") {
        const status = await fetch("/api/mobileLink/status", { headers: { "x-coda-mobile-link": "1" }, cache: "no-store", signal: request.signal });
        if (status.ok) {
          const body = await status.json() as { code?: number; data?: { enabled?: boolean; hubEnabled?: boolean } };
          if (body.code !== 200) throw new Error("无法读取共享状态，请重试");
          deviceHubEnabled.value = (body.data?.hubEnabled ?? body.data?.enabled) === true;
        } else if (status.status !== 403) throw new Error("无法读取共享状态，请重试");
      } else deviceHubEnabled.value = false;
      return data;
    } catch (cause) {
      if (mobileConnection.value.mode === "remote") mobileConnection.value = { ...mobileConnection.value, online: false };
      throw cause;
    } finally {
      clearTimeout(requestTimeout);
      connectionRequest = undefined;
      if (!document.hidden) connectionTimer = setTimeout(() => { void refreshMobileConnection().catch(() => {}); }, 5000);
    }
  })();
  return connectionRequest;
}

export async function fetchAccountDevices(): Promise<AccountDevicesResponse> {
  if (!deviceConnectionSupported.value) {
    return { signedIn: false, tenant: null, devices: [] };
  }
  const { data } = await axios.get<AccountDevicesResponse>(clientApi.connectionDevices.path, { timeout: 15000 });
  return data;
}

function reloadTarget(remote: boolean) {
  const next = new URL("/", window.location.origin);
  const current = new URLSearchParams(window.location.search);
  const desktop = current.get("desktop");
  const mobile = current.get("mobile");
  if (desktop) next.searchParams.set("desktop", desktop);
  if (mobile) next.searchParams.set("mobile", mobile);
  if (remote) next.searchParams.set("remote", "1");
  return `${next.pathname}${next.search}`;
}

export async function changeDeviceConnection(
  action: "connect" | "disconnect",
  body?:
    | { qrCode: string }
    | { url: string; code: string }
    | { deviceId: string }
    | { useSavedDirect: boolean }
    | { clearSavedDirect: boolean },
) {
  if (action === "connect") {
    await refreshMobileConnection();
    try { sessionStorage.removeItem(skipAutoSyncKey); } catch { /* 忽略 */ }
  } else {
    try { sessionStorage.setItem(skipAutoSyncKey, "1"); } catch { /* 忽略 */ }
  }
  if (!deviceConnectionSupported.value) throw new Error("请使用 Coda Bot 客户端连接其他设备");
  const { data } = await axios.post<{ restart: "mobile" | "host" | "reload"; message?: string }>(`/api/connection/${action}`, body ?? {}, { headers: { "x-coda-workspace": "1" } });
  if (data?.restart !== "mobile" && data?.restart !== "host" && data?.restart !== "reload") {
    throw new Error(data?.message || "设备未返回有效的切换方式，请重试");
  }
  if (data.restart === "mobile") window.location.href = "coda://restart";
  else if (data.restart === "reload") window.location.href = reloadTarget(action === "connect");
}

let syncingPrimary = false;
export async function syncPrimaryWorkspace(force = false, forceRelay = false): Promise<boolean> {
  if (syncingPrimary || !deviceConnectionSupported.value) return false;
  if (!force) {
    if (mobileConnection.value.manualDisconnect) return false;
    const skipped = (() => { try { return sessionStorage.getItem(skipAutoSyncKey) === "1"; } catch { return false; } })();
    if (skipped) return false;
  } else {
    try { sessionStorage.removeItem(skipAutoSyncKey); } catch { /* 忽略 */ }
  }
  syncingPrimary = true;
  try {
    const conn = await refreshMobileConnection().catch(() => mobileConnection.value);
    if (!force && conn.manualDisconnect) return false;
    if (!forceRelay && conn.mode === "remote" && conn.online !== false) return false;
    // 主人主动切到另一台电脑时，本机桌面开着的模块独立窗口先按离开流程收回（保存、释放占用、确认放弃），主人取消则这次不切换。
    // 启动时的自动同步不收回：窗口刚恢复、没有未保存内容，同步失败时也不该白白关掉它们。
    if (force && isDesktop && !isRemoteConnection) {
      const { recallAllWindows } = await import("@/lib/moduleWindows");
      if (!(await recallAllWindows())) return false;
    }
    const requestBody = {
      ...(force ? { force: true } : {}),
      ...(forceRelay ? { forceRelay: true } : {}),
    };
    const { data } = await axios.post<{
      synced?: boolean;
      restart?: "mobile" | "host" | "reload";
      message?: string;
    }>("/api/connection/syncPrimary", requestBody, { headers: { "x-coda-workspace": "1" }, timeout: 15000 });
    if (data?.synced) {
      if (data.restart === "mobile") window.location.href = "coda://restart";
      else if (data.restart === "reload") window.location.href = reloadTarget(true);
      return true;
    }
    return false;
  } catch {
    return false;
  } finally {
    syncingPrimary = false;
  }
}

// 线上 Web 没有设备互联，不轮询连接状态。
if (hostCapabilities.deviceConnection) {
  document.addEventListener("visibilitychange", () => {
    clearTimeout(connectionTimer);
    if (!document.hidden) void refreshMobileConnection().catch(() => {});
  });
  window.addEventListener("pagehide", () => clearTimeout(connectionTimer));
  window.addEventListener("pageshow", () => { void refreshMobileConnection().catch(() => {}); });
  window.addEventListener("online", () => { void refreshMobileConnection().catch(() => {}); });
  window.addEventListener("coda:account-authenticated", event => {
    if ((event as CustomEvent<{ signedIn?: boolean }>).detail?.signedIn !== true) return;
    try { sessionStorage.removeItem(skipAutoSyncKey); } catch { /* 忽略 */ }
    void syncPrimaryWorkspace(true, false);
  });
  void refreshMobileConnection().then(conn => {
    if (conn.mode === "local" && !conn.manualDisconnect) void syncPrimaryWorkspace(false);
  }).catch(() => {});
}
