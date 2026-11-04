import { createIdentityClient } from "@coda/identity/client";
import { createCloudMediaTransport, createCloudMusicTransport, createMusicClient } from "@coda/media/client";
import type { MediaModel, MediaType, GeneratedMedia, MusicTaskPayload } from "@coda/media/types";

export type ProjectOrigin = "cloud" | "desktop";
export type Project = { id: string; name: string; origin: ProjectOrigin; createdAt: number; updatedAt: number };
export type Asset = { id: string; projectId: string; name: string; mimeType: string; size: number; kind: "input" | "generated" | "export"; createdAt: number };
export type Task = { id: string; requestId: string; projectId: string; state: "queued" | "running" | "succeeded" | "failed" | "cancelled" | "unknown";
  mediaType: MediaType; result?: { code: number; data: GeneratedMedia[] | MusicTaskPayload | null; message: string }; trackingStopped?: boolean; createdAt: number };
export type ChatTurn = { id: string; requestId: string; projectId: string; state: "running" | "succeeded" | "failed" | "unknown";
  modelId: string; prompt: string; reply?: string; message?: string; createdAt: number };
export type Preferences = { ui?: { theme?: "light" | "dark" | "system"; language?: string; primaryColor?: string; fontScale?: number } };
export type Settings = { revision: string; preferences: Preferences };
export type CloudStatus = { generationEnabled: boolean; textEnabled: boolean };
export type { MediaModel };

let epoch = 0;
let signedOut = () => {};
let identityMismatch = () => {};
let expectedUserId = "";
export function setSignedOutHandler(handler: () => void) { signedOut = handler; }
export function setIdentityMismatchHandler(handler: () => void) { identityMismatch = handler; }
export function resetSession() { epoch++; }
export function sessionSnapshot() {
  const current = epoch;
  const userId = expectedUserId;
  return () => {
    if (current !== epoch || userId !== expectedUserId || !userId || isTransitioning() || readRevision() !== appliedRevision) throw new DOMException("账号状态已变化", "AbortError");
  };
}
// 预期身份只用于让服务端拒绝错位请求，不是凭据，也不写入 localStorage。
export function setExpectedUser(id: string) { expectedUserId = id; }

// 跨标签页只广播“开始/结束”和一个仅在 Web Locks 内分配的单调修订号。
// 修订号只用于排序与丢弃迟到消息；不含身份、结果或任何凭据。
// localStorage 里的数字只代表**已完成**的转换，分配后、提交前不会写入。
type SessionNotice = { type: "transition"; revision: number } | { type: "changed"; revision: number };
const revisionKey = "coda.cloud.revision";
// 45 秒只是发送方失联的上限；取得锁之后的请求另有客户端 30 秒超时。
const transitionTtl = 45000;
const sessionChannel = typeof BroadcastChannel === "undefined" ? undefined : new BroadcastChannel("coda.cloud.session");
const listeners = new Set<() => void>();

let localTransition = 0;
// 已收到但尚未结束的远端转换；只保留最新一个。
let activeRevision = 0;
// 本地转换期间收到的结束通知，留到本地结束后再判断。
let pendingRevision = 0;
let remoteTimer: ReturnType<typeof setTimeout> | undefined;
// 已提交的完成水位：只有写入 localStorage 之后才算“已应用”。
let appliedRevision = initialRevision();

function readRevision() {
  let raw: string | null;
  try { raw = localStorage.getItem(revisionKey); }
  catch { throw new Error("当前浏览器禁止本地存储，无法安全切换账号"); }
  const value = Number(raw ?? 0);
  return Number.isSafeInteger(value) && value > 0 ? value : 0;
}
function writeRevision(value: number) {
  try { localStorage.setItem(revisionKey, String(value)); }
  catch { throw new Error("当前浏览器禁止本地存储，无法安全切换账号"); }
}
// 导入时只读取“已完成”水位；存储不可用在真正发起转换时明确报错。
function initialRevision() { try { return readRevision(); } catch { return 0; } }

// 启动身份读取也在同一把锁内进行：若另一页正在改写 Cookie，先等它提交完成再读，避免读到转换前的身份。
// 只读、不分配 revision、不广播，也不改变任何 Cookie；读取期间把本页视为“转换中”，
// 使同一转换的 changed 只记入 pending 而不会在读取过程中触发重载。
// 身份结果与完成水位必须在**同一个锁回调内**取得：锁外再读水位可能已经属于下一次转换。
export async function readIdentityAfterPendingChanges<T>(run: () => Promise<T>): Promise<T> {
  if (!navigator.locks) return run();
  localTransition++;
  notify();
  // pairedRevision 只在锁回调内连同身份结果一起确定；读取失败时不配对，也不推高水位。
  let pairedRevision = 0;
  let paired = false;
  let result: T;
  try {
    result = await navigator.locks.request("coda.cloud.cookie", { signal: AbortSignal.timeout(45000) }, async () => {
      const value = await run();
      pairedRevision = readRevision();
      paired = true;
      return value;
    });
  } finally {
    if (paired) {
      if (pairedRevision > appliedRevision) appliedRevision = pairedRevision;
      // 读取覆盖到的更旧活动转换不再阻塞本页只读。
      if (activeRevision <= appliedRevision) { activeRevision = 0; clearTimeout(remoteTimer); }
      // 已被这次读取覆盖的旧 pending 清零；更新的 pending 保留到本地收尾后再处理。
      if (pendingRevision <= pairedRevision) pendingRevision = 0;
    }
    localTransition--;
    // 本地收尾后，读取之后确实又完成了新的转换才重载。
    if (localTransition === 0 && pendingRevision > appliedRevision) { pendingRevision = 0; location.reload(); }
    notify();
  }
  return result;
}

export function isTransitioning() { return localTransition > 0 || activeRevision > 0; }
// 另一页正在切换：用于“暂时只读/稍后再试”的提示，不含本页自己的操作。
export function isRemoteTransitioning() { return activeRevision > 0; }

sessionChannel?.addEventListener("message", (event: MessageEvent<SessionNotice>) => {
  const revision = event.data?.revision;
  if (!Number.isSafeInteger(revision) || revision < 1) return;
  if (event.data.type === "transition") applyTransition(revision);
  else if (event.data.type === "changed") applyResult(revision);
});
function notify() { for (const listener of listeners) listener(); }

// 收到开始：比已应用或已活动更旧的忽略；45 秒没有结束时按同一结束路径处理。
function applyTransition(revision: number) {
  if (revision <= appliedRevision || revision <= activeRevision) return;
  activeRevision = revision;
  clearTimeout(remoteTimer);
  remoteTimer = setTimeout(() => {
    if (activeRevision === revision) activeRevision = 0;
    applyResult(revision);
  }, transitionTtl);
  notify();
}
// 收到结束：更旧的忽略；仍有更新的活动转换时等它结束；本页正在转换则推迟到本地结束再判断。
function applyResult(revision: number) {
  if (revision <= appliedRevision) return;
  if (activeRevision > revision) { notify(); return; }
  activeRevision = 0;
  clearTimeout(remoteTimer);
  if (localTransition > 0) { pendingRevision = Math.max(pendingRevision, revision); notify(); return; }
  location.reload();
}

export function onSessionNotice(listener: () => void) { listeners.add(listener); return () => listeners.delete(listener); }
function broadcast(notice: SessionNotice) { sessionChannel?.postMessage(notice); }

// 转换失败后供整页重载后展示的非敏感提示；只存错误文本，不存 token、userId 或 challenge。
const noticeKey = "coda.cloud.notice";
export function saveFailureNotice(text: string) {
  // 只保留可展示的短文本，避免把响应体或凭据写进会话存储。
  const safe = text.replace(/[\u0000-\u001f\u007f]/g, " ").trim().slice(0, 200);
  try { sessionStorage.setItem(noticeKey, safe); } catch { /* 存储不可用时提示丢失，不影响恢复 */ }
}
// 读取不删除：启动读取失败时可能还会按真实 Cookie 补偿重载一次，提示要能跨这次重载继续显示。
// 只有用户关闭提示或主动登录成功才清除。
export function readFailureNotice() {
  try { return sessionStorage.getItem(noticeKey) ?? ""; }
  catch { return ""; }
}
export function clearFailureNotice() {
  try { sessionStorage.removeItem(noticeKey); } catch { /* 存储不可用时无可清理 */ }
}

// 已进入锁回调却拿不到确定结果时，Cookie 的真实状态无法从 Promise 推断（网络错误、超时、响应解析失败、
// 另一页先改 Cookie……）。此时按实际 Cookie 整页重载，而不是在 catch 里猜测并保留旧界面。
export function isRecovering(error: unknown) { return error instanceof Error && error.name === "SessionRecovery"; }
function recover(cause: unknown): never {
  saveFailureNotice(message(cause));
  location.reload();
  throw Object.assign(new Error("账号状态正在按服务端恢复"), { name: "SessionRecovery" });
}

// 登录、2FA 与退出都会改写共享 Cookie，必须在跨标签页锁内串行。
// revision 在锁内分配、在锁内提交（写入 localStorage）后才算本页已应用；提交前 Cookie 尚未被确认。
export async function runCookieChange<T>(run: () => Promise<T>): Promise<T> {
  if (!navigator.locks) throw new Error("当前浏览器不支持安全的账号切换，请升级浏览器");
  if (!sessionChannel) throw new Error("当前浏览器不支持跨标签页会话同步，请升级浏览器");
  readRevision();
  localTransition++;
  notify();
  let entered = false;
  // 已开始执行 Cookie 操作；此前失败（存储不可写）没有改写 Cookie，不需要重载。
  let started = false;
  let result: T;
  try {
    result = await navigator.locks.request("coda.cloud.cookie", { signal: AbortSignal.timeout(45000) }, async () => {
      entered = true;
      // 分配修订号但不提交：先写一次相同的已完成值，确认存储可写且不推进水位。
      const base = readRevision();
      writeRevision(base);
      const revision = base + 1;
      // 本页已取得更新的修订号，更旧的远端转换不再影响本页。
      if (activeRevision < revision) { activeRevision = 0; clearTimeout(remoteTimer); }
      broadcast({ type: "transition", revision });
      notify();
      started = true;
      try {
        return await run();
      } finally {
        // 先提交完成水位再广播：新打开/重载的页面只会看到已完成的转换。
        try {
          writeRevision(revision);
          appliedRevision = revision;
          broadcast({ type: "changed", revision });
        } catch (error) {
          // 提交失败说明本页无法记录完成水位：仍广播 changed 让其他页按真实 Cookie 恢复，本页随后走 recover。
          appliedRevision = revision;
          broadcast({ type: "changed", revision });
          saveFailureNotice("账号状态无法在本机记录，请检查浏览器存储设置");
          location.reload();
          throw error;
        }
      }
    });
  } catch (cause) {
    if (!entered) {
      if (cause instanceof DOMException && cause.name === "TimeoutError") throw new Error("账号正在其他标签页操作，请稍后再试");
      throw cause;
    }
    if (!started || isRecovering(cause)) throw cause;
    recover(cause);
  } finally {
    localTransition--;
    // 本地已有更新结果时保留它（含 2FA challenge）；只有确实存在更新的远端结果才重载。
    if (localTransition === 0 && pendingRevision > appliedRevision) { pendingRevision = 0; location.reload(); }
    // 若仍有更新的远端转换在进行，本页继续只读，等它的结束通知再处理。
    if (activeRevision <= appliedRevision) { activeRevision = 0; clearTimeout(remoteTimer); }
    notify();
  }
  return result;
}

// 公开身份入口的 401 表示“这次登录/验证失败”，不是“当前会话失效”，不能据此清掉其他标签页的界面。
const publicAuthPath = /^\/api\/cloud\/auth\/(?:login|callback|commit)$/;

const sessionFetch = Object.assign(async (input: Parameters<typeof fetch>[0], init?: RequestInit) => {
  const current = epoch;
  const headers = new Headers(init?.headers);
  if (expectedUserId) headers.set("x-coda-user", expectedUserId);
  const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url, location.origin);
  const response = await fetch(input, { credentials: "same-origin", cache: "no-store", ...init, headers });
  if (current !== epoch) throw new DOMException("账号已切换", "AbortError");
  if (response.headers.get("x-coda-identity") === "mismatch") { resetSession(); identityMismatch(); throw new DOMException("页面登录身份已变化", "AbortError"); }
  // 退出尚未结束时收到 401 不能提前开放登录，否则迟到的退出响应会清掉新站点 Cookie。
  if (response.status === 401 && !isTransitioning() && !publicAuthPath.test(url.pathname)) signedOut();
  return response;
}, { preconnect: fetch.preconnect }) as typeof fetch;

export async function musicSessionFetch(url: string, init?: RequestInit) {
  const check = sessionSnapshot();
  check();
  const response = await sessionFetch(url, init);
  check();
  const json = response.json.bind(response);
  response.json = async () => { const result = await json(); check(); return result; };
  return response;
}

export const identity = createIdentityClient(sessionFetch);
export const mediaTransport = createCloudMediaTransport(sessionFetch);
export const musicTransport = createCloudMusicTransport(sessionFetch);
export const musicClient = createMusicClient(musicTransport);

const loginNonceKey = "coda.cloud.loginNonce";

export function createLoginNonce(): string {
  const bytes = new Uint8Array(32);
  crypto.getRandomValues(bytes);
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  const nonce = btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
  try {
    sessionStorage.setItem(loginNonceKey, nonce);
  } catch {
    throw new Error("当前浏览器禁止会话存储，无法发起安全登录");
  }
  return nonce;
}

export async function commitOidcLogin(ticket: string): Promise<{ id: string; username: string; displayName: string }> {
  let loginNonce = "";
  try {
    loginNonce = sessionStorage.getItem(loginNonceKey) ?? "";
    sessionStorage.removeItem(loginNonceKey);
  } catch {
    throw new Error("当前浏览器禁止会话存储，无法完成登录确认");
  }
  if (!/^[A-Za-z0-9_-]{43}$/.test(loginNonce)) {
    throw new Error("登录请求已过期或不属于当前标签页，请重新登录");
  }
  const response = await sessionFetch("/api/cloud/auth/commit", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ ticket, loginNonce }),
    signal: AbortSignal.timeout(30000),
  });
  const result = await response.json().catch(() => null);
  if (!response.ok || !result || result.code !== 200 || !result.data?.user) {
    throw Object.assign(new Error(result?.message || "登录确认失败"), { status: response.status });
  }
  return result.data.user;
}

export async function request<T>(path: string, { method = "GET", body, signal }: { method?: string; body?: unknown; signal?: AbortSignal } = {}): Promise<T> {
  // 退出、登录或另一标签页正在改写 Cookie 时不再发业务请求，避免旧页面把结果写进新会话。
  if (isTransitioning()) throw new Error("账号正在切换，请稍后再试");
  const current = epoch;
  const response = await sessionFetch(`/api/cloud/${path}`, { method, signal: signal ? AbortSignal.any([signal, AbortSignal.timeout(30000)]) : AbortSignal.timeout(30000),
    ...(body === undefined ? {} : { headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }) });
  const result = await response.json().catch(() => null);
  if (current !== epoch) throw new DOMException("账号已切换", "AbortError");
  if (!response.ok || !result || result.code !== 200) throw Object.assign(new Error(result?.message || `请求失败（${response.status}）`), { status: response.status });
  return result.data;
}
export async function upload(projectId: string, file: File, clientRef?: string, kind: "input" | "export" = "input") {
  const current = epoch;
  const limits = { image: 20 * 1024 * 1024, video: 200 * 1024 * 1024, audio: 200 * 1024 * 1024 };
  const type = file.type.split("/", 1)[0] as keyof typeof limits;
  const limit = limits[type];
  if (!file.size || !limit) throw new Error("请选择图片、视频或音频文件");
  if (file.size > limit) throw new Error(type === "image" ? "图片不能超过 20 MB" : "音频和视频不能超过 200 MB");
  const query = new URLSearchParams({ projectId, name: file.name, mimeType: file.type, kind, ...(clientRef ? { clientRef } : {}) });
  const response = await sessionFetch(`/api/cloud/assets/upload?${query}`, {
    method: "PUT", headers: { "Content-Type": "application/octet-stream" }, body: file,
  });
  const result = await response.json().catch(() => null);
  if (current !== epoch) throw new DOMException("账号已切换", "AbortError");
  if (!response.ok || !result || result.code !== 200) throw new Error(result?.message || "上传失败");
  return result.data as Asset;
}
// 桌面来源工程在线只读：页面只隐藏/禁用写操作，真正的拒绝由服务端逐接口执行。
export function readOnly(project: Project | undefined) {
  return project?.origin === "desktop";
}
export function projectLabel(project: Project | undefined) {
  return project ? `${project.name}（${readOnly(project) ? "桌面工程，线上只读" : "线上工程"}）` : "";
}
export function assetUrl(projectId: string, id: string, download = false) {
  return `/api/cloud/assets/read?${new URLSearchParams({ projectId, id, ...(download ? { download: "1" } : {}) })}`;
}
export async function downloadAsset(projectId: string, id: string) {
  if (isTransitioning()) throw new Error("账号正在切换，请稍后再试");
  const check = sessionSnapshot();
  const response = await sessionFetch(assetUrl(projectId, id, true), { signal: AbortSignal.timeout(120000) });
  if (!response.ok) throw new Error(`下载素材失败（${response.status}）`);
  const blob = await response.blob();
  check();
  return blob;
}
export function message(error: unknown) {
  if (error instanceof TypeError && /fetch|NetworkError|Load failed/i.test(error.message)) return "网络连接未完成，请检查网络";
  return error instanceof Error ? error.message : "操作未完成";
}
export function formatSize(bytes: number) {
  if (bytes >= 1024 * 1024 * 1024) {
    const value = bytes / 1024 / 1024 / 1024;
    return `${Number.isInteger(value) ? value : value.toFixed(1)} GiB`;
  }
  return bytes < 1024 * 1024 ? `${(bytes / 1024).toFixed(1)} KB` : `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}
export const stateLabels = { queued: "排队中", running: "处理中", succeeded: "已完成", failed: "未完成", cancelled: "已取消", unknown: "结果待确认" };
