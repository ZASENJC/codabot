import { sanitizeExt } from "./format.js";

const maxAttachmentBytes = 60 * 1024 * 1024;
const offlineStatuses = new Set([0, 502, 503, 504]);

export class ApiError extends Error {
  constructor(message, options = {}) {
    super(message);
    this.name = "ApiError";
    const status = typeof options.status === "number" ? options.status : 0;
    this.status = status;
    this.code = options.code ?? null;
    this.isOffline = Boolean(options.isOffline ?? offlineStatuses.has(status));
    this.isAuthError = Boolean(options.isAuthError ?? status === 401);
    this.isPayloadTooLarge = Boolean(options.isPayloadTooLarge ?? status === 413);
  }
}

function defaultErrorMessage(status) {
  if (status === 0) return "网络连接已中断，请检查网络后重试";
  if (status === 401) return "登录状态已失效，请重新登录";
  if (status === 403) return "当前无权执行此操作";
  if (status === 413) return "文件或内容超过大小限制";
  if (status === 502 || status === 503 || status === 504) {
    return "电脑暂时离线或不可达，请稍后重试";
  }
  return `请求失败（${status}）`;
}

function createUuid() {
  if (globalThis.crypto && typeof globalThis.crypto.randomUUID === "function") {
    return globalThis.crypto.randomUUID();
  }
  const bytes = new Uint8Array(16);
  if (globalThis.crypto && typeof globalThis.crypto.getRandomValues === "function") {
    globalThis.crypto.getRandomValues(bytes);
  } else {
    for (let i = 0; i < bytes.length; i += 1) {
      bytes[i] = Math.floor(Math.random() * 256);
    }
  }
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

async function readErrorPayload(res) {
  const contentType = (res.headers.get("content-type") || "").toLowerCase();
  if (contentType.includes("application/json")) {
    return await res.json().catch(() => null);
  }
  const text = await res.text().catch(() => "");
  if (!text) return null;
  try {
    return JSON.parse(text);
  } catch {
    return { message: text.slice(0, 200) };
  }
}

async function fetchWithEnvelope(path, options = {}) {
  const headers = {
    "x-coda-workspace": "1",
    Accept: "application/json",
    ...(options.headers || {}),
  };
  let body = options.body;
  if (options.json !== undefined) {
    headers["Content-Type"] = "application/json";
    body = JSON.stringify(options.json);
  }

  let res;
  try {
    res = await fetch(path, {
      method: options.method || "GET",
      credentials: "same-origin",
      headers,
      body,
      signal: options.signal,
    });
  } catch (err) {
    if (err && err.name === "AbortError") throw err;
    throw new ApiError(defaultErrorMessage(0), { status: 0, code: "NETWORK_ERROR", isOffline: true });
  }

  if (!res.ok) {
    const payload = await readErrorPayload(res);
    const message = (payload && typeof payload.message === "string" && payload.message)
      || defaultErrorMessage(res.status);
    const code = payload && payload.code !== undefined ? payload.code : res.status;
    throw new ApiError(message, { status: res.status, code });
  }

  const payload = await res.json().catch(() => {
    throw new ApiError("响应解析失败", { status: res.status, code: "INVALID_JSON" });
  });
  if (payload && typeof payload === "object" && "code" in payload && payload.code !== 200) {
    const message = (typeof payload.message === "string" && payload.message)
      || defaultErrorMessage(res.status);
    throw new ApiError(message, { status: res.status, code: payload.code });
  }
  const data = payload && typeof payload === "object" && "data" in payload ? payload.data : payload;
  return { data, res };
}

export async function apiRequest(path, options = {}) {
  const { data } = await fetchWithEnvelope(path, options);
  return data;
}

export function getRuntime() {
  return apiRequest("/api/mobile/runtime", { method: "GET" });
}

export function getAccountStatus() {
  return apiRequest("/api/desktop/account/status", { method: "GET" });
}

export function startAccountLogin(tenantHint) {
  const body = tenantHint ? { siteId: tenantHint } : {};
  return apiRequest("/api/desktop/account/start", { method: "POST", json: body });
}

export function pollAccountLogin(flowId) {
  const options = { method: "POST" };
  if (flowId) options.json = { flowId };
  return apiRequest("/api/desktop/account/poll", options);
}

export function cancelAccountLogin(flowId) {
  const options = { method: "POST" };
  if (flowId) options.json = { flowId };
  return apiRequest("/api/desktop/account/cancel", options);
}

export function logoutAccount() {
  return apiRequest("/api/desktop/account/logout", { method: "POST" });
}

export function getConnection() {
  return apiRequest("/api/connection/connection", { method: "GET" });
}

export function listDevices() {
  return apiRequest("/api/connection/devices", { method: "GET" });
}

export function connectDevice(deviceId) {
  return apiRequest("/api/connection/connect", { method: "POST", json: { deviceId } });
}

export function disconnectDevice() {
  return apiRequest("/api/connection/disconnect", { method: "POST" });
}

export function getBotState() {
  return apiRequest("/api/bot/state", { method: "GET" });
}

export function listBots() {
  return apiRequest("/api/bot/list", { method: "GET" });
}

export function createBot(payload) {
  return apiRequest("/api/bot/create", { method: "POST", json: payload });
}

export function saveBotModel(payload) {
  return apiRequest("/api/bot/model/save", { method: "POST", json: payload });
}

export function getAgentSession(directory, sessionFile) {
  const params = new URLSearchParams({ directory, sessionFile });
  return apiRequest(`/api/agent/get?${params.toString()}`, { method: "GET" });
}

export function answerAgentQuestion(payload) {
  return apiRequest("/api/agent/answer", { method: "POST", json: payload });
}

export function renameAgentSession(payload) {
  return apiRequest("/api/agent/rename", { method: "PATCH", json: payload });
}

export function deleteAgentMessage(payload) {
  return apiRequest("/api/agent/message", { method: "DELETE", json: payload });
}

export function ensureChatAssetsDir(directory) {
  return apiRequest("/api/workspaces/files/mkdir", {
    method: "POST",
    json: { directory, path: "assets/chat", recursive: true },
  });
}

export async function uploadChatAttachment(directory, file) {
  if (!file || typeof file.size !== "number") {
    throw new ApiError("附件文件无效", { status: 400, code: "INVALID_FILE" });
  }
  if (file.size > maxAttachmentBytes) {
    throw new ApiError("单个附件不能超过 60 MB", {
      status: 413,
      code: "PAYLOAD_TOO_LARGE",
      isPayloadTooLarge: true,
    });
  }
  await ensureChatAssetsDir(directory);
  const ext = sanitizeExt(file.name, file.type);
  const fileId = createUuid();
  const relPath = `assets/chat/${fileId}.${ext}`;
  const params = new URLSearchParams({
    directory,
    path: relPath,
    exclusive: "true",
  });
  await apiRequest(`/api/workspaces/files/write?${params.toString()}`, {
    method: "PUT",
    headers: { "Content-Type": "application/octet-stream" },
    body: file,
  });
  return {
    name: file.name || `${fileId}.${ext}`,
    path: relPath,
    mimeType: file.type || "application/octet-stream",
  };
}

function assertSafeWorkspaceRelPath(relPath) {
  if (typeof relPath !== "string") {
    throw new ApiError("文件路径无效", { status: 400, code: "INVALID_PATH" });
  }
  const normalized = relPath.trim().replaceAll("\\", "/");
  if (!normalized || normalized.includes("\0") || normalized.startsWith("/") || /^[a-zA-Z]:/.test(normalized)) {
    throw new ApiError("不允许访问工作区外路径", { status: 400, code: "INVALID_PATH" });
  }
  const parts = normalized.split("/");
  if (parts.some((seg) => seg === "" || seg === "." || seg === "..")) {
    throw new ApiError("文件路径包含非法片段", { status: 400, code: "INVALID_PATH" });
  }
  return normalized;
}

export async function readWorkspaceBlob(directory, relPath, options = {}) {
  const safePath = assertSafeWorkspaceRelPath(relPath);
  const params = new URLSearchParams({ directory, path: safePath });
  const fetchInit = {
    method: "GET",
    credentials: "same-origin",
    headers: { "x-coda-workspace": "1" },
  };
  if (options && options.signal) {
    fetchInit.signal = options.signal;
  }
  let res;
  try {
    res = await fetch(`/api/workspaces/files/read?${params.toString()}`, fetchInit);
  } catch (err) {
    if (err && err.name === "AbortError") throw err;
    throw new ApiError(defaultErrorMessage(0), { status: 0, code: "NETWORK_ERROR", isOffline: true });
  }
  if (!res.ok) {
    const payload = await readErrorPayload(res);
    const message = (payload && typeof payload.message === "string" && payload.message)
      || defaultErrorMessage(res.status);
    const code = payload && payload.code !== undefined ? payload.code : res.status;
    throw new ApiError(message, { status: res.status, code });
  }
  return await res.blob();
}

export function readWorkspaceTextSnapshot(directory, relPath, maxBytes = 262144) {
  const safePath = assertSafeWorkspaceRelPath(relPath);
  const params = new URLSearchParams({
    directory,
    path: safePath,
    snapshot: "true",
    maxBytes: String(maxBytes),
  });
  return apiRequest(`/api/workspaces/files/read?${params.toString()}`, { method: "GET" });
}

export function listMediaTasks(directory, options = {}) {
  const limit = Number.isInteger(options.limit) && options.limit >= 1 && options.limit <= 100
    ? options.limit
    : 20;
  const offset = Number.isInteger(options.offset) && options.offset >= 0
    ? options.offset
    : 0;
  const params = new URLSearchParams({
    directory,
    limit: String(limit),
    offset: String(offset),
  });
  return apiRequest(`/api/ai/media/tasks/list?${params.toString()}`, {
    method: "GET",
    signal: options.signal,
  });
}

export function getMediaTaskStatus(directory, taskIds, options = {}) {
  const payload = { directory, taskIds };
  if (options.kind === "music") {
    payload.kind = "music";
  }
  return apiRequest("/api/ai/media/tasks/status", {
    method: "POST",
    json: payload,
    signal: options.signal,
  });
}

export function cancelMediaTasks(directory, taskIds, options = {}) {
  return apiRequest("/api/ai/media/tasks/cancel", {
    method: "POST",
    json: { directory, taskIds },
    signal: options.signal,
  });
}

export function recoverMediaTask(directory, taskId, options = {}) {
  return apiRequest("/api/ai/media/tasks/recover", {
    method: "POST",
    json: { directory, taskId },
    signal: options.signal,
  });
}

export async function listAiModels() {
  const { data, res } = await fetchWithEnvelope("/api/ai/models", { method: "GET" });
  const gatewayUnavailable = (res.headers.get("x-coda-gateway-models") || "").toLowerCase() === "unavailable";
  return {
    models: Array.isArray(data) ? data : [],
    gatewayUnavailable,
  };
}

export function getSettings() {
  return apiRequest("/api/settings/get", { method: "GET" });
}

export function saveSettings(settings) {
  return apiRequest("/api/settings/save", { method: "PUT", json: { settings } });
}
