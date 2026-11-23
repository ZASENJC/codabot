import express from "express";
import type { Application, Request, Response, NextFunction } from "express";
import { createServer as createHttpServer, type Server as HttpServer } from "node:http";
import { createServer as createHttpsServer, type Server as HttpsServer } from "node:https";
import type { AddressInfo, Socket } from "node:net";
import { createHash, randomBytes, randomInt, timingSafeEqual } from "node:crypto";
import { hostname, networkInterfaces } from "node:os";
import { dirname, isAbsolute, posix, resolve } from "node:path";
import { mkdir, realpath, stat } from "@coda/file";
import conf from "@/utils/conf";
import { errorFromCause } from "@/lib/responseFormat";
import { isCloudRelayActive, startCloudRelay, stopCloudRelay } from "./cloudRelay";
import { getUniqueDeviceId, isValidDeviceUuid } from "./deviceIdentity";
import {
  certificatePairingBinding,
  deriveManualPairingProofs,
  ensureMobileLinkTls,
  hostnamePairingBinding,
  verifyPairingProof,
  type DirectLinkTlsCredentials,
} from "./directTls";
import {
  isLanTlsAuthorityExpected,
  lanConnIdHeader,
  lanProxySecretHeader,
  lanTagDeviceHeader,
  requireLanTlsAuthority,
} from "./lanTlsAuthority";

export { isCloudRelayActive };
export const getLocalDeviceId = getUniqueDeviceId;

const pairingTtlMs = 5 * 60_000;

export type MobileLinkPairedDevice = {
  id: string;
  name: string;
  tokenHash: string;
  uidBound?: true;
  appVersion?: string;
};

export type MobileLinkConfig = {
  enabled: boolean;
  port: number;
  publicUrl: string;
  directories: string[];
  devices: MobileLinkPairedDevice[];
};
type Listener = { server: HttpsServer | HttpServer; sockets: Map<Socket, Set<string>>; tls: DirectLinkTlsCredentials; rustManaged?: boolean };
type PairingState = {
  codeHash: string;
  manualCode: string;
  bindings: string[];
  createdAt: number;
  manualAttempts: number;
  manualWindowStartedAt: number;
};
type Runtime = {
  supported: boolean;
  changing: boolean;
  pairingBusy: boolean;
  lastPairedDeviceId?: string;
  lastSeen: Map<string, { at: number; appVersion?: string }>;
  tls?: DirectLinkTlsCredentials;
  listener?: Listener;
  pairing?: PairingState;
};
const runtimes = new WeakMap<Application, Runtime>();
const deviceKey = Symbol("mobileLinkDevice");
const pairingKey = Symbol("mobileLinkPairing");
const relayKey = Symbol("cloudRelay");

export function initializeMobileLinkRuntime(app: Application) {
  if (!runtimes.has(app)) runtimes.set(app, { supported: false, changing: false, pairingBusy: false, lastSeen: new Map() });
}

function getRuntime(app: Application) {
  const runtime = runtimes.get(app);
  if (!runtime) throw Object.assign(new Error("设备互联尚未初始化"), { status: 503 });
  return runtime;
}

export function getMobileLinkConfig(): MobileLinkConfig {
  const raw = conf.get("mobileLink", { enabled: false, port: 43123, publicUrl: "", directories: [], devices: [] });
  const rawDevices = Array.isArray(raw.devices) ? raw.devices : [];
  const deduped = new Map<string, MobileLinkPairedDevice>();
  let pruned = false;
  for (const item of rawDevices) {
    if (!item || typeof item !== "object" || item.uidBound !== true || !isValidDeviceUuid(item.id) || typeof item.tokenHash !== "string") {
      pruned = true;
      continue;
    }
    const normalizedId = item.id.trim().toLowerCase();
    if (deduped.has(normalizedId)) pruned = true;
    deduped.set(normalizedId, {
      id: normalizedId,
      name: typeof item.name === "string" && item.name.trim() ? item.name.trim().slice(0, 100) : "Coda Bot",
      tokenHash: item.tokenHash,
      uidBound: true,
      ...(typeof item.appVersion === "string" && /^[\w.+-]{1,64}$/.test(item.appVersion) ? { appVersion: item.appVersion } : {}),
    });
  }
  const devices = [...deduped.values()];
  const normalized: MobileLinkConfig = { ...raw, devices };
  if (pruned && conf.has("mobileLink")) {
    conf.set("mobileLink", normalized);
  }
  return normalized;
}

export function isMobileLinkRequest(req: Request) {
  return Boolean(req.res && Reflect.get(req.res.locals, deviceKey));
}

// 接力请求已由接力入口鉴权，与设备互联一样免去本应用页面来源校验（isMobileLinkRequest 为真）；
// 权限按电脑本机主人处理，只有必须在电脑本机完成的操作由 restrictedDevice 拦截。
export function markCloudRelayRequest(res: Response) {
  Object.defineProperty(res.locals, deviceKey, { value: "cloudRelay" });
  Object.defineProperty(res.locals, relayKey, { value: true });
}

export function isCloudRelayRequest(req: Request) {
  return Boolean(req.res && Reflect.get(req.res.locals, relayKey)) || isCloudRelayActive();
}

// 只有本地扫码/配对码直连的设备未核验同一登录账号身份：按受限设备限权，Coda 会话隔离到 devices/。
// 同账号接力已由接力入口逐请求核验本人同一登录账号，等同电脑本机，共享桌面主会话记录。
export function isPairedDeviceRequest(req: Request) {
  return isMobileLinkRequest(req) && !Boolean(req.res && Reflect.get(req.res.locals, relayKey));
}

export function assertMobileLinkControl(req: Request) {
  const origin = `${req.protocol}://${req.get("host")}`;
  const sameOrigin = req.get("origin") === undefined ? req.get("referer")?.startsWith(`${origin}/`) : req.get("origin") === origin;
  const localSocket = ["127.0.0.1", "::1", "::ffff:127.0.0.1"].includes(req.socket.remoteAddress ?? "");
  const localHost = ["localhost", "127.0.0.1", "[::1]"].includes(req.hostname);
  if (isMobileLinkRequest(req) || !localSocket || !localHost || !sameOrigin ||
    (req.get("x-coda-mobile-link") !== "1" && req.get("x-coda-workspace") !== "1")) {
    throw Object.assign(new Error("只允许本机 Coda Bot 页面管理设备互联"), { status: 403 });
  }
  if (!getRuntime(req.app).supported) throw Object.assign(new Error("当前运行环境不支持共享后端"), { status: 403 });
}

const privateIpv4Pattern = /^(10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.|100\.(6[4-9]|[7-9]\d|1[01]\d|12[0-7])\.)/;
const ipv4LiteralPattern = /^(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)(?:\.(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)){3}$/;

export function getMobileLinkStatus(app: Application) {
  const runtime = getRuntime(app);
  const config = getMobileLinkConfig();
  const enabled = Boolean(runtime.listener?.server.listening);
  const now = Date.now();
  if (runtime.pairing && now - runtime.pairing.createdAt > pairingTtlMs && !runtime.pairingBusy) {
    runtime.pairing = undefined;
  }
  const tls = runtime.listener?.tls ?? runtime.tls;
  const hostAddresses = (process.env.CODA_HOST_ADDRESS ?? "")
    .split(",")
    .map(item => item.trim())
    .filter(item => ipv4LiteralPattern.test(item) && !item.startsWith("127."))
    .map(address => `https://${address}:${config.port}`);
  const addresses = Object.values(networkInterfaces()).flatMap(entries => entries ?? [])
    .filter(entry => entry.family === "IPv4" && !entry.internal && privateIpv4Pattern.test(entry.address))
    .sort((left, right) => Number(right.address.startsWith("192.168.")) - Number(left.address.startsWith("192.168.")))
    .map(entry => `https://${entry.address}:${config.port}`);
  return {
    initialized: conf.has("mobileLink"),
    enabled,
    hubEnabled: config.enabled || enabled,
    pairingAvailable: enabled && Boolean(runtime.pairing),
    lastPairedDeviceId: runtime.lastPairedDeviceId,
    port: config.port,
    addresses: [...new Set([...hostAddresses, ...addresses])],
    publicUrl: config.publicUrl,
    fingerprint: tls?.fingerprint256 ?? "",
    shortFingerprint: tls?.shortFingerprint ?? "",
    directories: config.directories,
    appVersion: app.locals.appVersion,
    deviceId: getUniqueDeviceId(),
    devices: config.devices.map(({ id, name, appVersion: savedVersion }) => {
      const seen = runtime.lastSeen.get(id);
      return { id, name, online: enabled && seen !== undefined && now - seen.at < 15000, lastSeen: seen?.at, appVersion: seen?.appVersion ?? savedVersion };
    }),
  };
}

function digest(value: string) {
  return createHash("sha256").update(value).digest("hex");
}

function matchesHash(value: string, hash: string) {
  const actual = Buffer.from(digest(value), "hex");
  const expected = Buffer.from(hash, "hex");
  return actual.length === expected.length && timingSafeEqual(actual, expected);
}

async function closeListener(listener?: Listener, stopRust = true) {
  if (!listener) return;
  try {
    if (listener.rustManaged && stopRust) {
      await requireLanTlsAuthority().stopListener("direct");
    }
  } finally {
    listener.server.close();
    for (const socket of listener.sockets.keys()) socket.destroy();
  }
}

async function listen(app: Application, port: number) {
  const useRustLanTls = isLanTlsAuthorityExpected();
  const tls = await ensureMobileLinkTls();
  const runtime = getRuntime(app);
  runtime.tls = tls;
  const gateway = express();
  let upstreamSecret = "";
  if (useRustLanTls) {
    upstreamSecret = randomBytes(32).toString("base64url");
    const expectedSecret = Buffer.from(upstreamSecret);
    gateway.use((req, res, next) => {
      const providedSecret = Buffer.from(req.get(lanProxySecretHeader) ?? "");
      if (
        !["127.0.0.1", "::1", "::ffff:127.0.0.1"].includes(req.socket.remoteAddress ?? "") ||
        providedSecret.length !== expectedSecret.length ||
        !timingSafeEqual(providedSecret, expectedSecret)
      ) {
        return void res.sendStatus(403);
      }
      delete req.headers[lanProxySecretHeader];
      delete req.headers[lanConnIdHeader];
      delete req.headers[lanTagDeviceHeader];
      next();
    });
  }
  const listener: Listener = {
    server: useRustLanTls
      ? createHttpServer(gateway)
      : createHttpsServer({ key: tls.key, cert: tls.cert, minVersion: "TLSv1.2" }, gateway),
    sockets: new Map(),
    tls,
    ...(useRustLanTls ? { rustManaged: true } : {}),
  };
  if (!useRustLanTls) {
    listener.server.on("secureConnection", tlsSocket => {
      listener.sockets.set(tlsSocket, new Set());
      tlsSocket.once("close", () => listener.sockets.delete(tlsSocket));
    });
  }
  gateway.use("/api/mobileLink/pair", express.json({ limit: "16kb" }));
  gateway.use((req, res, next) => {
    const path = posix.normalize(decodeURIComponent(new URL(req.url, "https://localhost").pathname).replaceAll("\\", "/")).toLowerCase().replace(/\/$/, "");
    if (req.method === "POST" && path === "/api/mobilelink/pair") {
      Object.defineProperty(res.locals, pairingKey, { value: true });
      return app(req, res, next);
    }
    const heartbeat = req.method === "GET" && path === "/api/mobilelink/heartbeat";
    const readonlyAccount = req.method === "GET" && (
      path === "/api/desktop/account/status" ||
      path === "/api/desktop/account/me" ||
      path === "/api/desktop/account/entitlement"
    );
    if ((!readonlyAccount && (path === "/api/desktop" || path.startsWith("/api/desktop/"))) || (!heartbeat && (path === "/api/mobilelink" || path.startsWith("/api/mobilelink/")))) {
      throw Object.assign(new Error("共享连接不能访问本机管理接口"), { status: 403 });
    }
    const token = req.get("x-coda-device-token") ?? "";
    const clientDeviceHeader = (req.get("x-coda-client-id") ?? "").trim().toLowerCase();
    const config = getMobileLinkConfig();
    const device = token.length >= 32 && token.length <= 128 && config.devices.find(item => matchesHash(token, item.tokenHash));
    if (!device || (clientDeviceHeader && clientDeviceHeader !== device.id)) {
      throw Object.assign(new Error("设备未配对或授权已撤销"), { status: 401 });
    }
    Object.defineProperty(res.locals, deviceKey, { value: device.id });
    const lastSeen = getRuntime(app).lastSeen;
    const version = req.get("x-coda-app-version");
    const appVersion = version && /^[\w.+-]{1,64}$/.test(version) ? version : undefined;
    const nextVersion = heartbeat ? appVersion : (appVersion ?? lastSeen.get(device.id)?.appVersion ?? device.appVersion);
    lastSeen.set(device.id, { at: Date.now(), appVersion: nextVersion });
    if (nextVersion && nextVersion !== device.appVersion) {
      conf.set("mobileLink", {
        ...config,
        devices: config.devices.map(item => (item.id === device.id ? { ...item, appVersion: nextVersion } : item)),
      });
    }
    if (useRustLanTls) {
      res.setHeader(lanTagDeviceHeader, device.id);
    } else {
      listener.sockets.get(req.socket)?.add(device.id);
    }
    app(req, res, next);
  });
  gateway.use((cause: unknown, _req: Request, res: Response, next: NextFunction) => {
    if (res.headersSent) return next(cause);
    const body = errorFromCause(cause);
    res.status(body.code).set("Cache-Control", "no-store").json(body);
  });
  if (useRustLanTls) {
    await new Promise<void>((resolvePromise, rejectPromise) => {
      listener.server.once("error", rejectPromise);
      listener.server.listen(0, "127.0.0.1", () => {
        listener.server.off("error", rejectPromise);
        resolvePromise();
      });
    });
    const upstreamPort = (listener.server.address() as AddressInfo).port;
    try {
      await requireLanTlsAuthority().startListener({
        profile: "direct",
        deviceId: tls.deviceId,
        preferredPort: port,
        allowFallbackPort: false,
        upstreamPort,
        upstreamSecret,
      });
    } catch (cause) {
      listener.server.close();
      throw cause;
    }
    return listener;
  }
  await new Promise<void>((resolvePromise, rejectPromise) => {
    listener.server.once("error", rejectPromise);
    listener.server.listen(port, "0.0.0.0", () => {
      listener.server.off("error", rejectPromise);
      resolvePromise();
    });
  });
  return listener;
}

export async function startMobileLinkRuntime(app: Application) {
  const runtime = getRuntime(app);
  runtime.supported = true;
  runtime.tls = await ensureMobileLinkTls().catch(cause => {
    console.error("设备互联 TLS 凭据初始化失败：", cause);
    return undefined;
  });
  startCloudRelay(app, markCloudRelayRequest);
  let config = getMobileLinkConfig();
  if (process.env.CODA_REMOTE_SERVE === "1") {
    const defaultWorkspace = resolve(dirname(conf.path), "workspaces");
    await mkdir(defaultWorkspace, { recursive: true });
    const resolvedWorkspace = await realpath(defaultWorkspace);
    const envPort = Number(process.env.CODA_MOBILE_LINK_PORT || 0);
    const port = Number.isInteger(envPort) && envPort >= 1 && envPort <= 65535 ? envPort : config.port;
    const rawPublicUrl = (process.env.CODA_MOBILE_LINK_PUBLIC_URL ?? "").trim();
    const parsedUrl = rawPublicUrl && URL.canParse(rawPublicUrl) ? new URL(rawPublicUrl) : null;
    const publicUrl = parsedUrl && parsedUrl.protocol === "https:" && !parsedUrl.username && !parsedUrl.password && parsedUrl.pathname === "/" && !parsedUrl.search && !parsedUrl.hash
      ? parsedUrl.origin
      : config.publicUrl;
    const directories = [...new Set([...config.directories, resolvedWorkspace])];
    if (!config.enabled || config.port !== port || config.publicUrl !== publicUrl || directories.length !== config.directories.length) {
      config = { ...config, enabled: true, port, publicUrl, directories };
      conf.set("mobileLink", config);
    }
  }
  if (config.enabled && !runtime.listener) {
    const listener = await listen(app, config.port);
    if (runtime.supported) runtime.listener = listener;
    else await closeListener(listener).catch(() => {});
  }
  if (process.env.CODA_REMOTE_SERVE === "1" && runtime.listener) {
    const status = getMobileLinkStatus(app);
    const source = status.publicUrl || status.addresses[0];
    if (source && !runtime.pairing) {
      const pairing = createMobilePairing(app, source);
      console.log(`[远程连接就绪]: ${pairing.url}`);
      console.log(`[12 位配对码]: ${pairing.manualCode}`);
      if (pairing.shortFingerprint) {
        console.log(`[证书核对码]: ${pairing.shortFingerprint} (${pairing.fingerprint})`);
      }
    }
  }
}

export function stopMobileLinkRuntime(app: Application) {
  const runtime = getRuntime(app);
  runtime.pairing = undefined;
  runtime.lastSeen.clear();
  void closeListener(runtime.listener).catch(() => {});
  runtime.listener = undefined;
  runtime.supported = false;
  stopCloudRelay();
}

export function suspendMobileLinkRuntime(app: Application) {
  // 切为客户端后不自动恢复共享；回到独立运行时由用户重新开启。
  if (getMobileLinkConfig().enabled) conf.set("mobileLink", { ...getMobileLinkConfig(), enabled: false });
  stopMobileLinkRuntime(app);
}

export async function configureMobileLink(app: Application, value: Omit<MobileLinkConfig, "devices">) {
  const runtime = getRuntime(app);
  if (!runtime.supported) throw Object.assign(new Error("当前运行环境不支持共享后端"), { status: 403 });
  if (runtime.changing) throw Object.assign(new Error("设备互联配置正在保存，请稍后重试"), { status: 409 });
  runtime.changing = true;
  let listener: Listener | undefined;
  try {
    let publicUrl = value.publicUrl.trim();
    if (publicUrl) {
      const url = URL.canParse(publicUrl) ? new URL(publicUrl) : null;
      if (!url || url.protocol !== "https:" || url.username || url.password || url.pathname !== "/" || url.search || url.hash) {
        throw Object.assign(new Error("公网地址必须是 HTTPS 根地址，不能包含路径、账号或参数"), { status: 400 });
      }
      publicUrl = url.origin;
    }
    const directories: string[] = [];
    for (const path of value.directories) {
      if (!isAbsolute(path)) throw Object.assign(new Error("共享目录必须是绝对路径"), { status: 400 });
      const directory = await realpath(path);
      if (!(await stat(directory)).isDirectory()) throw Object.assign(new Error("共享路径必须是文件夹"), { status: 400 });
      directories.push(directory);
    }
    const config = getMobileLinkConfig();
    const replaceListener = value.enabled && (!runtime.listener || config.port !== value.port);
    if (replaceListener) listener = await listen(app, value.port);
    if (!runtime.supported) throw Object.assign(new Error("设备互联已停止"), { status: 503 });
    conf.set("mobileLink", { ...getMobileLinkConfig(), enabled: value.enabled, port: value.port, publicUrl, directories: [...new Set(directories)] });
    runtime.pairing = undefined;
    runtime.lastSeen.clear();
    if (!value.enabled || replaceListener) {
      await closeListener(runtime.listener, !replaceListener);
      runtime.listener = listener;
    } else if (runtime.listener?.rustManaged) {
      // 共享范围变化时让已有流断开，下一次请求重新检查当前目录权限。
      await requireLanTlsAuthority().disconnectListener("direct");
    } else {
      // 共享范围变化时让已有流断开，下一次请求重新检查当前目录权限。
      for (const socket of runtime.listener?.sockets.keys() ?? []) socket.destroy();
    }
    return getMobileLinkStatus(app);
  } catch (error) {
    await closeListener(listener).catch(() => {});
    throw error;
  } finally {
    runtime.changing = false;
  }
}

export function createMobilePairing(app: Application, source: string) {
  const runtime = getRuntime(app);
  const status = getMobileLinkStatus(app);
  if (!status.enabled || !runtime.listener) throw Object.assign(new Error("请先开启设备互联"), { status: 409 });
  const tls = runtime.listener.tls;
  const url = new URL(source);
  if (url.username || url.password || url.pathname !== "/" || url.search || url.hash || ![...status.addresses, status.publicUrl].includes(url.origin)) {
    throw Object.assign(new Error("请选择当前共享地址生成配对码"), { status: 400 });
  }
  const code = randomBytes(32).toString("base64url");
  const manualCode = randomInt(1_000_000_000_000).toString().padStart(12, "0");
  const now = Date.now();
  const bindings = new Set<string>();
  const certificateBinding = certificatePairingBinding(tls.fingerprint256);
  if (certificateBinding) bindings.add(certificateBinding);
  for (const origin of [url.origin, status.publicUrl]) {
    if (!origin || !URL.canParse(origin)) continue;
    const hostBinding = hostnamePairingBinding(new URL(origin).hostname);
    if (hostBinding) bindings.add(hostBinding);
  }
  runtime.lastPairedDeviceId = undefined;
  runtime.pairing = {
    codeHash: digest(code),
    manualCode,
    bindings: [...bindings],
    createdAt: now,
    manualAttempts: 0,
    manualWindowStartedAt: now,
  };
  return {
    qrCode: JSON.stringify({
      type: "codaMobile",
      version: 2,
      deviceId: getUniqueDeviceId(),
      appVersion: app.locals.appVersion,
      url: url.origin,
      name: hostname(),
      code,
      fingerprint: tls.fingerprint256,
    }),
    manualCode,
    url: url.origin,
    fingerprint: tls.fingerprint256,
    shortFingerprint: tls.shortFingerprint,
  };
}

export async function pairMobileDevice(
  req: Request,
  input: { code?: string; clientNonce?: string; clientProof?: string; name: string; deviceId: string; appVersion?: string },
) {
  if (!req.res || !Reflect.get(req.res.locals, pairingKey)) {
    throw Object.assign(new Error("请连接设备互联共享端口进行配对"), { status: 403 });
  }
  const runtime = getRuntime(req.app);
  const tls = runtime.listener?.tls ?? runtime.tls;
  if (!tls) {
    throw Object.assign(new Error("设备互联 TLS 证书尚未就绪"), { status: 503 });
  }
  const now = Date.now();
  if (runtime.pairing && now - runtime.pairing.createdAt > pairingTtlMs && !runtime.pairingBusy) {
    runtime.pairing = undefined;
  }
  const pairing = runtime.pairing;
  if (runtime.pairingBusy) {
    throw Object.assign(new Error("配对请求正在处理，请稍后重试"), { status: 429 });
  }

  const isManual = input.clientNonce !== undefined || input.clientProof !== undefined;
  if (typeof input.code === "string" && /^\d{12}$/.test(input.code)) {
    throw Object.assign(new Error("12 位配对码不支持明文传输，请把两端更新到同一版本"), { status: 400 });
  }

  let serverProof: string | undefined;
  if (isManual) {
    if (
      input.code !== undefined ||
      typeof input.clientNonce !== "string" ||
      typeof input.clientProof !== "string"
    ) {
      throw Object.assign(new Error("配对验证参数无效"), { status: 400 });
    }
    if (pairing) {
      if (now - pairing.manualWindowStartedAt >= 60000) {
        pairing.manualAttempts = 0;
        pairing.manualWindowStartedAt = now;
      }
      if (pairing.manualAttempts >= 10) {
        req.res.set("Retry-After", String(Math.ceil((pairing.manualWindowStartedAt + 60000 - now) / 1000)));
        throw Object.assign(new Error("配对码尝试过于频繁，请稍后重试或扫描二维码"), { status: 429 });
      }
      pairing.manualAttempts++;
    }
    runtime.pairingBusy = true;
    try {
      const fallbackBinding = certificatePairingBinding(tls.fingerprint256);
      if (!pairing || !pairing.bindings.length || !fallbackBinding) {
        // 无配对状态时也执行一次等价开销的推导，避免按响应时间区分是否存在待配对码。
        await deriveManualPairingProofs("000000000000", fallbackBinding ?? "host:invalid.local", input.clientNonce);
        throw Object.assign(new Error("配对码无效或已使用，请重新获取"), { status: 401 });
      }
      for (const binding of pairing.bindings) {
        const proofs = await deriveManualPairingProofs(pairing.manualCode, binding, input.clientNonce);
        if (!verifyPairingProof(input.clientProof, proofs.clientProof)) continue;
        if (runtime.pairing !== pairing) break;
        serverProof = proofs.serverProof;
        // ACT: 配对码仅属于当前进程；验证通过后立即同步消费，重复及并发请求只能成功一次。
        runtime.pairing = undefined;
        break;
      }
      if (!serverProof) {
        throw Object.assign(new Error("配对码无效、已过期或服务器证书不匹配，请重新获取"), { status: 401 });
      }
    } finally {
      runtime.pairingBusy = false;
    }
  } else {
    if (typeof input.code !== "string" || input.code.length < 32 || input.code.length > 128) {
      throw Object.assign(new Error("配对码格式无效，请扫描新版二维码"), { status: 400 });
    }
    if (!pairing || !matchesHash(input.code, pairing.codeHash)) {
      throw Object.assign(new Error("配对码无效或已使用，请重新获取"), { status: 401 });
    }
    runtime.pairing = undefined;
  }

  if (!isValidDeviceUuid(input.deviceId)) {
    throw Object.assign(new Error("缺少有效的设备唯一标识符，请升级客户端后重新配对"), { status: 400 });
  }
  const clientDeviceId = input.deviceId.trim().toLowerCase();
  const clientVersion = input.appVersion && /^[\w.+-]{1,64}$/.test(input.appVersion) ? input.appVersion : undefined;
  const deviceToken = randomBytes(32).toString("base64url");
  const config = getMobileLinkConfig();
  const hadExisting = config.devices.some(item => item.id === clientDeviceId);
  if (hadExisting) {
    if (runtime.listener?.rustManaged) {
      await requireLanTlsAuthority().disconnectListener("direct", clientDeviceId);
    } else {
      for (const [socket, socketDevices] of runtime.listener?.sockets ?? []) {
        if (socketDevices.has(clientDeviceId)) socket.destroy();
      }
    }
  }
  const nextDevice: MobileLinkPairedDevice = {
    id: clientDeviceId,
    name: input.name.trim(),
    tokenHash: digest(deviceToken),
    uidBound: true,
    ...(clientVersion ? { appVersion: clientVersion } : {}),
  };
  const nextDevices = [...config.devices.filter(item => item.id !== clientDeviceId), nextDevice];
  conf.set("mobileLink", { ...config, devices: nextDevices });
  runtime.lastPairedDeviceId = clientDeviceId;
  if (clientVersion) {
    runtime.lastSeen.set(clientDeviceId, { at: now, appVersion: clientVersion });
  }
  return {
    deviceToken,
    deviceId: getUniqueDeviceId(),
    name: hostname(),
    appVersion: req.app.locals.appVersion,
    fingerprint: tls.fingerprint256,
    shortFingerprint: tls.shortFingerprint,
    ...(serverProof ? { serverProof } : {}),
  };
}

export async function revokeMobileDevice(app: Application, id: string) {
  const config = getMobileLinkConfig();
  conf.set("mobileLink", { ...config, devices: config.devices.filter(item => item.id !== id) });
  const runtime = getRuntime(app);
  if (runtime.lastPairedDeviceId === id) runtime.lastPairedDeviceId = undefined;
  runtime.lastSeen.delete(id);
  if (runtime.listener?.rustManaged) {
    await requireLanTlsAuthority().disconnectListener("direct", id);
  } else {
    for (const [socket, devices] of runtime.listener?.sockets ?? []) if (devices.has(id)) socket.destroy();
  }
}
