import { shallowRef } from "vue";
import { locale } from "@coda/i18n/vue";
import { createIdentityClient, type IdentityUser } from "@coda/identity/client";

// 接力入口使用服务端写入的 HttpOnly Cookie。跨标签切换账号时，先在 Web Locks 内更新修订号，再广播状态。
let epoch = 0;
export const sessionUser = shallowRef<IdentityUser | null>(null);

// 跨标签页只广播“开始/结束”和一个仅在 Web Locks 内分配的单调修订号；不含身份、结果或任何凭据。
type SessionNotice = { type: "transition"; revision: number } | { type: "changed"; revision: number };
const revisionKey = "coda.cloud.revision";
// 45 秒只是发送方失联的上限；取得锁之后的请求另有客户端 30 秒超时。
const transitionTtl = 45000;
const sessionChannel = typeof BroadcastChannel === "undefined" ? undefined : new BroadcastChannel("coda.cloud.session");
const listeners = new Set<() => void>();

let localTransition = 0;
let activeRevision = 0;
let pendingRevision = 0;
let remoteTimer: ReturnType<typeof setTimeout> | undefined;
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
function initialRevision() { try { return readRevision(); } catch { return 0; } }

// 启动身份读取也在同一把锁内：另一页正在改写 Cookie 时先等它提交再读；身份结果与完成水位在同一个锁回调内取得。
async function readIdentityAfterPendingChanges<T>(run: () => Promise<T>): Promise<T> {
  if (!navigator.locks) return run();
  localTransition++;
  notify();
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
      if (activeRevision <= appliedRevision) { activeRevision = 0; clearTimeout(remoteTimer); }
      if (pendingRevision <= pairedRevision) pendingRevision = 0;
    }
    localTransition--;
    if (localTransition === 0 && pendingRevision > appliedRevision) { pendingRevision = 0; location.reload(); }
    notify();
  }
  return result;
}

export function isTransitioning() { return localTransition > 0 || activeRevision > 0; }

sessionChannel?.addEventListener("message", (event: MessageEvent<SessionNotice>) => {
  const revision = event.data?.revision;
  if (!Number.isSafeInteger(revision) || revision < 1) return;
  if (event.data.type === "transition") applyTransition(revision);
  else if (event.data.type === "changed") applyResult(revision);
});
function notify() { for (const listener of listeners) listener(); }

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

// 转换失败后供整页重载后展示的非敏感提示；只存错误文本。
const noticeKey = "coda.cloud.notice";
function saveFailureNotice(text: string) {
  const safe = text.replace(/[\u0000-\u001f\u007f]/g, " ").trim().slice(0, 200);
  try { sessionStorage.setItem(noticeKey, safe); } catch { /* 存储不可用时提示丢失，不影响恢复 */ }
}
export function readFailureNotice() {
  try { return sessionStorage.getItem(noticeKey) ?? ""; }
  catch { return ""; }
}
export function clearFailureNotice() {
  try { sessionStorage.removeItem(noticeKey); } catch { /* 存储不可用时无可清理 */ }
}

// 已进入锁回调却拿不到确定结果时，按实际 Cookie 整页重载，而不是猜测并保留旧界面。
export function isRecovering(error: unknown) { return error instanceof Error && error.name === "SessionRecovery"; }
function recover(cause: unknown): never {
  saveFailureNotice(message(cause));
  location.reload();
  throw Object.assign(new Error("账号状态正在按服务端恢复"), { name: "SessionRecovery" });
}

// 登录与退出都会改写共享 Cookie，必须在跨标签页锁内串行；修订号在锁内分配并在锁内提交。
async function runCookieChange<T>(run: () => Promise<T>): Promise<T> {
  if (!navigator.locks) throw new Error("当前浏览器不支持安全的账号切换，请升级浏览器");
  if (!sessionChannel) throw new Error("当前浏览器不支持跨标签页会话同步，请升级浏览器");
  readRevision();
  localTransition++;
  notify();
  let entered = false;
  let started = false;
  let result: T;
  try {
    result = await navigator.locks.request("coda.cloud.cookie", { signal: AbortSignal.timeout(45000) }, async () => {
      entered = true;
      const base = readRevision();
      writeRevision(base);
      const revision = base + 1;
      if (activeRevision < revision) { activeRevision = 0; clearTimeout(remoteTimer); }
      broadcast({ type: "transition", revision });
      notify();
      started = true;
      try {
        return await run();
      } finally {
        try {
          writeRevision(revision);
          appliedRevision = revision;
          broadcast({ type: "changed", revision });
        } catch (error) {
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
    if (localTransition === 0 && pendingRevision > appliedRevision) { pendingRevision = 0; location.reload(); }
    if (activeRevision <= appliedRevision) { activeRevision = 0; clearTimeout(remoteTimer); }
    notify();
  }
  return result;
}

// 入口请求只发往同源服务。切换身份后丢弃在途响应，服务端再次核对账号和租户。
async function sendSession(input: Parameters<typeof fetch>[0], init?: RequestInit) {
  const url = new URL(input instanceof Request ? input.url : input, location.href);
  if (url.origin !== location.origin || !url.pathname.startsWith("/api/")) throw new Error("接力接口地址无效");
  const current = epoch;
  const headers = new Headers(init?.headers);
  const currentUser = sessionUser.value;
  if (currentUser) {
    headers.set("x-coda-user", currentUser.id);
    if (currentUser.tenant) headers.set("x-coda-tenant", currentUser.tenant);
  }
  headers.set("Accept-Language", locale.value);
  const response = await fetch(input, { ...init, headers, credentials: "same-origin", cache: "no-store" });
  if (current !== epoch) throw new DOMException("账号已切换", "AbortError");
  const mismatch = response.headers.get("x-coda-identity") === "mismatch";
  // 中继单独拒绝设备请求时保留入口身份，用户仍能切换账号或退出。
  if (!mismatch && response.status === 401 && url.pathname.startsWith("/api/relay/")) {
    throw Object.assign(new Error("接力未获授权，请切换账号或重新登录"), { status: 401 });
  }
  if (mismatch || (currentUser && response.status === 401 && !isTransitioning())) {
    epoch++;
    sessionUser.value = null;
    throw new Error(mismatch ? "页面登录身份已变化，请重新登录" : "登录已失效，请重新登录");
  }
  return response;
}

const identity = createIdentityClient(Object.assign(sendSession, { preconnect: fetch.preconnect }) as typeof fetch);

export async function request<T>(path: string, method = "GET", body?: unknown): Promise<T> {
  const current = epoch;
  const response = await sendSession(path, {
    method,
    signal: AbortSignal.timeout(30000),
    ...(body === undefined ? {} : { headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }),
  });
  const result = await response.json().catch(() => null) as { code: number; data: T; message?: string } | null;
  if (current !== epoch) throw new DOMException("账号已切换", "AbortError");
  if (!response.ok || result?.code !== 200) throw new Error(result?.message || "接力请求失败");
  return result.data;
}

// 与账号切换使用同一把锁，覆盖从读取最新设置到整份提交的整个过程。
export async function savePreference<T>(save: () => Promise<T>): Promise<T> {
  if (!navigator.locks) {
    if (!sessionUser.value) return save();
    throw new Error("当前浏览器无法安全保存设置，请升级浏览器");
  }
  const current = epoch;
  return navigator.locks.request("coda.cloud.cookie", { signal: AbortSignal.timeout(45000) }, async () => {
    if (current !== epoch || isTransitioning()) throw new Error("账号已切换，请刷新后再试");
    return save();
  });
}

const loginNonceKey = "coda.cloud.loginNonce";

export function startLogin(prompt?: "select_account") {
  const bytes = new Uint8Array(32);
  crypto.getRandomValues(bytes);
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  const nonce = btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
  try { sessionStorage.setItem(loginNonceKey, nonce); }
  catch { throw new Error("当前浏览器禁止会话存储，无法发起安全登录"); }
  const target = new URL("/api/cloud/auth/login", location.origin);
  target.searchParams.set("login_nonce", nonce);
  if (prompt) target.searchParams.set("prompt", prompt);
  location.assign(target.toString());
}

async function commitOidcLogin(ticket: string) {
  let loginNonce = "";
  try {
    loginNonce = sessionStorage.getItem(loginNonceKey) ?? "";
    sessionStorage.removeItem(loginNonceKey);
  } catch {
    throw new Error("当前浏览器禁止会话存储，无法完成登录确认");
  }
  if (!/^[A-Za-z0-9_-]{43}$/.test(loginNonce)) throw new Error("登录请求已过期或不属于当前标签页，请重新登录");
  const response = await sendSession("/api/cloud/auth/commit", {
    method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ ticket, loginNonce }), signal: AbortSignal.timeout(30000),
  });
  const result = await response.json().catch(() => null) as { code: number; data?: { user?: IdentityUser }; message?: string } | null;
  if (!response.ok || !result || result.code !== 200 || !result.data?.user) {
    throw Object.assign(new Error(result?.message || "登录确认失败"), { status: response.status });
  }
}

const callbackErrorMessages: Record<string, string> = {
  invalid_callback: "登录回调参数无效，请重新发起登录",
  expired: "登录请求已过期，请重新发起登录",
  access_denied: "登录未完成或授权已拒绝",
  upstream_error: "服务暂时不可用，请稍后再试",
};

// 启动时读取登录状态：回调票据在锁内提交，否则在锁内读取当前身份。
export async function bootSession() {
  const searchParams = new URLSearchParams(location.search);
  const authTicket = searchParams.get("auth_ticket");
  const callbackError = searchParams.get("auth_error");
  if (authTicket || callbackError) {
    searchParams.delete("auth_ticket");
    searchParams.delete("auth_error");
    const cleanQuery = searchParams.toString();
    history.replaceState(history.state, "", `${location.pathname}${cleanQuery ? `?${cleanQuery}` : ""}${location.hash}`);
    if (callbackError) saveFailureNotice(callbackErrorMessages[callbackError] ?? "登录验证未完成，请重新登录");
  }
  let user: IdentityUser | null = null;
  try {
    user = authTicket
      ? await runCookieChange(async () => { await commitOidcLogin(authTicket); return identity.me(); })
      : await readIdentityAfterPendingChanges(() => identity.me());
  } catch (cause) {
    if ((cause as { status?: number }).status !== 401) throw cause;
  }
  if (user && authTicket) clearFailureNotice();
  epoch++;
  sessionUser.value = user;
}

// 退出成功后整页回到登录；失败或结果不确定时由 runCookieChange 按真实 Cookie 重载。
export async function logout() {
  epoch++;
  const result = await runCookieChange(() => identity.logout());
  sessionUser.value = null;
  if (!result.upstreamSignedOut) saveFailureNotice("本站已退出，账号站点暂未确认退出");
  location.reload();
}

export function message(error: unknown) {
  if (error instanceof TypeError && /fetch|NetworkError|Load failed/i.test(error.message)) return "网络连接未完成，请检查网络";
  return error instanceof Error ? error.message : "操作未完成";
}
