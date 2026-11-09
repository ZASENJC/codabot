import axios from "axios";
import { ref } from "vue";
import { createIdentityClient, type IdentityUser } from "@coda/identity/client";
import type { TenantId } from "@coda/identity/types";
import { isWeb } from "./host";
import { isCloudRelay } from "./platform";

// 线上 Web 工作台会话：SSO 由服务端 BFF 写入 Cookie，页面不保存任何令牌。
// 跨标签页规则沿用工作台会话约定：改写 Cookie 在 Web Locks 内串行，完成水位写入 localStorage 后广播，
// 每个请求带预期身份头 x-coda-user，服务端发现身份错位返回 409 时本页清空并要求重新登录。

let epoch = 0;
let signedOut = () => {};
let identityMismatch = () => {};
let expectedUserId = "";
let currentUser: IdentityUser | null = null;
export function setSignedOutHandler(handler: () => void) { signedOut = handler; }
export function setIdentityMismatchHandler(handler: () => void) { identityMismatch = handler; }
export function resetSession() { epoch++; }
// 预期身份只用于让服务端拒绝错位请求，不是凭据，也不写入 localStorage。
export function setExpectedUser(user: IdentityUser | null) { expectedUserId = user?.id ?? ""; currentUser = user; }
export function sessionUser() { return currentUser; }
export function sessionTenant(): TenantId { return currentUser?.tenant ?? "coda"; }

// 线上 Web 未登录也能浏览界面；用户要发起请求（输入、新建、接力等）时弹出登录框。
export const loginPrompt = ref(false);
export function requireLogin() {
  if (!isWeb || currentUser) return true;
  loginPrompt.value = true;
  return false;
}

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
export async function readIdentityAfterPendingChanges<T>(run: () => Promise<T>): Promise<T> {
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
export function isRemoteTransitioning() { return activeRevision > 0; }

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
export function saveFailureNotice(text: string) {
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
export async function runCookieChange<T>(run: () => Promise<T>): Promise<T> {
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

// 公开身份入口的 401 表示“这次登录失败”，不是“当前会话失效”。
const publicAuthPath = /^\/api\/cloud\/auth\/(?:login|callback|commit)$/;
const nativeFetch = globalThis.fetch.bind(globalThis);

// 生成相关接口需先经中继改写（本地参考素材上传、结果写回本地文件夹）；中继模块依赖工作区文件，按需加载，
// 不能在本模块求值时导入，否则会早于下方 fetch 安装创建 axios 实例。
const relayPaths = new Set(["/api/ai/media/generate", "/api/ai/media/tasks/status", "/api/ai/media/tasks/cancel", "/api/ai/media/tasks/recover", "/api/ai/media/tasks/list", "/api/ai/generate"]);

// 同源 /api 请求统一经会话层：带预期身份头、身份错位时清空页面、会话失效时回到登录；其他地址原样转发。
const sessionFetch = Object.assign(async (input: Parameters<typeof fetch>[0], init?: RequestInit) => {
  const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url, location.origin);
  if (isWeb && url.origin === location.origin && relayPaths.has(url.pathname)) {
    const { relayFetch } = await import("./webRelay");
    if (input instanceof Request) {
      const method = (init?.method ?? input.method).toUpperCase();
      const body = init?.body !== undefined ? init.body : !["GET", "HEAD"].includes(method) ? await input.clone().text() : undefined;
      return relayFetch(url, { method: input.method, headers: input.headers, signal: init?.signal ?? input.signal, ...(body !== undefined ? { body } : {}), ...init }, sendSession);
    }
    return relayFetch(url, init, sendSession);
  }
  return sendSession(input, init);
}, { preconnect: nativeFetch.preconnect }) as typeof fetch;

async function sendSession(input: Parameters<typeof fetch>[0], init?: RequestInit) {
  const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url, location.origin);
  if (url.origin !== location.origin || !url.pathname.startsWith("/api/")) return nativeFetch(input, init);
  const current = epoch;
  const headers = new Headers(init?.headers ?? (input instanceof Request ? input.headers : undefined));
  if (expectedUserId) headers.set("x-coda-user", expectedUserId);
  const response = await nativeFetch(input, { credentials: "same-origin", cache: "no-store", ...init, headers });
  if (current !== epoch) throw new DOMException("账号已切换", "AbortError");
  if (response.headers.get("x-coda-identity") === "mismatch") { resetSession(); identityMismatch(); throw new DOMException("页面登录身份已变化", "AbortError"); }
  // 退出尚未结束时收到 401 不能提前开放登录，否则迟到的退出响应会清掉新站点 Cookie。
  if (response.status === 401 && !isTransitioning() && !publicAuthPath.test(url.pathname)) signedOut();
  return response;
}

// 页面、axios（改用 fetch 适配器）与节点插件都使用全局 fetch。axios.create 创建实例时会复制默认适配器，
// 所以在本模块求值时立即安装：打包后本模块与业务模块可能同在一个共享 chunk，入口里的调用会晚于模块级 axios.create。
if (isWeb || isCloudRelay) {
  globalThis.fetch = sessionFetch;
  axios.defaults.adapter = "fetch";
}

export const identity = createIdentityClient(sessionFetch, isCloudRelay ? "/api/desktop/account" : "/api/cloud/auth");

const loginNonceKey = "coda.cloud.loginNonce";

export function startLogin(tenantHint: TenantId, options?: { prompt?: "select_account" | "login" }) {
  const bytes = new Uint8Array(32);
  crypto.getRandomValues(bytes);
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  const nonce = btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
  try { sessionStorage.setItem(loginNonceKey, nonce); }
  catch { throw new Error("当前浏览器禁止会话存储，无法发起安全登录"); }
  const target = new URL("/api/cloud/auth/login", location.origin);
  target.searchParams.set("login_nonce", nonce);
  target.searchParams.set("tenant_hint", tenantHint);
  if (options?.prompt) target.searchParams.set("prompt", options.prompt);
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
  const response = await sessionFetch("/api/cloud/auth/commit", {
    method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ ticket, loginNonce }), signal: AbortSignal.timeout(30000),
  });
  const result = await response.json().catch(() => null);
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

// 启动时读取登录状态：回调票据在锁内提交，否则在锁内读取当前身份；未登录返回 null。
export async function bootSession(): Promise<IdentityUser | null> {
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
  resetSession();
  setExpectedUser(user);
  return user;
}

// 退出成功后整页回到登录；失败或结果不确定时由 runCookieChange 按真实 Cookie 重载。
export async function logout() {
  resetSession();
  const result = await runCookieChange(() => identity.logout());
  setExpectedUser(null);
  if (!result.upstreamSignedOut) saveFailureNotice("本站已退出，账号站点暂未确认退出");
  location.reload();
}

export function message(error: unknown) {
  if (error instanceof TypeError && /fetch|NetworkError|Load failed/i.test(error.message)) return "网络连接未完成，请检查网络";
  return error instanceof Error ? error.message : "操作未完成";
}
