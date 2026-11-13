import express from "express";
import type { Application, Response as ExpressResponse } from "express";
import type { TenantId } from "@coda/contracts/projectManifest";
import { AsyncLocalStorage } from "node:async_hooks";
import type { Server } from "node:http";
import { createServer as createHttpsServer, type Server as HttpsServer } from "node:https";
import type { AddressInfo } from "node:net";
import { once } from "node:events";
import { hostname, networkInterfaces } from "node:os";
import { basename, isAbsolute, posix } from "node:path";
import { randomBytes, timingSafeEqual } from "node:crypto";
import { realpath, stat } from "@coda/file";
import conf from "@/utils/conf";
import * as desktopAccount from "@/utils/desktop/account";
import { getUniqueDeviceId, isValidDeviceUuid } from "@/utils/mobileLink/deviceIdentity";
import { ensureDeviceLanTls, isLanCertificateExpiringSoon } from "@/utils/mobileLink/lanTls";
import { getKnownProjects, saveKnownProjects } from "@/utils/workspace/projects";
import { errorFromCause } from "@/lib/responseFormat";

// 云端接力与同账号内网接力：工程文件始终留在本机。桌面或服务器后端登录账号后保持一条到 Web 工作台中继的 WebSocket
// （控制链接：在线状态、开关、主工作区、内网地址、链路与票据），同时在本机启动内网接力直连监听。
// 同一账号下的桌面端、移动端或服务器后端连接时，仅允许使用该登录账号有权限的模型（严禁调用本机离线自定义供应商），
// 并在同一内网下自动走内网接力直连，外出时无缝切换到云端中继。

export type CloudRelayConfig = {
  autoStart: boolean;
  userDisabledRelay?: boolean;
  primaryWorkspace: boolean;
  primaryDirectory: string;
  deviceId: string;
  lanPort: number;
};
type RelayRoute = { mode: "server" | "worker"; workerOrigin: string };
type RelayRequest = { id: string; method: string; url: string; headers: Record<string, string>; body: boolean };
type LocalJob = { abort: AbortController; queue: Uint8Array[]; ended: boolean; unacked: number; wake?: () => void };
type Link = {
  socket: WebSocket;
  ready: boolean;
  pingAt: number;
  heardAt: number;
  latencyMs: number | null;
  jobs: Map<string, LocalJob>;
  closed: boolean;
  closeNow?: (code?: number) => void;
};
type State = {
  app: Application;
  server?: Server;
  lanServer?: HttpsServer;
  port: number;
  lanPort: number;
  lanCertificate: string;
  secret: string;
  running: boolean;
  enabled: boolean;
  error: string;
  workerError: string;
  route: RelayRoute;
  lastReportedSignature: string;
  control?: Link;
  worker?: Link;
  wake?: () => void;
  tickets: Map<string, (result: { ticket?: string; error?: string }) => void>;
};

const relayContext = new AsyncLocalStorage<{ userId: string; tenant: TenantId }>();
export function isCloudRelayActive(): boolean {
  return relayContext.getStore() !== undefined;
}
export function currentCloudRelayIdentity() {
  return relayContext.getStore();
}
export function runInCloudRelayContext<T>(identity: { userId: string; tenant: TenantId }, callback: () => T): T {
  return relayContext.run(identity, callback);
}

const privateIpv4Pattern = /^(10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.|100\.(6[4-9]|[7-9]\d|1[01]\d|12[0-7])\.)/;
const ipv4LiteralPattern = /^(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)(?:\.(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)){3}$/;

function getLanAddresses(lanPort: number): string[] {
  if (!lanPort || lanPort < 1 || lanPort > 65535) return [];
  const hostAddresses = (process.env.CODA_HOST_ADDRESS ?? "")
    .split(",")
    .map(item => item.trim())
    .filter(item => ipv4LiteralPattern.test(item) && !item.startsWith("127."))
    .map(address => `https://${address}:${lanPort}`);
  const addresses = Object.values(networkInterfaces())
    .flatMap(entries => entries ?? [])
    .filter(entry => entry.family === "IPv4" && !entry.internal && privateIpv4Pattern.test(entry.address))
    .sort((left, right) => Number(right.address.startsWith("192.168.")) - Number(left.address.startsWith("192.168.")))
    .map(entry => `https://${entry.address}:${lanPort}`);
  return [...new Set([...hostAddresses, ...addresses])].slice(0, 16);
}

const relayHeader = "x-coda-relay-secret";
const responseHeaders = new Set(["content-type", "content-length", "content-range", "accept-ranges", "content-disposition", "cache-control", "etag", "last-modified", "location", "x-content-type-options", "content-security-policy"]);
const chunkFrame = 1;
const bodyFrame = 2;
const chunkBytes = 256 * 1024;
// 每个请求最多 4 MiB 未被浏览器读走；整条连接待发超过 8 MiB 时暂停读取本机响应。
const windowBytes = 4 * 1024 * 1024;
const socketBufferBytes = 8 * 1024 * 1024;
const pingMs = 25_000;
const readyTimeoutMs = 15_000;
const pongTimeoutMs = 65_000;
// Worker 票据有效期 5 分钟，维持 2 分钟续签与 15 秒重试；控制连接窗口 10 分钟，按 4 分钟续期并对瞬时故障指数退避。
const workerTicketMs = 2 * 60_000;
const workerTicketRetryMs = 15_000;
const controlAuthMs = 4 * 60_000;
const controlAuthRetryBaseMs = 20_000;
const controlAuthRetryMaxMs = 80_000;
const accountCheckMs = 30_000;
const ticketWaitMs = 10_000;
const workerWaitMs = 8_000;
let state: State | undefined;
let authBlockedSnapshotKey = "";

function snapshotKey(snapshot: desktopAccount.DesktopAccountSnapshot): string {
  return `${snapshot.issuer}\n${snapshot.userId}\n${snapshot.tenant}\n${snapshot.sid}\n${snapshot.epoch}`;
}

export type RelayConnectedClient = {
  id: string;
  name: string;
  platform: string;
  appVersion: string;
  channel: "lan" | "cloud";
  lastSeenAt: number;
};

const connectedClients = new Map<string, RelayConnectedClient>();
const clientOnlineWindowMs = 10 * 60_000;

function recordConnectedClient(req: express.Request, channel: "lan" | "cloud") {
  const rawClientId = (req.get("x-coda-client-id") ?? "").trim();
  if (!isValidDeviceUuid(rawClientId)) return;
  const clientId = rawClientId.toLowerCase();
  const clientName = decodeURIComponent(req.get("x-coda-client-name") ?? "").trim().slice(0, 100) || "Coda 客户端";
  const platform = (req.get("x-coda-client-platform") ?? "mobile").trim().slice(0, 32);
  const appVersion = (req.get("x-coda-app-version") ?? "").trim().slice(0, 64);
  const now = Date.now();
  connectedClients.set(clientId, {
    id: clientId,
    name: clientName,
    platform,
    appVersion,
    channel,
    lastSeenAt: now,
  });
  for (const [key, item] of connectedClients) {
    if (now - item.lastSeenAt > clientOnlineWindowMs) connectedClients.delete(key);
  }
}

function listConnectedClients(): RelayConnectedClient[] {
  const now = Date.now();
  for (const [key, item] of connectedClients) {
    if (now - item.lastSeenAt > clientOnlineWindowMs) {
      connectedClients.delete(key);
    }
  }
  return [...connectedClients.values()].sort((left, right) => right.lastSeenAt - left.lastSeenAt);
}

function currentLanAddresses(current?: State): string[] {
  const activeState = current ?? state;
  if (activeState?.running && activeState.lanPort && activeState.lanCertificate) {
    return getLanAddresses(activeState.lanPort);
  }
  return [];
}

function currentLanCertificate(current?: State): string {
  const activeState = current ?? state;
  if (activeState?.running && activeState.lanPort && activeState.lanCertificate) {
    return activeState.lanCertificate;
  }
  return "";
}

function stateSignature(
  enabled: boolean,
  primary: boolean,
  primaryDirectory: string,
  lanAddresses: string[],
  lanCertificate: string,
): string {
  return JSON.stringify([enabled, primary, primaryDirectory, lanAddresses, lanCertificate]);
}

function syncDeviceMetadata(current?: State) {
  const config = getCloudRelayConfig();
  const activeState = current ?? state;
  const appVersion = String(activeState?.app.locals.appVersion ?? "");
  void (async () => {
    let lanCertificate = currentLanCertificate(activeState);
    let lanAddresses = currentLanAddresses(activeState);
    if (!activeState && !lanCertificate) {
      const tls = await ensureDeviceLanTls(config.deviceId).catch(() => null);
      if (tls?.cert) {
        lanCertificate = tls.cert;
        lanAddresses = getLanAddresses(config.lanPort);
      }
    }
    await desktopAccount.publishRelayDeviceMetadata({
      deviceId: config.deviceId,
      name: hostname().slice(0, 100) || "Coda Bot",
      appVersion: /^[\w.+-]{0,64}$/.test(appVersion) ? appVersion : "",
      enabled: Boolean(activeState ? (activeState.enabled || config.primaryWorkspace) : (config.autoStart || config.primaryWorkspace)),
      primary: config.primaryWorkspace,
      primaryDirectory: config.primaryDirectory,
      lanAddresses,
      ...(lanCertificate ? { lanCertificate } : {}),
      platform: process.platform,
    });
  })();
}

export function getCloudRelayConfig(): CloudRelayConfig {
  // 有账号登录态时默认开启接力，仅当用户显式关闭时记录 userDisabledRelay；设备 ID 固定使用本机唯一标识符并直接替换旧随机记录。
  const saved = conf.get("cloudRelay", {}) as Partial<CloudRelayConfig>;
  const uniqueDeviceId = getUniqueDeviceId();
  const primaryDirectory = typeof saved.primaryDirectory === "string" ? saved.primaryDirectory.trim() : "";
  const primaryWorkspace = saved.primaryWorkspace === true || (saved.primaryWorkspace === undefined && Boolean(primaryDirectory));
  const userDisabledRelay = primaryWorkspace ? false : saved.userDisabledRelay === true;
  const autoStart = primaryWorkspace || !userDisabledRelay;
  const lanPort = typeof saved.lanPort === "number" && Number.isInteger(saved.lanPort) && saved.lanPort >= 1 && saved.lanPort <= 65535
    ? saved.lanPort
    : 43124;
  const config: CloudRelayConfig = {
    autoStart,
    userDisabledRelay,
    primaryWorkspace,
    primaryDirectory,
    deviceId: uniqueDeviceId,
    lanPort,
  };
  if (saved.deviceId !== uniqueDeviceId) {
    conf.set("cloudRelay", config);
  }
  return config;
}

export function getCloudRelayStatus() {
  const config = getCloudRelayConfig();
  const connected = Boolean(state?.running && state.control?.ready);
  const viaWorker = connected && state!.route.mode === "worker";
  const lanCertificate = currentLanCertificate(state);
  return {
    autoStart: config.autoStart,
    primaryWorkspace: config.primaryWorkspace,
    primaryDirectory: config.primaryDirectory,
    lanAddresses: currentLanAddresses(state),
    ...(lanCertificate ? { lanCertificate } : {}),
    enabled: Boolean(state?.running && state.enabled),
    connected,
    mode: viaWorker ? "worker" as const : "server" as const,
    workerConnected: Boolean(viaWorker && state!.worker?.ready),
    deviceId: config.deviceId,
    deviceName: hostname(),
    error: state?.running ? (viaWorker && state.enabled && !state.worker?.ready ? state.workerError : "") || state.error : "",
    latencyMs: !connected ? null : viaWorker ? state!.worker?.ready ? state!.worker.latencyMs : null : state!.control!.latencyMs,
    clients: listConnectedClients(),
  };
}

const sleep = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
const isCurrent = (current: State) => current.running && state === current;

// 本机回环入口：只接受带本进程密钥的中继请求，实时校验本机登录态并进入接力上下文（仅限账号模型），标记为共享设备后交给应用。
async function listen(app: Application, secret: string, mark: (res: ExpressResponse) => void) {
  const gateway = express();
  const expected = Buffer.from(secret);
  gateway.use((req, res, next) => {
    void (async () => {
      const provided = Buffer.from(req.get(relayHeader) ?? "");
      if (provided.length !== expected.length || !timingSafeEqual(provided, expected)) return void res.sendStatus(403);
      if (!state?.running || !state.enabled) {
        return void res.status(503).json({ code: 503, data: null, message: "这台电脑已关闭接力" });
      }
      const account = await desktopAccount.currentAccount().catch(() => ({ signedIn: false, tenant: null, user: undefined }));
      if (!account.signedIn || !account.tenant || !account.user?.id) {
        return void res.status(401).json({ code: 401, data: null, message: "电脑端尚未登录账号，无法使用接力" });
      }
      if (req.method === "GET" && req.path === "/" && req.query.relay !== "1") {
        return void res.redirect(302, "/?relay=1");
      }
      recordConnectedClient(req, "cloud");
      mark(res);
      runInCloudRelayContext({ userId: account.user.id, tenant: account.tenant }, () => app(req, res, next));
    })().catch(next);
  });
  gateway.use((cause: unknown, _req: express.Request, res: express.Response, next: express.NextFunction) => {
    if (res.headersSent) return next(cause);
    const body = errorFromCause(cause);
    res.status(body.code).json(body);
  });
  const server = gateway.listen(0, "127.0.0.1");
  await once(server, "listening");
  return server;
}

let rotatingLanTls = false;
async function rotateLanTlsIfNeeded(current: State) {
  if (rotatingLanTls || !current.running || !current.lanServer) return;
  const config = getCloudRelayConfig();
  if (!isLanCertificateExpiringSoon(current.lanCertificate, config.deviceId)) return;
  rotatingLanTls = true;
  try {
    const fresh = await ensureDeviceLanTls(config.deviceId, true);
    if (!current.running || !current.lanServer) return;
    current.lanServer.setSecureContext({ key: fresh.key, cert: fresh.cert });
    current.lanCertificate = fresh.cert;
    reportState(current);
  } catch (cause) {
    console.warn("局域网接力 TLS 证书轮换失败：", cause instanceof Error ? cause.message : String(cause));
  } finally {
    rotatingLanTls = false;
  }
}

// 同账号内网接力直连入口：基于设备自签 TLS 证书监听 HTTPS，逐请求校验同一登录账号的立即可用工作台 Bearer 令牌与设备 ID。
async function listenLan(current: State, preferredPort: number, mark: (res: ExpressResponse) => void) {
  const initialConfig = getCloudRelayConfig();
  let tlsCreds: Awaited<ReturnType<typeof ensureDeviceLanTls>>;
  try {
    tlsCreds = await ensureDeviceLanTls(initialConfig.deviceId);
  } catch (cause) {
    console.error("局域网接力 TLS 凭据不可用，仅启用云端中继：", cause instanceof Error ? cause.message : String(cause));
    return undefined;
  }
  const gateway = express();
  gateway.use((req, res, next) => {
    void (async () => {
      if (!current.running || !current.enabled) {
        return void res.status(503).set("x-coda-relay-reject", "1").json({ code: 503, data: null, message: "这台电脑已关闭接力" });
      }
      const config = getCloudRelayConfig();
      if (isLanCertificateExpiringSoon(current.lanCertificate, config.deviceId)) {
        void rotateLanTlsIfNeeded(current);
      }
      const targetDevice = req.get("x-coda-relay-device") ?? "";
      if (targetDevice !== config.deviceId) {
        return void res.status(404).set("x-coda-relay-reject", "1").json({ code: 404, data: null, message: "目标接力设备不匹配" });
      }
      const authHeader = req.get("authorization") ?? "";
      const match = authHeader.length <= 16400 ? /^Bearer ([A-Za-z0-9._~-]{16,16384})$/.exec(authHeader) : null;
      if (!match) {
        return void res.status(401).set("x-coda-relay-reject", "1").json({ code: 401, data: null, message: "缺少登录账号接力凭证" });
      }
      const isReadonlyMethod = ["GET", "HEAD", "OPTIONS"].includes(req.method.toUpperCase());
      let verified: { userId: string; tenant: TenantId };
      try {
        verified = await desktopAccount.verifySameAccountToken(match[1]!, { requireLiveCheck: !isReadonlyMethod });
      } catch (err) {
        res.set("x-coda-relay-reject", "1");
        throw err;
      }
      recordConnectedClient(req, "lan");
      const path = posix.normalize(decodeURIComponent(req.path).replaceAll("\\", "/")).toLowerCase().replace(/\/$/, "");
      if (req.method === "GET" && path === "/api/cloud/relay/ping") {
        return void res.set("Cache-Control", "no-store").json({
          code: 200,
          data: {
            deviceId: config.deviceId,
            name: hostname(),
            appVersion: String(current.app.locals.appVersion ?? ""),
            primary: config.primaryWorkspace,
            primaryDirectory: config.primaryDirectory,
            lanAddresses: currentLanAddresses(current),
          },
        });
      }
      const hostOrigin = `https://${req.get("host") || `127.0.0.1:${current.lanPort}`}`;
      req.headers.origin = hostOrigin;
      req.headers.referer = `${hostOrigin}/`;
      delete req.headers.authorization;
      mark(res);
      runInCloudRelayContext(verified, () => current.app(req, res, next));
    })().catch(next);
  });
  gateway.use((cause: unknown, _req: express.Request, res: express.Response, next: express.NextFunction) => {
    if (res.headersSent) return next(cause);
    const body = errorFromCause(cause);
    res.status(body.code).set("Cache-Control", "no-store").json(body);
  });
  for (const candidatePort of [preferredPort, 0]) {
    try {
      const server = createHttpsServer({ key: tlsCreds.key, cert: tlsCreds.cert, minVersion: "TLSv1.2" }, gateway);
      server.listen(candidatePort, "0.0.0.0");
      await once(server, "listening");
      current.lanCertificate = tlsCreds.cert;
      return server;
    } catch {
      // 首选端口被占用时回退到系统分配端口。
    }
  }
  return undefined;
}

function sendJson(link: Link | undefined, frame: Record<string, unknown>) {
  if (link?.socket.readyState === WebSocket.OPEN) link.socket.send(JSON.stringify(frame));
}

function sendChunk(link: Link, id: string, payload: Uint8Array) {
  if (link.socket.readyState !== WebSocket.OPEN) return;
  const idBytes = Buffer.from(id);
  link.socket.send(Buffer.concat([Buffer.from([chunkFrame, idBytes.length]), idBytes, payload]));
}

function ping(link: Link) {
  link.pingAt = Date.now();
  sendJson(link, { t: "ping" });
}

function createLink(socket: WebSocket): Link {
  socket.binaryType = "arraybuffer";
  return { socket, ready: false, pingAt: 0, heardAt: Date.now(), latencyMs: null, jobs: new Map(), closed: false };
}

function closeLink(link: Link | undefined, code = 1000) {
  if (!link) return;
  link.ready = false;
  for (const job of link.jobs.values()) { job.abort.abort(); job.wake?.(); }
  try { link.socket.close(code); } catch { /* 忽略关闭异常 */ }
  link.closeNow?.(code);
  if (state?.worker === link) state.worker = undefined;
  if (state?.control === link) state.control = undefined;
}

// 向 Web 工作台报告接力状态；Worker 链路下同时报告数据链接是否已连上，线上 Web 据此判断能否进入。
function reportState(current: State, id?: string) {
  const config = getCloudRelayConfig();
  const enabled = current.enabled || config.primaryWorkspace;
  const lanAddresses = currentLanAddresses(current);
  const lanCertificate = currentLanCertificate(current);
  current.lastReportedSignature = stateSignature(
    enabled,
    config.primaryWorkspace,
    config.primaryDirectory,
    lanAddresses,
    lanCertificate,
  );
  if (current.control?.ready) {
    // ACT: register/state 帧的 lanAddresses 置空并通过可选 lanTls 携带 HTTPS 地址与证书，兼容旧中继服务（不触发 4400 且不向旧客户端暴露 HTTP 地址）。
    sendJson(current.control, {
      t: "state",
      enabled,
      worker: Boolean(current.worker?.ready),
      primary: config.primaryWorkspace,
      primaryDirectory: config.primaryDirectory,
      lanAddresses: [],
      ...(lanCertificate ? { lanTls: { certificate: lanCertificate, addresses: lanAddresses } } : {}),
      ...(id ? { id } : {}),
    });
  }
  syncDeviceMetadata(current);
}

async function setEnabled(current: State, enabled: boolean, id?: string) {
  const config = getCloudRelayConfig();
  current.enabled = enabled || config.primaryWorkspace;
  syncWorker(current);
  // 线上 Web 打开接力后会立即进入：Worker 链路下先等数据链接连上再回报。
  for (let waited = 0; current.enabled && current.route.mode === "worker" && !current.worker?.ready && waited < workerWaitMs; waited += 200) await sleep(200);
  reportState(current, id);
}

// 等待浏览器确认、上传数据到达或取消；最多等 200 毫秒后重新检查条件。
function wait(job: LocalJob) {
  return new Promise<void>(resolve => {
    const timer = setTimeout(resolve, 200);
    job.wake = () => { clearTimeout(timer); resolve(); };
  });
}

function respondError(link: Link, id: string, status: number, message: string) {
  sendJson(link, { t: "hres", id, status, headers: { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" } });
  sendChunk(link, id, Buffer.from(JSON.stringify({ code: status, data: null, message })));
  sendJson(link, { t: "hend", id });
}

async function handle(current: State, link: Link, request: RelayRequest) {
  const job: LocalJob = { abort: new AbortController(), queue: [], ended: !request.body, unacked: 0 };
  link.jobs.set(request.id, job);
  let headSent = false;
  try {
    if (!current.enabled) return respondError(link, request.id, 503, "这台电脑已关闭接力");
    const headers = new Headers(request.headers);
    headers.set(relayHeader, current.secret);
    // 回环请求不压缩，响应头里的长度与回传字节一致。
    headers.set("accept-encoding", "identity");
    // 浏览器来源是 Web 工作台或当前 Worker 中继时改写为本机回环地址，桌面接口按同源页面处理；其他来源一律去掉。
    const trusted = [desktopAccount.workbenchOrigin(), ...(current.route.workerOrigin ? [current.route.workerOrigin] : [])];
    const localOrigin = `http://127.0.0.1:${current.port}`;
    for (const name of ["origin", "referer"]) {
      const value = headers.get(name);
      const source = value ? trusted.find(origin => value === origin || value.startsWith(`${origin}/`)) : undefined;
      if (value && source) headers.set(name, `${localOrigin}${value.slice(source.length)}`);
      else headers.delete(name);
    }
    // 上传内容按本机读取进度向中继确认，中继据此控制浏览器上传速度。
    const body = request.body ? new ReadableStream<Uint8Array>({
      async pull(controller) {
        while (!job.queue.length && !job.ended && !job.abort.signal.aborted) await wait(job);
        const chunk = job.queue.shift();
        if (!chunk) return controller.close();
        controller.enqueue(chunk);
        sendJson(link, { t: "hack", id: request.id, n: chunk.byteLength });
      },
    }) : undefined;
    const local = await fetch(`${localOrigin}${request.url}`, {
      method: request.method, headers, body, redirect: "manual", signal: job.abort.signal, duplex: "half",
    } as RequestInit & { duplex: "half" });
    const responseHead: Record<string, string> = Object.fromEntries([...local.headers].filter(([name]) => responseHeaders.has(name) || name.startsWith("x-coda-")));
    const requestPath = new URL(request.url, localOrigin).pathname;
    // 页面脚本与样式文件名带内容哈希，接力时允许浏览器长期缓存，之后打开项目不再经过接力取这些文件；入口 HTML 禁止缓存。
    if (request.method === "GET" && local.status === 200 && requestPath.startsWith("/assets/")) {
      responseHead["cache-control"] = "public, max-age=31536000, immutable";
    } else if (request.method === "GET" && requestPath === "/") {
      responseHead["cache-control"] = "no-store";
    }
    sendJson(link, { t: "hres", id: request.id, status: local.status, headers: responseHead });
    headSent = true;
    const reader = local.body?.getReader();
    while (reader && !job.abort.signal.aborted) {
      const step = await reader.read();
      if (step.done) break;
      for (let offset = 0; offset < step.value.byteLength && !job.abort.signal.aborted; offset += chunkBytes) {
        const piece = step.value.subarray(offset, offset + chunkBytes);
        while (!job.abort.signal.aborted && (job.unacked > windowBytes || link.socket.bufferedAmount > socketBufferBytes)) await wait(job);
        sendChunk(link, request.id, piece);
        job.unacked += piece.byteLength;
      }
    }
    if (job.abort.signal.aborted) await reader?.cancel().catch(() => {});
    else sendJson(link, { t: "hend", id: request.id });
  } catch (cause) {
    if (job.abort.signal.aborted) return;
    console.warn("接力请求未能在本机完成", request.method, request.url.split("?")[0], cause instanceof Error ? cause.message : String(cause));
    if (headSent) sendJson(link, { t: "herr", id: request.id, message: "电脑处理请求失败，请重试" });
    else respondError(link, request.id, 502, "电脑处理请求失败，请重试");
  } finally {
    link.jobs.delete(request.id);
  }
}

function readRoute(value: unknown): RelayRoute {
  const route = (value ?? {}) as Partial<RelayRoute>;
  const workerOrigin = typeof route.workerOrigin === "string" && /^https:\/\/[^/?#]+$/.test(route.workerOrigin) ? route.workerOrigin : "";
  return { mode: route.mode === "worker" && workerOrigin ? "worker" : "server", workerOrigin };
}

function applyRoute(current: State, route: RelayRoute) {
  const changed = route.mode !== current.route.mode || route.workerOrigin !== current.route.workerOrigin;
  current.route = route;
  if (!changed) return;
  closeLink(current.worker);
  syncWorker(current);
}

// 两条链接共用：请求帧、上传数据、取消与确认；控制链接另有注册、链路、开关与票据帧。
function onMessage(current: State, link: Link, data: string | ArrayBuffer) {
  if (link.closed) return;
  link.heardAt = Date.now();
  if (typeof data !== "string") {
    const bytes = new Uint8Array(data);
    if (bytes.length < 2 || bytes[0] !== bodyFrame) return;
    const idLength = bytes[1]!;
    const job = link.jobs.get(Buffer.from(bytes.subarray(2, 2 + idLength)).toString());
    if (!job) return;
    job.queue.push(bytes.slice(2 + idLength));
    job.wake?.();
    return;
  }
  let frame: Record<string, unknown>;
  try { frame = JSON.parse(data) as Record<string, unknown>; } catch { return; }
  const job = typeof frame.id === "string" ? link.jobs.get(frame.id) : undefined;
  if (frame.t === "pong") {
    link.latencyMs = Date.now() - link.pingAt;
  } else if (frame.t === "hreq" && typeof frame.id === "string" && typeof frame.method === "string" && typeof frame.url === "string" && frame.url.startsWith("/")) {
    void handle(current, link, { id: frame.id, method: frame.method, url: frame.url, headers: (frame.headers ?? {}) as Record<string, string>, body: frame.body === true });
  } else if (frame.t === "hreqend" && job) {
    job.ended = true;
    job.wake?.();
  } else if (frame.t === "hcancel" && job) {
    job.abort.abort();
    job.wake?.();
  } else if (frame.t === "hack" && job && typeof frame.n === "number") {
    job.unacked = Math.max(0, job.unacked - frame.n);
    job.wake?.();
  } else if (link !== current.control) {
    return;
  } else if (frame.t === "registered") {
    link.ready = true;
    current.error = "";
    // 注册完成后立即测一次往返，中继在注册核验期间不处理其他帧。
    ping(link);
    applyRoute(current, readRoute(frame.route));
    syncWorker(current);
    syncDeviceMetadata(current);
  } else if (frame.t === "route") {
    applyRoute(current, readRoute(frame.route));
  } else if (frame.t === "error") {
    current.error = typeof frame.message === "string" ? frame.message.slice(0, 200) : "接力服务拒绝了连接";
  } else if (frame.t === "config" && typeof frame.enabled === "boolean" && typeof frame.id === "string") {
    void setEnabled(current, frame.enabled, frame.id);
  } else if (frame.t === "primaryReplaced") {
    void updateCloudRelayConfig({ primaryWorkspace: false }).catch(() => {});
  } else if (frame.t === "ticket" && typeof frame.id === "string") {
    current.tickets.get(frame.id)?.({ ...(typeof frame.ticket === "string" ? { ticket: frame.ticket } : {}), error: typeof frame.error === "string" ? frame.error : undefined });
  }
}

// Worker 链路的票据由控制链接签发：Web 工作台只在本机开启接力时签发，有效 5 分钟。
function requestTicket(current: State) {
  const id = crypto.randomUUID();
  return new Promise<string>((resolve, reject) => {
    const timer = setTimeout(() => finish({ error: "接力服务没有响应" }), ticketWaitMs);
    function finish(result: { ticket?: string; error?: string }) {
      clearTimeout(timer);
      current.tickets.delete(id);
      if (result.ticket) resolve(result.ticket);
      else reject(new Error(result.error || "接力票据签发失败"));
    }
    current.tickets.set(id, finish);
    if (current.control?.ready) sendJson(current.control, { t: "ticket", id });
    else finish({ error: "接力服务未连接" });
  });
}

// Worker 数据链接只在“控制链接已注册、接力开启且链路为 Worker”时保持；条件变化时连接或断开。
function syncWorker(current: State) {
  const wanted = isCurrent(current) && current.enabled && Boolean(current.control?.ready) && current.route.mode === "worker";
  if (!wanted) {
    closeLink(current.worker);
    return;
  }
  if (!current.worker) void connectWorker(current);
}

async function connectWorker(current: State) {
  const origin = current.route.workerOrigin;
  let ticket: string;
  try { ticket = await requestTicket(current); }
  catch (cause) {
    current.workerError = cause instanceof Error ? cause.message : "接力票据签发失败";
    setTimeout(() => syncWorker(current), 5_000);
    return;
  }
  if (!isCurrent(current) || !current.enabled || !current.control?.ready || current.worker || origin !== current.route.workerOrigin) {
    return syncWorker(current);
  }
  const url = new URL("/__relay/agent", origin);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  // Bun 的 WebSocket 支持自定义请求头：票据放在升级请求的 Authorization 头里，不进地址。
  const link = createLink(new WebSocket(url, { headers: { Authorization: `Bearer ${ticket}` } } as unknown as string[]));
  current.worker = link;
  let retryAuthTimer: ReturnType<typeof setTimeout> | undefined;
  let renewingTicket = false;
  const renewWorkerTicket = () => {
    clearTimeout(retryAuthTimer);
    if (renewingTicket || link.closed || current.worker !== link) return;
    renewingTicket = true;
    void requestTicket(current)
      .then(fresh => {
        if (!link.closed && current.worker === link) {
          current.workerError = "";
          sendJson(link, { t: "auth", ticket: fresh });
        }
      })
      .catch(cause => {
        if (link.closed || current.worker !== link) return;
        current.workerError = cause instanceof Error ? cause.message : "接力票据续期失败";
        retryAuthTimer = setTimeout(renewWorkerTicket, workerTicketRetryMs);
      })
      .finally(() => {
        renewingTicket = false;
      });
  };
  const timers = [
    setInterval(() => {
      const now = Date.now();
      if ((!link.ready && now - link.heardAt > readyTimeoutMs) || now - link.heardAt > pongTimeoutMs) {
        closeLink(link, 4008);
        return;
      }
      ping(link);
    }, pingMs),
    setInterval(renewWorkerTicket, workerTicketMs),
  ];
  const handleClose = (code: number) => {
    if (link.closed) return;
    link.closed = true;
    link.ready = false;
    clearTimeout(retryAuthTimer);
    timers.forEach(clearInterval);
    for (const job of link.jobs.values()) { job.abort.abort(); job.wake?.(); }
    if (current.worker === link) {
      current.worker = undefined;
      if (code === 4401) current.workerError = "Worker 中继拒绝了接力凭据";
      reportState(current);
      // 仍需要 Worker 链路时（非主动断开）稍后重连。
      setTimeout(() => syncWorker(current), 2000);
    }
  };
  link.closeNow = (code = 1000) => handleClose(code);
  link.socket.onopen = () => {
    if (link.closed || current.worker !== link) return;
    link.heardAt = Date.now();
    link.ready = true;
    current.workerError = "";
    ping(link);
    reportState(current);
  };
  link.socket.onmessage = event => onMessage(current, link, event.data as string | ArrayBuffer);
  link.socket.onerror = () => { if (!link.ready) current.workerError = "无法连接 Worker 接力中继"; };
  link.socket.onclose = event => handleClose(event.code);
}

// 一次控制连接：注册后保持心跳，定期用最新令牌核验；账号变化、心跳超时或断开时立即返回，由外层重连。
async function connect(current: State, tenant: TenantId, userId: string): Promise<{
  code: number;
  token: string;
  snapshot: desktopAccount.DesktopAccountSnapshot;
}> {
  const { token, snapshot } = await desktopAccount.workbenchAccessToken(tenant);
  if (!isCurrent(current) || snapshot.userId !== userId || snapshot.tenant !== tenant) {
    return { code: 1000, token, snapshot };
  }
  await desktopAccount.assertAccountSnapshot(snapshot);
  if (!isCurrent(current)) return { code: 1000, token, snapshot };
  const url = new URL("/api/cloud/relay/agent", desktopAccount.workbenchOrigin());
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  const link = createLink(new WebSocket(url));
  current.control = link;
  let activeToken = token;
  return new Promise(resolve => {
    let retryAuthTimer: ReturnType<typeof setTimeout> | undefined;
    let refreshingAuth = false;
    let retryFailures = 0;
    const refreshControlAuth = () => {
      clearTimeout(retryAuthTimer);
      if (refreshingAuth || link.closed || current.control !== link) return;
      refreshingAuth = true;
      void desktopAccount.workbenchAccessToken(tenant)
        .then(fresh => {
          if (!desktopAccount.sameAccountSnapshot(snapshot, fresh.snapshot)) {
            closeLink(link, 1000);
            return;
          }
          retryFailures = 0;
          activeToken = fresh.token;
          if (!link.closed && current.control === link) {
            sendJson(link, { t: "auth", token: fresh.token });
          }
        })
        .catch(err => {
          if (link.closed || current.control !== link) return;
          const status = (err as { status?: number })?.status;
          if (status === 401 || status === 403 || status === 409) {
            if (status === 401 || status === 403) {
              authBlockedSnapshotKey = snapshotKey(snapshot);
              current.error = err instanceof Error ? err.message : "接力登录凭据已失效，请重新登录";
            }
            closeLink(link, 4401);
            return;
          }
          const retryDelay = Math.min(controlAuthRetryMaxMs, controlAuthRetryBaseMs * 2 ** retryFailures);
          retryFailures = Math.min(retryFailures + 1, 4);
          retryAuthTimer = setTimeout(refreshControlAuth, retryDelay);
        })
        .finally(() => {
          refreshingAuth = false;
        });
    };
    const timers = [
      setInterval(() => {
        const now = Date.now();
        if ((!link.ready && now - link.heardAt > readyTimeoutMs) || now - link.heardAt > pongTimeoutMs) {
          closeLink(link, 4008);
          return;
        }
        ping(link);
        if (link.ready) {
          void rotateLanTlsIfNeeded(current);
          const config = getCloudRelayConfig();
          const enabled = current.enabled || config.primaryWorkspace;
          const lanAddresses = currentLanAddresses(current);
          const lanCertificate = currentLanCertificate(current);
          if (
            stateSignature(enabled, config.primaryWorkspace, config.primaryDirectory, lanAddresses, lanCertificate) !==
            current.lastReportedSignature
          ) {
            reportState(current);
          }
        }
      }, pingMs),
      setInterval(refreshControlAuth, controlAuthMs),
      setInterval(() => {
        if (!isCurrent(current)) return closeLink(link, 1000);
        void desktopAccount.assertAccountSnapshot(snapshot).catch(() => closeLink(link, 1000));
      }, accountCheckMs),
    ];
    const handleClose = (code: number) => {
      if (link.closed) return;
      link.closed = true;
      link.ready = false;
      clearTimeout(retryAuthTimer);
      timers.forEach(clearInterval);
      for (const job of link.jobs.values()) { job.abort.abort(); job.wake?.(); }
      if (current.control === link) {
        if (code === 4008) current.error = "接力注册或心跳超时，正在重新连接";
        else if (code !== 1000 && !current.error) current.error = `接力连接已断开（${code}），正在重新连接`;
        current.control = undefined;
        // 控制链接是票据与开关的来源，断开后 Worker 数据链接一并断开，重连后再按链路恢复。
        closeLink(current.worker);
      }
      resolve({ code, token: activeToken, snapshot });
    };
    link.closeNow = (code = 1000) => handleClose(code);
    link.socket.onopen = () => {
      if (link.closed || current.control !== link) return;
      link.heardAt = Date.now();
      const appVersion = String(current.app.locals.appVersion ?? "");
      const config = getCloudRelayConfig();
      const enabled = current.enabled || config.primaryWorkspace;
      const lanAddresses = currentLanAddresses(current);
      const lanCertificate = currentLanCertificate(current);
      current.lastReportedSignature = stateSignature(
        enabled,
        config.primaryWorkspace,
        config.primaryDirectory,
        lanAddresses,
        lanCertificate,
      );
      sendJson(link, {
        t: "register",
        idScheme: 2,
        token,
        deviceId: config.deviceId,
        name: hostname().slice(0, 100) || "Coda Bot",
        appVersion: /^[\w.+-]{0,64}$/.test(appVersion) ? appVersion : "",
        enabled,
        primary: config.primaryWorkspace,
        primaryDirectory: config.primaryDirectory,
        lanAddresses: [],
        ...(lanCertificate ? { lanTls: { certificate: lanCertificate, addresses: lanAddresses } } : {}),
      });
    };
    link.socket.onmessage = event => onMessage(current, link, event.data as string | ArrayBuffer);
    link.socket.onerror = () => { if (!link.ready) current.error = "无法连接接力服务"; };
    link.socket.onclose = event => handleClose(event.code);
  });
}
function waitLoop(current: State, ms: number): Promise<void> {
  return new Promise(resolve => {
    const timer = setTimeout(() => {
      if (current.wake === wake) current.wake = undefined;
      resolve();
    }, ms);
    const wake = () => {
      clearTimeout(timer);
      if (current.wake === wake) current.wake = undefined;
      resolve();
    };
    current.wake = wake;
  });
}

let accountListenerRegistered = false;
function ensureAccountChangeListener() {
  if (accountListenerRegistered) return;
  accountListenerRegistered = true;
  desktopAccount.onAccountChange(() => {
    authBlockedSnapshotKey = "";
    if (!state?.running) return;
    closeLink(state.control);
    state.wake?.();
  });
}

async function connectLoop(current: State) {
  let delay = 2000;
  let replacedCount = 0;
  let consecutiveAuthRejectKey = "";
  let consecutiveAuthRejects = 0;
  while (isCurrent(current)) {
    const accountState = await desktopAccount.currentAccountWithSnapshot().catch(() => null);
    if (!accountState?.signedIn || !accountState.tenant || !accountState.user || !accountState.snapshot) {
      current.error = "未登录账号";
      consecutiveAuthRejectKey = "";
      consecutiveAuthRejects = 0;
      await waitLoop(current, 10_000);
      continue;
    }
    const currentKey = snapshotKey(accountState.snapshot);
    if (consecutiveAuthRejectKey !== currentKey) {
      consecutiveAuthRejectKey = currentKey;
      consecutiveAuthRejects = 0;
    }
    if (authBlockedSnapshotKey) {
      if (authBlockedSnapshotKey === currentKey) {
        await waitLoop(current, 60_000);
        continue;
      }
      authBlockedSnapshotKey = "";
    }
    const startedAt = Date.now();
    const outcome = await connect(current, accountState.tenant, accountState.user.id).catch(cause => {
      const status = (cause as { status?: number })?.status;
      if (status === 401 || status === 403) {
        authBlockedSnapshotKey = currentKey;
      }
      current.error = cause instanceof Error ? cause.message : "接力服务暂时不可用";
      return { code: 0, token: "", snapshot: accountState.snapshot! };
    });
    const { code, token: usedToken, snapshot: connectedSnapshot } = outcome;
    if (!isCurrent(current)) return;
    if (Date.now() - startedAt > 30_000) {
      delay = 2000;
      replacedCount = 0;
      consecutiveAuthRejects = 0;
    }
    let authRejected = authBlockedSnapshotKey === currentKey;
    if (code === 4401 && !authRejected) {
      const latestState = await desktopAccount.currentAccountWithSnapshot().catch(() => null);
      if (latestState?.snapshot && desktopAccount.sameAccountSnapshot(connectedSnapshot, latestState.snapshot)) {
        consecutiveAuthRejects += 1;
        if (usedToken) await desktopAccount.invalidateWorkbenchAccessToken(usedToken);
        if (consecutiveAuthRejects >= 2) {
          authBlockedSnapshotKey = currentKey;
          authRejected = true;
          current.error = "接力服务拒绝了当前账号登录凭据，请重新登录后再试";
        } else {
          authRejected = await desktopAccount.workbenchAccessToken(accountState.tenant).then(
            fresh => {
              if (!desktopAccount.sameAccountSnapshot(connectedSnapshot, fresh.snapshot)) return false;
              return false;
            },
            err => {
              const status = (err as { status?: number })?.status;
              if (status === 401 || status === 403) {
                authBlockedSnapshotKey = currentKey;
              }
              return status === 401 || status === 403;
            },
          );
        }
      }
      if (authRejected && !current.error) current.error = "登录已失效，请重新登录";
    }
    if (code === 4000) {
      replacedCount++;
      current.error = "这台电脑的另一个 Coda Bot 已连接接力";
    } else {
      replacedCount = 0;
    }
    // 连接维持过 30 秒视为正常断开，从短间隔重连；首次被替换先在 3 秒后尝试恢复，连续被替换或真实登录失效时等一分钟。
    await waitLoop(current, authRejected || (code === 4000 && replacedCount >= 2) ? 60_000 : code === 4000 ? 3000 : delay);
    delay = Math.min(delay * 2, 15_000);
  }
}

export function startCloudRelay(app: Application, mark: (res: ExpressResponse) => void) {
  if (state?.running) return;
  ensureAccountChangeListener();
  const config = getCloudRelayConfig();
  const current: State = {
    app,
    port: 0,
    lanPort: 0,
    lanCertificate: "",
    secret: randomBytes(32).toString("base64url"),
    running: true,
    enabled: config.autoStart || config.primaryWorkspace,
    error: "",
    workerError: "",
    route: { mode: "server", workerOrigin: "" },
    lastReportedSignature: "",
    tickets: new Map(),
  };
  state = current;
  void Promise.all([
    listen(app, current.secret, mark),
    listenLan(current, config.lanPort, mark).catch(cause => {
      console.error("局域网接力监听启动失败，仅启用云端中继：", cause instanceof Error ? cause.message : String(cause));
      return undefined;
    }),
  ]).then(([server, lanServer]) => {
    if (!current.running) {
      server.close();
      lanServer?.close();
      return;
    }
    current.server = server;
    current.port = (server.address() as AddressInfo).port;
    current.lanServer = lanServer;
    current.lanPort = lanServer ? (lanServer.address() as AddressInfo).port : 0;
    syncDeviceMetadata(current);
    void connectLoop(current);
  }).catch(cause => {
    current.running = false;
    console.error("云端接力启动失败：", cause);
  });
}

export function stopCloudRelay() {
  if (!state) return;
  state.running = false;
  closeLink(state.worker);
  closeLink(state.control);
  state.server?.close();
  state.lanServer?.close();
  state = undefined;
}

export async function updateCloudRelayConfig(input: {
  autoStart?: boolean;
  primaryWorkspace?: boolean;
  primaryDirectory?: string;
}) {
  const prev = getCloudRelayConfig();
  let primaryDirectory = input.primaryDirectory !== undefined ? input.primaryDirectory.trim() : prev.primaryDirectory;
  const primaryWorkspace = input.primaryWorkspace !== undefined
    ? input.primaryWorkspace
    : input.primaryDirectory !== undefined && Boolean(primaryDirectory)
      ? true
      : prev.primaryWorkspace;
  const userDisabledRelay = primaryWorkspace
    ? false
    : input.autoStart !== undefined
      ? !input.autoStart
      : prev.userDisabledRelay === true;
  const autoStart = primaryWorkspace || !userDisabledRelay;
  if ((primaryWorkspace || input.primaryDirectory !== undefined) && primaryDirectory) {
    if (!isAbsolute(primaryDirectory)) {
      throw Object.assign(new Error("主工作区目录必须是绝对路径"), { status: 400 });
    }
    const resolved = await realpath(primaryDirectory).catch(() => "");
    if (!resolved || !(await stat(resolved).then(info => info.isDirectory(), () => false))) {
      throw Object.assign(new Error("主工作区目录不存在或不是有效的文件夹"), { status: 400 });
    }
    primaryDirectory = resolved;
    const known = getKnownProjects();
    if (!known.some(item => item.directory === primaryDirectory)) {
      await saveKnownProjects([
        { directory: primaryDirectory, name: basename(primaryDirectory) || "主工作区", lastOpenedAt: Date.now() },
        ...known,
      ]);
    }
  }
  const next: CloudRelayConfig = {
    ...prev,
    autoStart,
    userDisabledRelay,
    primaryWorkspace,
    primaryDirectory,
  };
  conf.set("cloudRelay", next);
  if (state?.running) {
    await setEnabled(state, autoStart);
  } else {
    syncDeviceMetadata();
  }
  return getCloudRelayStatus();
}

// “默认开启接力”：保存为启动时的初始状态，并立即应用到当前连接。
export function setCloudRelayAutoStart(autoStart: boolean) {
  const prev = getCloudRelayConfig();
  const userDisabledRelay = prev.primaryWorkspace ? false : !autoStart;
  const nextAutoStart = prev.primaryWorkspace || !userDisabledRelay;
  conf.set("cloudRelay", { ...prev, autoStart: nextAutoStart, userDisabledRelay });
  if (state?.running) void setEnabled(state, nextAutoStart);
  else syncDeviceMetadata();
  return getCloudRelayStatus();
}
