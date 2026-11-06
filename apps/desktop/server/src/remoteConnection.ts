import express from "express";
import { request as httpRequest } from "node:http";
import type { IncomingMessage } from "node:http";
import { request as httpsRequest } from "node:https";
import { resolve } from "node:path";
import { isIP } from "node:net";
import { readFile, rm, writeAtomic } from "@coda/file";
import { getLocale, languageRequest, translateError, translateMessage } from "./lib/i18n";

type DirectRemoteConnection = {
  kind?: "direct";
  url: string;
  name: string;
  deviceToken: string;
  appVersion?: string;
};

type RelayRemoteConnection = {
  kind: "relay";
  url: string;
  name: string;
  deviceId: string;
  appVersion?: string;
  primary?: boolean;
  primaryDirectory?: string;
  lanAddresses?: string[];
};

type RemoteConnection = DirectRemoteConnection | RelayRemoteConnection;

function readAppVersion(value: unknown) {
  return typeof value === "string" && /^[\w.+-]{1,64}$/.test(value) ? value : undefined;
}

function readLanAddresses(value: unknown): string[] {
  if (!Array.isArray(value)) return [];
  const result: string[] = [];
  for (const item of value) {
    if (typeof item === "string" && /^http:\/\/(?:\d{1,3}\.){3}\d{1,3}:\d{1,5}$/.test(item) && !result.includes(item)) {
      result.push(item);
      if (result.length >= 16) break;
    }
  }
  return result;
}

function serverUrl(value: unknown) {
  if (typeof value !== "string" || value.length > 2048) throw new Error("连接地址无效");
  const source = value.trim();
  const bare = !/^[a-z][\w+.-]*:\/\//i.test(source);
  let url = new URL(bare ? `https://${source}` : source);
  const privateHost = isIP(url.hostname) === 4 && /^(127\.|10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.|100\.(6[4-9]|[7-9]\d|1[01]\d|12[0-7])\.)/.test(url.hostname) || url.hostname === "localhost";
  if (bare && privateHost) url = new URL(`http://${source}`);
  if ((url.protocol !== "https:" && !(url.protocol === "http:" && privateHost))
    || url.username || url.password || url.pathname !== "/" || url.search || url.hash) {
    throw new Error("请使用局域网 HTTP 地址或公网 HTTPS 地址，且不包含路径");
  }
  return url.origin;
}

async function probeRelayLan(
  deviceId: string,
  candidates: string[],
  token: string,
  signal?: AbortSignal,
): Promise<{ url: string; appVersion?: string; primary?: boolean; primaryDirectory?: string } | undefined> {
  for (const candidate of candidates) {
    try {
      const timeout = AbortSignal.timeout(1000);
      const res = await fetch(`${candidate}/api/cloud/relay/ping`, {
        method: "GET",
        headers: {
          Accept: "application/json",
          Authorization: `Bearer ${token}`,
          "x-coda-relay-device": deviceId,
        },
        redirect: "error",
        signal: signal ? AbortSignal.any([signal, timeout]) : timeout,
      });
      if (!res.ok) continue;
      const body = await res.json() as {
        code?: number;
        data?: { deviceId?: unknown; appVersion?: unknown; primary?: unknown; primaryDirectory?: unknown };
      };
      if (body.code === 200 && body.data?.deviceId === deviceId) {
        return {
          url: candidate,
          appVersion: readAppVersion(body.data.appVersion),
          primary: body.data.primary === true,
          primaryDirectory: typeof body.data.primaryDirectory === "string" ? body.data.primaryDirectory : "",
        };
      }
    } catch {
      // 当前局域网候选地址不可达，继续尝试下一个地址或回退云端中继。
    }
  }
  return undefined;
}

export async function createRemoteConnection(directory: string, options: {
  deviceName?: string;
  appVersion?: string;
  validateTarget?: (url: string) => void;
  onChange?: (remote: boolean) => Promise<void>;
  restart?: () => void;
  reload?: boolean;
} = {}) {
  if (!process.env.CODA_DATA_DIR) process.env.CODA_DATA_DIR = resolve(directory);
  const desktopAccount = await import("./utils/desktop/account");
  const { getCloudRelayConfig } = await import("./utils/mobileLink/cloudRelay");
  const path = resolve(directory, "mobileConnection.json");
  const directPath = resolve(directory, "directConnection.json");
  let connection: RemoteConnection | undefined;
  let savedDirect: DirectRemoteConnection | undefined;
  let savedText: string | undefined;
  try {
    const rawDirect = JSON.parse(await readFile(directPath, "utf8"));
    if (
      typeof rawDirect?.deviceToken === "string" &&
      /^[\w-]{32,256}$/.test(rawDirect.deviceToken) &&
      typeof rawDirect?.name === "string"
    ) {
      savedDirect = {
        kind: "direct",
        url: serverUrl(rawDirect.url),
        deviceToken: rawDirect.deviceToken,
        name: rawDirect.name.slice(0, 128),
        appVersion: readAppVersion(rawDirect.appVersion),
      };
    }
  } catch {
    // 忽略未保存或损坏的配对记录
  }
  try {
    savedText = await readFile(path, "utf8");
    const saved = JSON.parse(savedText);
    if (saved.kind === "relay") {
      if (typeof saved.deviceId !== "string" || !/^[0-9a-f-]{36}$/.test(saved.deviceId) || typeof saved.name !== "string") {
        throw new Error("设备连接配置无效");
      }
      connection = {
        kind: "relay",
        url: serverUrl(saved.url),
        deviceId: saved.deviceId,
        name: saved.name.slice(0, 128),
        appVersion: readAppVersion(saved.appVersion),
        primary: saved.primary === true,
        primaryDirectory: typeof saved.primaryDirectory === "string" ? saved.primaryDirectory.slice(0, 4096) : "",
        lanAddresses: readLanAddresses(saved.lanAddresses),
      };
    } else {
      if (typeof saved.deviceToken !== "string" || !/^[\w-]{32,256}$/.test(saved.deviceToken) || typeof saved.name !== "string") {
        throw new Error("设备连接配置无效");
      }
      connection = {
        kind: "direct",
        url: serverUrl(saved.url),
        deviceToken: saved.deviceToken,
        name: saved.name.slice(0, 128),
        appVersion: readAppVersion(saved.appVersion),
      };
      if (!savedDirect) {
        savedDirect = connection;
        await writeAtomic(directPath, JSON.stringify(savedDirect), { mode: 0o600 }).catch(() => {});
      }
    }
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
  }
  async function probeDirect(target: DirectRemoteConnection): Promise<boolean> {
    try {
      const result = await fetch(`${target.url}/api/mobileLink/heartbeat`, {
        headers: { "X-CODA-Device-Token": target.deviceToken, "X-CODA-App-Version": readAppVersion(options.appVersion) ?? "" },
        redirect: "error",
        signal: AbortSignal.timeout(2500),
      });
      const body = await result.json() as { code?: number };
      return result.ok && body.code === 200;
    } catch {
      return false;
    }
  }
  const pairedSummary = () => savedDirect
    ? {
        name: savedDirect.name,
        url: savedDirect.url,
        isPublic: savedDirect.url.startsWith("https://"),
      }
    : null;
  let active = connection;
  const appVersion = readAppVersion(options.appVersion);
  let remoteAppVersion = active?.appVersion;
  let activeLanUrl: string | undefined;
  const restart = options.restart ? "host" : options.reload ? "reload" : "mobile";
  let changing = false;
  let online: boolean | null = null;
  let lastSuccess = 0;
  let heartbeatController: AbortController | undefined;
  async function refreshConnection() {
    const current = active;
    if (!current || heartbeatController) return;
    const controller = new AbortController();
    heartbeatController = controller;
    try {
      if (current.kind === "relay") {
        const creds = await desktopAccount.currentWorkbenchCredentials().catch(() => null);
        if (!creds) {
          activeLanUrl = undefined;
          online = false;
          return;
        }
        const listed = await desktopAccount.listRelayDevices().catch(() => null);
        const device = listed?.signedIn ? listed.devices.find(item => item.deviceId === current.deviceId) : undefined;
        if (device) {
          if (device.lanAddresses.length) current.lanAddresses = device.lanAddresses;
          current.primary = device.primary;
          if (device.primaryDirectory) current.primaryDirectory = device.primaryDirectory;
          if (device.online && !device.enabled) {
            await desktopAccount.enableRelayDevice(current.deviceId).catch(() => undefined);
          }
        }
        const candidates = [
          ...(activeLanUrl ? [activeLanUrl] : []),
          ...(current.lanAddresses ?? []).filter(addr => addr !== activeLanUrl),
        ];
        const lanHit = candidates.length
          ? await probeRelayLan(current.deviceId, candidates, creds.token, controller.signal)
          : undefined;
        if (lanHit) {
          activeLanUrl = lanHit.url;
          online = true;
          lastSuccess = Date.now();
          remoteAppVersion = lanHit.appVersion ?? readAppVersion(device?.appVersion) ?? remoteAppVersion;
          if (lanHit.primary !== undefined) current.primary = lanHit.primary;
          if (lanHit.primaryDirectory) current.primaryDirectory = lanHit.primaryDirectory;
        } else {
          activeLanUrl = undefined;
          online = Boolean(device?.online);
          if (online) {
            lastSuccess = Date.now();
            remoteAppVersion = readAppVersion(device?.appVersion) ?? remoteAppVersion;
          }
        }
      } else {
        const result = await fetch(`${current.url}/api/mobileLink/heartbeat`, {
          headers: { "X-CODA-Device-Token": current.deviceToken, "X-CODA-App-Version": appVersion ?? "" }, redirect: "error",
          signal: AbortSignal.any([controller.signal, AbortSignal.timeout(3000)]),
        });
        const body = await result.json() as { code?: number; data?: { appVersion?: unknown } };
        online = result.ok && body.code === 200;
        if (online) {
          lastSuccess = Date.now();
          remoteAppVersion = readAppVersion(body.data?.appVersion);
        }
      }
    } catch {
      activeLanUrl = undefined;
      online = false;
    } finally {
      heartbeatController = undefined;
    }
  }
  const heartbeatTimer = setInterval(() => {
    if (active) void refreshConnection();
  }, 5000);
  heartbeatTimer.unref();
  if (active) void refreshConnection();
  const status = () => active
    ? {
        mode: "remote" as const,
        kind: active.kind === "relay" ? "relay" as const : "direct" as const,
        transport: active.kind === "relay" ? (activeLanUrl ? "lan" as const : "relay" as const) : "direct" as const,
        name: active.name,
        url: active.kind === "relay" ? (activeLanUrl || active.url) : active.url,
        ...(active.kind === "relay"
          ? {
              deviceId: active.deviceId,
              primary: active.primary === true,
              primaryDirectory: active.primaryDirectory || "",
              lanAddresses: active.lanAddresses ?? [],
            }
          : {}),
        appVersion,
        remoteAppVersion,
        online: online === true ? Date.now() - lastSuccess < 15000 : online,
        pairedConnection: pairedSummary(),
        allowCustomModels: active.kind !== "relay",
      }
    : {
        mode: "local" as const,
        appVersion,
        pairedConnection: pairedSummary(),
        allowCustomModels: true,
      };
  const router = express.Router();
  router.use(languageRequest);
  async function saveConnection(value?: RemoteConnection) {
    const previous = savedText;
    const next = value ? JSON.stringify(value) : undefined;
    if (next) await writeAtomic(path, next, { mode: 0o600 });
    else await rm(path, { force: true });
    if (value && value.kind !== "relay") {
      savedDirect = value;
      await writeAtomic(directPath, JSON.stringify(value), { mode: 0o600 }).catch(() => {});
    }
    try {
      // 写入让出事件循环后也要复检，不能在配对期间开启共享后自动停掉它。
      if (value) options.validateTarget?.(value.url);
      await options.onChange?.(Boolean(value));
      savedText = next;
      active = value;
      activeLanUrl = undefined;
      remoteAppVersion = value?.appVersion;
      online = null;
      if (value) void refreshConnection();
    } catch (error) {
      if (previous) await writeAtomic(path, previous, { mode: 0o600 });
      else await rm(path, { force: true });
      throw error;
    }
  }
  function completeChange(
    response: express.Response,
    value: { mode: string; url?: string; name?: string; deviceId?: string; primaryDirectory?: string; synced?: boolean },
  ) {
    if (options.restart) {
      let restarted = false;
      const restartHost = () => {
        if (restarted) return;
        restarted = true;
        clearTimeout(timer);
        options.restart?.();
      };
      // 已提交的切换必须完成；Bun 中请求被取消时可能不再触发 finish/close。
      const timer = setTimeout(restartHost, 500);
      timer.unref();
      response.once("finish", restartHost);
    }
    response.json({ ...value, restart });
  }
  router.get("/connection", (_request, response) => { response.json(status()); });
  router.get("/devices", async (_request, response) => {
    const relayConfig = getCloudRelayConfig();
    try {
      const listed = await desktopAccount.listRelayDevices(relayConfig.deviceId);
      response.json({
        ...listed,
        localDeviceId: relayConfig.deviceId,
        localPrimary: relayConfig.primaryWorkspace,
        localPrimaryDirectory: relayConfig.primaryDirectory,
        pairedConnection: pairedSummary(),
      });
    } catch (error) {
      const current = await desktopAccount.currentAccount().catch(() => ({ signedIn: false, tenant: null }));
      response.json({
        ...current,
        localDeviceId: relayConfig.deviceId,
        localPrimary: relayConfig.primaryWorkspace,
        localPrimaryDirectory: relayConfig.primaryDirectory,
        pairedConnection: pairedSummary(),
        devices: [],
        error: error instanceof Error ? translateError(error) : translateMessage("获取已登录设备失败"),
      });
    }
  });
  router.use(express.json({ limit: "8kb" }));
  router.use((request, response, next) => {
    if (request.get("x-coda-workspace") !== "1") return void response.sendStatus(403);
    if (changing) return void response.status(409).json({ message: translateMessage("正在切换连接，请稍候") });
    next();
  });
  async function connectToRelayDevice(deviceId: string) {
    const origin = serverUrl(desktopAccount.workbenchOrigin());
    options.validateTarget?.(origin);
    const enabledDevice = await desktopAccount.enableRelayDevice(deviceId);
    const listed = await desktopAccount.listRelayDevices().catch(() => null);
    const fullDevice = listed?.devices.find(item => item.deviceId === deviceId) ?? enabledDevice;
    const lanAddresses = fullDevice.lanAddresses.length ? fullDevice.lanAddresses : enabledDevice.lanAddresses;
    const primary = fullDevice.primary || enabledDevice.primary;
    const primaryDirectory = fullDevice.primaryDirectory || enabledDevice.primaryDirectory;
    await saveConnection({
      kind: "relay",
      url: origin,
      deviceId: enabledDevice.deviceId,
      name: enabledDevice.name.slice(0, 128),
      appVersion: readAppVersion(enabledDevice.appVersion),
      primary,
      primaryDirectory,
      lanAddresses,
    });
    if (lanAddresses.length) {
      const creds = await desktopAccount.currentWorkbenchCredentials().catch(() => null);
      if (creds) {
        const lanHit = await probeRelayLan(enabledDevice.deviceId, lanAddresses, creds.token);
        if (lanHit && active?.kind === "relay" && active.deviceId === enabledDevice.deviceId) {
          activeLanUrl = lanHit.url;
          online = true;
          lastSuccess = Date.now();
        }
      }
    }
    return {
      url: activeLanUrl || origin,
      name: enabledDevice.name,
      deviceId: enabledDevice.deviceId,
      primaryDirectory,
    };
  }
  router.post("/syncPrimary", async (request, response) => {
    const forceRelay = request.body?.forceRelay === true;
    const relayConfig = getCloudRelayConfig();
    if (relayConfig.primaryWorkspace) {
      response.json({ synced: false, reason: "selfPrimary" });
      return;
    }
    changing = true;
    try {
      // 若用户配置了内/公网配对连接且当前可达，默认优先走用户配对连接（同时允许自定义模型与账号模型）。
      if (!forceRelay && active && active.kind !== "relay") {
        const directOk = await probeDirect(active);
        if (directOk) {
          online = true;
          lastSuccess = Date.now();
          response.json({
            synced: false,
            alreadyConnected: true,
            reason: "preferDirect",
            name: active.name,
            url: active.url,
          });
          return;
        }
      }
      if (!forceRelay && !active && savedDirect) {
        const directOk = await probeDirect(savedDirect);
        if (directOk) {
          await saveConnection(savedDirect);
          completeChange(response, {
            synced: true,
            mode: "remote",
            url: savedDirect.url,
            name: savedDirect.name,
          });
          return;
        }
      }
      const listed = await desktopAccount.listRelayDevices(relayConfig.deviceId);
      if (!listed.signedIn) {
        response.json({ synced: false, reason: "unsigned" });
        return;
      }
      const primaryDevice = listed.devices.find(item => item.primary && item.online);
      if (!primaryDevice) {
        response.json({ synced: false, reason: "noPrimary" });
        return;
      }
      if (active?.kind === "relay" && active.deviceId === primaryDevice.deviceId) {
        response.json({
          synced: false,
          alreadyConnected: true,
          deviceId: primaryDevice.deviceId,
          name: primaryDevice.name,
          primaryDirectory: primaryDevice.primaryDirectory,
        });
        return;
      }
      const connected = await connectToRelayDevice(primaryDevice.deviceId);
      completeChange(response, {
        synced: true,
        mode: "remote",
        url: connected.url,
        name: connected.name,
        deviceId: connected.deviceId,
        primaryDirectory: connected.primaryDirectory,
      });
    } catch (error) {
      const status = (error as { status?: number })?.status;
      response.status(Number.isInteger(status) && status! >= 400 && status! <= 599 ? status! : 502).json({
        synced: false,
        message: error instanceof Error ? translateError(error) : translateMessage("同步主工作区失败"),
      });
    } finally {
      changing = false;
    }
  });
  router.post("/connect", async (request, response) => {
    if (request.body?.useSavedDirect === true) {
      if (!savedDirect) {
        response.status(400).json({ message: translateMessage("当前没有已保存的配对连接记录") });
        return;
      }
      changing = true;
      try {
        const reachable = await probeDirect(savedDirect);
        if (!reachable) {
          throw Object.assign(new Error("已保存的配对设备当前不可达，请检查网络或重新扫码配对"), { status: 502 });
        }
        await saveConnection(savedDirect);
        completeChange(response, {
          mode: "remote",
          url: savedDirect.url,
          name: savedDirect.name,
        });
      } catch (error) {
        const status = (error as { status?: number })?.status;
        response.status(Number.isInteger(status) && status! >= 400 && status! <= 599 ? status! : 502).json({
          message: error instanceof Error ? translateError(error) : translateMessage("无法恢复配对连接"),
        });
      } finally {
        changing = false;
      }
      return;
    }
    if (request.body?.deviceId !== undefined) {
      const deviceId = request.body.deviceId;
      if (typeof deviceId !== "string" || !/^[0-9a-f-]{36}$/.test(deviceId)) {
        response.status(400).json({ message: translateMessage("请选择有效的已登录设备") });
        return;
      }
      if (deviceId === getCloudRelayConfig().deviceId) {
        response.status(400).json({ message: translateMessage("不能连接当前设备自己") });
        return;
      }
      changing = true;
      try {
        const connected = await connectToRelayDevice(deviceId);
        completeChange(response, {
          mode: "remote",
          url: connected.url,
          name: connected.name,
          deviceId: connected.deviceId,
          primaryDirectory: connected.primaryDirectory,
        });
      } catch (error) {
        const status = (error as { status?: number })?.status;
        response.status(Number.isInteger(status) && status! >= 400 && status! <= 599 ? status! : 502).json({
          message: error instanceof Error ? translateError(error) : translateMessage("无法连接已登录设备"),
        });
      } finally {
        changing = false;
      }
      return;
    }

    let pair: { url: string; code: string };
    try {
      if (request.body?.qrCode !== undefined) {
        const text = request.body.qrCode;
        if (typeof text !== "string" || text.length > 4096) throw new Error("请扫描 Coda Bot 的互联二维码");
        const value = JSON.parse(text);
        if (value.type !== "codaMobile" || value.version !== 1 || typeof value.code !== "string" || !/^[\w-]{32,256}$/.test(value.code)) {
          throw new Error("请扫描 Coda Bot 的互联二维码");
        }
        pair = { url: serverUrl(value.url), code: value.code };
      } else {
        if (typeof request.body?.code !== "string" || !/^\d{12}$/.test(request.body.code.trim())) throw new Error("请输入 12 位数字配对码");
        pair = { url: serverUrl(request.body?.url), code: request.body.code.trim() };
      }
      options.validateTarget?.(pair.url);
    } catch (error) {
      const status = (error as { status?: number })?.status;
      response.status(Number.isInteger(status) && status! >= 400 && status! <= 599 ? status! : 400).json({ message: error instanceof Error ? translateError(error) : translateMessage("二维码无效") });
      return;
    }
    changing = true;
    try {
      const result = await fetch(`${pair.url}/api/mobileLink/pair`, {
        method: "POST", redirect: "error", signal: AbortSignal.timeout(15000),
        headers: { "Content-Type": "application/json", "Accept-Language": request.get("accept-language") ?? "" },
        body: JSON.stringify({ code: pair.code, name: options.deviceName?.trim().slice(0, 100) || "Coda Bot" }),
      });
      const body = await result.json() as { code?: number; message?: string; data?: DirectRemoteConnection };
      if (!result.ok || body.code !== 200) throw Object.assign(new Error(body.message || "连接失败，请刷新二维码重试"), { status: result.ok ? 502 : result.status });
      if (!body.data || typeof body.data.name !== "string" || typeof body.data.deviceToken !== "string"
        || !/^[\w-]{32,256}$/.test(body.data.deviceToken)) throw new Error("服务器返回了无效的连接凭据");
      options.validateTarget?.(pair.url);
      await saveConnection({ kind: "direct", url: pair.url, name: body.data.name.slice(0, 128), deviceToken: body.data.deviceToken, appVersion: readAppVersion(body.data.appVersion) });
      completeChange(response, { mode: "remote", url: pair.url, name: body.data.name });
    } catch (error) {
      // 不将请求对象或设备凭据写入日志/错误页。
      const status = (error as { status?: number })?.status;
      response.status(Number.isInteger(status) && status! >= 400 && status! <= 599 ? status! : 502).json({ message: error instanceof Error ? translateError(error) : translateMessage("无法连接服务器") });
    } finally {
      changing = false;
    }
  });
  router.post("/disconnect", async (request, response) => {
    changing = true;
    try {
      if (request.body?.clearSavedDirect === true) {
        savedDirect = undefined;
        await rm(directPath, { force: true }).catch(() => {});
      }
      await saveConnection();
      completeChange(response, { mode: "local" });
    } finally {
      changing = false;
    }
  });
  const proxyHandler = remoteProxy(
    () => active,
    () => activeLanUrl,
    () => { activeLanUrl = undefined; },
    desktopAccount,
  );
  return {
    router,
    get remote() { return Boolean(active); },
    get proxy() { return active ? proxyHandler : undefined; },
    stop() { clearInterval(heartbeatTimer); heartbeatController?.abort(); },
  };
}

function remoteProxy(
  getConnection: () => RemoteConnection | undefined,
  getActiveLanUrl: () => string | undefined,
  clearActiveLanUrl: () => void,
  desktopAccount: typeof import("./utils/desktop/account"),
): express.RequestHandler {
  return (request, response) => {
    void (async () => {
      const connection = getConnection();
      if (!connection) {
        showConnectionError(response, "当前未连接远端设备。", request.path === "/");
        return;
      }
      const localOrigin = `http://${request.get("host")}`;
      const queryStart = request.originalUrl.indexOf("?");
      const pathname = queryStart < 0 ? request.originalUrl : request.originalUrl.slice(0, queryStart);
      const search = queryStart < 0 ? "" : request.originalUrl.slice(queryStart);
      const hopHeaders = ["connection", "keep-alive", "proxy-authenticate", "proxy-authorization", "te", "trailer", "transfer-encoding", "upgrade"];
      const baseHeaders = { ...request.headers };
      for (const name of [...hopHeaders, ...(request.get("connection") ?? "").toLowerCase().split(/\s*,\s*/), "cookie", "host", "origin", "referer", "forwarded", "x-coda-desktop", "x-coda-local-client"]) delete baseHeaders[name];
      for (const name of Object.keys(baseHeaders)) if (name.startsWith("x-forwarded-")) delete baseHeaders[name];

      if (connection.kind === "relay") {
        let token: string;
        try {
          token = (await desktopAccount.currentWorkbenchCredentials()).token;
        } catch {
          showConnectionError(response, "登录状态已失效，请切回本机重新登录账号。", request.path === "/");
          return;
        }
        baseHeaders.authorization = `Bearer ${token}`;
        baseHeaders["x-coda-relay-device"] = connection.deviceId;
      } else {
        baseHeaders["x-coda-device-token"] = connection.deviceToken;
      }

      const hasBody = Boolean(request.headers["content-length"] || request.headers["transfer-encoding"]);
      const initialLanUrl = connection.kind === "relay" ? getActiveLanUrl() : undefined;

      const sendToUpstream = (baseUrl: string, isLanAttempt: boolean) => {
        const target = new URL(baseUrl);
        target.pathname = pathname;
        target.search = search;
        const headers = {
          ...baseHeaders,
          origin: baseUrl,
          referer: `${baseUrl}/`,
        };
        let upstreamResponse: IncomingMessage | undefined;
        let settled = false;
        const upstream = (target.protocol === "https:" ? httpsRequest : httpRequest)(target, { method: request.method, headers }, result => {
          settled = true;
          upstreamResponse = result;
          clearTimeout(headerTimeout);
          if (request.path === "/" && (result.statusCode ?? 500) >= 400) {
            result.resume();
            showConnectionError(response, result.statusCode === 401 ? "连接已失效，请切回本机后重新连接。" : "服务器暂时不可用。");
            return;
          }
          const location = result.headers.location;
          if (location) {
            const redirect = URL.canParse(location, target.href) ? new URL(location, target) : undefined;
            if (!redirect || (redirect.origin !== baseUrl && redirect.origin !== connection.url)) {
              result.resume();
              showConnectionError(response, "服务器返回了其他地址，请重新连接。", request.path === "/");
              return;
            }
            result.headers.location = `${localOrigin}${redirect.pathname}${redirect.search}${redirect.hash}`;
          }
          response.status(result.statusCode ?? 502);
          const skip = [...hopHeaders, ...(result.headers.connection ?? "").toLowerCase().split(/\s*,\s*/), "set-cookie", "content-security-policy", "cache-control", "strict-transport-security", "referrer-policy"];
          for (const [name, value] of Object.entries(result.headers)) {
            // 页面的 CSP 由本机入口决定，上游的不转发；素材响应的 sandbox 是文件隔离策略，丢掉后 HTML/SVG 素材能以本机来源执行。
            const sandbox = name === "content-security-policy" && value === "sandbox";
            if (value !== undefined && (sandbox || !skip.includes(name))) response.setHeader(name, value);
          }
          result.on("error", () => response.destroy());
          result.pipe(response);
        });
        const timeoutMs = isLanAttempt && !hasBody ? 2500 : 20000;
        const headerTimeout = setTimeout(() => upstream.destroy(new Error("连接服务器超时")), timeoutMs);
        headerTimeout.unref();
        const close = () => {
          clearTimeout(headerTimeout);
          upstreamResponse?.destroy();
          upstream.destroy();
          request.socket.off("close", close);
        };
        upstream.on("error", () => {
          clearTimeout(headerTimeout);
          request.off("aborted", close);
          request.socket.off("close", close);
          response.off("close", close);
          if (isLanAttempt) {
            clearActiveLanUrl();
            if (!settled && !hasBody && !response.destroyed && !response.headersSent) {
              sendToUpstream(connection.url, false);
              return;
            }
          }
          if (response.destroyed) return;
          if (response.headersSent) return void response.destroy();
          showConnectionError(response, "无法连接服务器，请检查电脑是否运行、网络和防火墙设置。", request.path === "/");
        });
        request.once("aborted", close);
        request.socket.once("close", close);
        response.once("close", close);
        // ACT: 原始请求/响应流直接管道传输，保留 Range、上传与 Agent/SSE 增量数据，并传播取消。
        if (hasBody) request.pipe(upstream);
        else upstream.end();
      };

      sendToUpstream(initialLanUrl || connection.url, Boolean(initialLanUrl));
    })();
  };
}

function showConnectionError(response: express.Response, message: string, page = true) {
  message = translateMessage(message);
  if (!page) return void response.status(502).json({ message });
  const locale = getLocale();
  const title = Bun.escapeHTML(translateMessage("连接未完成"));
  const retry = Bun.escapeHTML(translateMessage("重试"));
  const disconnect = Bun.escapeHTML(translateMessage("断开并独立运行"));
  const failure = Bun.escapeHTML(translateMessage("切换失败，请重试"));
  // 错误页来自本机，远端离线时仍可主动独立运行。返回200避免原生HTTP错误遮住恢复按钮。
  response.status(200).type("html").send(`<!doctype html><html lang="${locale}" dir="ltr"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Coda Bot</title><style>body{font:16px system-ui;background:#fff;color:#303133;text-align:center;padding:8vh 24px}button{padding:12px 20px;margin:12px;border:1px solid #dcdfe6;border-radius:8px;background:#fff;color:#409eff;font:inherit}</style></head><body><h2>${title}</h2><p>${Bun.escapeHTML(message)}</p><button onclick="location.reload()">${retry}</button><button data-error="${failure}" onclick="this.disabled=true;fetch('/api/connection/disconnect',{method:'POST',headers:{'x-coda-workspace':'1','Accept-Language':'${locale}'}}).then(async r=>{if(!r.ok)throw Error();const d=await r.json();if(d.restart==='mobile')location.href='coda://restart';else if(d.restart==='reload')location.href='/'}).catch(()=>{this.disabled=false;alert(this.dataset.error)})">${disconnect}</button><script>if(new URLSearchParams(location.search).get("desktop")==="1")fetch("/api/desktop/ready",{method:"POST",headers:{"x-coda-desktop":"1","Content-Type":"application/json"},body:JSON.stringify({failed:true})}).catch(()=>{});</script></body></html>`);
}
