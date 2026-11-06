import express from "express";
import type { Application, Response as ExpressResponse } from "express";
import type { TenantId } from "@coda/contracts/projectManifest";
import { AsyncLocalStorage } from "node:async_hooks";
import type { Server } from "node:http";
import type { AddressInfo } from "node:net";
import { once } from "node:events";
import { hostname, networkInterfaces } from "node:os";
import { basename, isAbsolute, posix } from "node:path";
import { randomBytes, timingSafeEqual } from "node:crypto";
import { realpath, stat } from "@coda/file";
import conf from "@/utils/conf";
import * as desktopAccount from "@/utils/desktop/account";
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
type Link = { socket: WebSocket; ready: boolean; pingAt: number; latencyMs: number | null; jobs: Map<string, LocalJob> };
type State = {
  app: Application;
  server?: Server;
  lanServer?: Server;
  port: number;
  lanPort: number;
  secret: string;
  running: boolean;
  enabled: boolean;
  error: string;
  workerError: string;
  route: RelayRoute;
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
    .map(address => `http://${address}:${lanPort}`);
  const addresses = Object.values(networkInterfaces())
    .flatMap(entries => entries ?? [])
    .filter(entry => entry.family === "IPv4" && !entry.internal && privateIpv4Pattern.test(entry.address))
    .sort((left, right) => Number(right.address.startsWith("192.168.")) - Number(left.address.startsWith("192.168.")))
    .map(entry => `http://${entry.address}:${lanPort}`);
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
const authMs = 4 * 60_000;
const accountCheckMs = 30_000;
const ticketWaitMs = 10_000;
const workerWaitMs = 8_000;
let state: State | undefined;

export function getCloudRelayConfig(): CloudRelayConfig {
  // 有账号登录态时默认开启接力，仅当用户显式关闭时记录 userDisabledRelay。
  const saved = conf.get("cloudRelay", {
    autoStart: true,
    userDisabledRelay: false,
    primaryWorkspace: false,
    primaryDirectory: "",
    deviceId: "",
    lanPort: 43124,
  }) as Partial<CloudRelayConfig>;
  const primaryWorkspace = saved.primaryWorkspace === true;
  const userDisabledRelay = saved.userDisabledRelay === true;
  const autoStart = primaryWorkspace || !userDisabledRelay;
  const primaryDirectory = typeof saved.primaryDirectory === "string" ? saved.primaryDirectory.trim() : "";
  const lanPort = typeof saved.lanPort === "number" && Number.isInteger(saved.lanPort) && saved.lanPort >= 1 && saved.lanPort <= 65535
    ? saved.lanPort
    : 43124;
  const config: CloudRelayConfig = {
    autoStart,
    userDisabledRelay,
    primaryWorkspace,
    primaryDirectory,
    deviceId: typeof saved.deviceId === "string" && /^[0-9a-f-]{36}$/.test(saved.deviceId) ? saved.deviceId : "",
    lanPort,
  };
  if (!config.deviceId) {
    config.deviceId = crypto.randomUUID();
    conf.set("cloudRelay", config);
  }
  return config;
}

export function getCloudRelayStatus() {
  const config = getCloudRelayConfig();
  const connected = Boolean(state?.running && state.control?.ready);
  const viaWorker = connected && state!.route.mode === "worker";
  return {
    autoStart: config.autoStart,
    primaryWorkspace: config.primaryWorkspace,
    primaryDirectory: config.primaryDirectory,
    lanAddresses: state?.running && state.lanPort ? getLanAddresses(state.lanPort) : [],
    enabled: Boolean(state?.running && state.enabled),
    connected,
    mode: viaWorker ? "worker" as const : "server" as const,
    workerConnected: Boolean(viaWorker && state!.worker?.ready),
    deviceId: config.deviceId,
    deviceName: hostname(),
    error: state?.running ? (viaWorker && state.enabled && !state.worker?.ready ? state.workerError : "") || state.error : "",
    latencyMs: !connected ? null : viaWorker ? state!.worker?.ready ? state!.worker.latencyMs : null : state!.control!.latencyMs,
  };
}

const sleep = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
const isCurrent = (current: State) => current.running && state === current;

function isForbiddenRelayPath(method: string, rawPath: string): boolean {
  const path = posix.normalize(decodeURIComponent(rawPath).replaceAll("\\", "/")).toLowerCase().replace(/\/$/, "");
  // 账号状态与额度只读，供页面显示当前连接设备的登录状态与租户；其余本机管理接口一律拒绝。
  const readonlyAccount = method === "GET" && (
    path === "/api/desktop/account/status" ||
    path === "/api/desktop/account/me" ||
    path === "/api/desktop/account/entitlement"
  );
  return !readonlyAccount && ["/api/desktop", "/api/mobilelink", "/api/connection", "/mcp", "/a2a"].some(prefix => path === prefix || path.startsWith(`${prefix}/`));
}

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
      if (isForbiddenRelayPath(req.method, req.path)) {
        return void res.status(403).json({ code: 403, data: null, message: "接力连接不能访问本机管理接口" });
      }
      const account = await desktopAccount.currentAccount().catch(() => ({ signedIn: false, tenant: null, user: undefined }));
      if (!account.signedIn || !account.tenant || !account.user?.id) {
        return void res.status(401).json({ code: 401, data: null, message: "电脑端尚未登录账号，无法使用接力" });
      }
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

// 同账号内网接力直连入口：逐请求校验同一登录账号的 Bearer 令牌与设备 ID，并进入接力上下文（仅限账号模型）。
async function listenLan(current: State, preferredPort: number, mark: (res: ExpressResponse) => void) {
  const gateway = express();
  gateway.use((req, res, next) => {
    void (async () => {
      if (!current.running || !current.enabled) {
        return void res.status(503).json({ code: 503, data: null, message: "这台电脑已关闭接力" });
      }
      const config = getCloudRelayConfig();
      const targetDevice = req.get("x-coda-relay-device") ?? "";
      if (targetDevice !== config.deviceId) {
        return void res.status(404).json({ code: 404, data: null, message: "目标接力设备不匹配" });
      }
      const match = /^Bearer ([A-Za-z0-9._~-]+)$/.exec(req.get("authorization") ?? "");
      if (!match) {
        return void res.status(401).json({ code: 401, data: null, message: "缺少登录账号接力凭证" });
      }
      const verified = await desktopAccount.verifySameAccountToken(match[1]!);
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
          },
        });
      }
      if (isForbiddenRelayPath(req.method, req.path)) {
        return void res.status(403).json({ code: 403, data: null, message: "接力连接不能访问本机管理接口" });
      }
      const hostOrigin = `http://${req.get("host") || `127.0.0.1:${current.lanPort}`}`;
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
      const server = gateway.listen(candidatePort, "0.0.0.0");
      await once(server, "listening");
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
  return { socket, ready: false, pingAt: 0, latencyMs: null, jobs: new Map() };
}

function closeLink(link: Link | undefined) {
  if (!link) return;
  for (const job of link.jobs.values()) { job.abort.abort(); job.wake?.(); }
  link.socket.close(1000);
}

// 向 Web 工作台报告接力状态；Worker 链路下同时报告数据链接是否已连上，线上 Web 据此判断能否进入。
function reportState(current: State, id?: string) {
  const config = getCloudRelayConfig();
  sendJson(current.control, {
    t: "state",
    enabled: current.enabled,
    worker: Boolean(current.worker?.ready),
    primary: config.primaryWorkspace,
    primaryDirectory: config.primaryDirectory,
    lanAddresses: current.lanPort ? getLanAddresses(current.lanPort) : [],
    ...(id ? { id } : {}),
  });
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
    // 页面脚本与样式文件名带内容哈希，接力时允许浏览器长期缓存，之后打开项目不再经过接力取这些文件。
    if (request.method === "GET" && local.status === 200 && new URL(request.url, localOrigin).pathname.startsWith("/assets/")) {
      responseHead["cache-control"] = "public, max-age=31536000, immutable";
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
  } else if (frame.t === "route") {
    applyRoute(current, readRoute(frame.route));
  } else if (frame.t === "error") {
    current.error = typeof frame.message === "string" ? frame.message.slice(0, 200) : "接力服务拒绝了连接";
  } else if (frame.t === "config" && typeof frame.enabled === "boolean" && typeof frame.id === "string") {
    void setEnabled(current, frame.enabled, frame.id);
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
    setTimeout(() => syncWorker(current), 10_000);
    return;
  }
  if (current.worker || origin !== current.route.workerOrigin) return syncWorker(current);
  const url = new URL("/__relay/agent", origin);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  // Bun 的 WebSocket 支持自定义请求头：票据放在升级请求的 Authorization 头里，不进地址。
  const link = createLink(new WebSocket(url, { headers: { Authorization: `Bearer ${ticket}` } } as unknown as string[]));
  current.worker = link;
  const timers = [
    setInterval(() => ping(link), pingMs),
    setInterval(() => {
      void requestTicket(current).then(fresh => sendJson(link, { t: "auth", ticket: fresh })).catch(() => {});
    }, authMs),
  ];
  link.socket.onopen = () => {
    link.ready = true;
    current.workerError = "";
    ping(link);
    reportState(current);
  };
  link.socket.onmessage = event => onMessage(current, link, event.data as string | ArrayBuffer);
  link.socket.onerror = () => { if (!link.ready) current.workerError = "无法连接 Worker 接力中继"; };
  link.socket.onclose = event => {
    timers.forEach(clearInterval);
    for (const job of link.jobs.values()) { job.abort.abort(); job.wake?.(); }
    if (current.worker !== link) return;
    current.worker = undefined;
    if (event.code === 4401) current.workerError = "Worker 中继拒绝了接力凭据";
    reportState(current);
    // 仍需要 Worker 链路时（非主动断开）稍后重连。
    setTimeout(() => syncWorker(current), link.ready ? 2000 : 10_000);
  };
}

// 一次控制连接：注册后保持心跳，每 4 分钟用新令牌重新核验；账号变化或退出时断开，由外层按新账号重连。返回关闭码。
async function connect(current: State, tenant: TenantId, userId: string) {
  const { token } = await desktopAccount.workbenchAccessToken(tenant);
  const url = new URL("/api/cloud/relay/agent", desktopAccount.workbenchOrigin());
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  const link = createLink(new WebSocket(url));
  current.control = link;
  return new Promise<number>(resolve => {
    const timers = [
      setInterval(() => ping(link), pingMs),
      setInterval(() => {
        void desktopAccount.workbenchAccessToken(tenant).then(fresh => sendJson(link, { t: "auth", token: fresh.token })).catch(() => {});
      }, authMs),
      setInterval(() => {
        if (!isCurrent(current)) return link.socket.close(1000);
        void desktopAccount.me().then(account => { if (account.id !== userId) link.socket.close(1000); }, () => link.socket.close(1000));
      }, accountCheckMs),
    ];
    link.socket.onopen = () => {
      const appVersion = String(current.app.locals.appVersion ?? "");
      const config = getCloudRelayConfig();
      sendJson(link, {
        t: "register",
        token,
        deviceId: config.deviceId,
        name: hostname().slice(0, 100) || "Coda Bot",
        appVersion: /^[\w.+-]{0,64}$/.test(appVersion) ? appVersion : "",
        enabled: current.enabled || config.primaryWorkspace,
        primary: config.primaryWorkspace,
        primaryDirectory: config.primaryDirectory,
        lanAddresses: current.lanPort ? getLanAddresses(current.lanPort) : [],
      });
    };
    link.socket.onmessage = event => onMessage(current, link, event.data as string | ArrayBuffer);
    link.socket.onerror = () => { if (!link.ready) current.error = "无法连接接力服务"; };
    link.socket.onclose = event => {
      timers.forEach(clearInterval);
      for (const job of link.jobs.values()) { job.abort.abort(); job.wake?.(); }
      if (current.control === link) current.control = undefined;
      // 控制链接是票据与开关的来源，断开后 Worker 数据链接一并断开，重连后再按链路恢复。
      closeLink(current.worker);
      resolve(event.code);
    };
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

desktopAccount.onAccountChange(() => {
  if (!state?.running) return;
  closeLink(state.control);
  state.wake?.();
});

async function connectLoop(current: State) {
  let delay = 2000;
  while (isCurrent(current)) {
    const account = await desktopAccount.me().catch(() => null);
    if (!account?.tenant) {
      current.error = "未登录账号";
      await waitLoop(current, 10_000);
      continue;
    }
    const startedAt = Date.now();
    const code = await connect(current, account.tenant, account.id).catch(cause => {
      current.error = cause instanceof Error ? cause.message : "接力服务暂时不可用";
      return 0;
    });
    if (!isCurrent(current)) return;
    if (code === 4401 && !current.error) current.error = "登录已失效，请重新登录";
    if (code === 4000) current.error = "这台电脑的另一个 Coda Bot 已连接接力";
    // 连接维持过一分钟视为正常断开，从短间隔重连；登录失效或被另一实例替换时等一分钟。
    if (Date.now() - startedAt > 60_000) delay = 2000;
    await waitLoop(current, code === 4401 || code === 4000 ? 60_000 : delay);
    delay = Math.min(delay * 2, 30_000);
  }
}

export function startCloudRelay(app: Application, mark: (res: ExpressResponse) => void) {
  if (state?.running) return;
  const config = getCloudRelayConfig();
  const current: State = {
    app,
    port: 0,
    lanPort: 0,
    secret: randomBytes(32).toString("base64url"),
    running: true,
    enabled: config.autoStart || config.primaryWorkspace,
    error: "",
    workerError: "",
    route: { mode: "server", workerOrigin: "" },
    tickets: new Map(),
  };
  state = current;
  void Promise.all([
    listen(app, current.secret, mark),
    listenLan(current, config.lanPort, mark),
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
  const primaryWorkspace = input.primaryWorkspace !== undefined ? input.primaryWorkspace : prev.primaryWorkspace;
  const userDisabledRelay = primaryWorkspace
    ? false
    : input.autoStart !== undefined
      ? !input.autoStart
      : prev.userDisabledRelay === true;
  const autoStart = primaryWorkspace || !userDisabledRelay;
  let primaryDirectory = input.primaryDirectory !== undefined ? input.primaryDirectory.trim() : prev.primaryDirectory;
  if (primaryDirectory) {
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
  return getCloudRelayStatus();
}
