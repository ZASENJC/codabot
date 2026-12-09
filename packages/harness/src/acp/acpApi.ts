import type {
  AcpAuthResponse,
  AcpListSessionsResponse,
  AcpPromptAttachment,
  AcpPromptResponse,
  AcpSessionDetail,
  AcpSetConfigResponse,
  AcpSettingsUpdateRequest,
  AcpStatusResponse,
  HarnessAccountQuota,
} from "@coda/contracts/harnessAcp";
import { useHost } from "../host";

// 外部 ACP 内核路由封装：路径相对 `/api/harness/acp`，请求头与信封由宿主 `acp` 桥处理。
const req = <T>(method: "GET" | "POST" | "PATCH" | "DELETE", path: string, body?: unknown, signal?: AbortSignal) =>
  useHost().acp.request<T>(method, path, body, signal);

export const fetchAcpStatus = (connect = true, signal?: AbortSignal) =>
  req<AcpStatusResponse>("GET", `/status?connect=${connect ? "1" : "0"}`, undefined, signal);

export const fetchAcpUsage = (force = false, signal?: AbortSignal) =>
  req<HarnessAccountQuota>("GET", `/usage${force ? "?force=1" : ""}`, undefined, signal);

export const updateAcpSettings = (patch: AcpSettingsUpdateRequest) =>
  req<AcpStatusResponse>("PATCH", "/settings", patch);

export const triggerAcpAuth = (methodId: string) =>
  req<AcpAuthResponse>("POST", "/auth", { methodId });

export const logoutAcp = () =>
  req<AcpStatusResponse>("POST", "/logout", {});

export const listAcpSessions = (directory: string, limit?: number, signal?: AbortSignal) =>
  req<AcpListSessionsResponse>(
    "POST",
    "/sessions/list",
    limit === undefined ? { directory } : { directory, limit },
    signal,
  );

export const createAcpSession = (directory: string) =>
  req<AcpSessionDetail>("POST", "/sessions/create", { directory });

export const openAcpSession = (directory: string, sessionId: string, mode: "load" | "resume" = "load") =>
  req<AcpSessionDetail>("POST", "/sessions/open", { directory, sessionId, mode });

export const closeAcpSession = (sessionId: string) =>
  req<{ ok: true }>("POST", "/sessions/close", { sessionId });

export const setAcpConfigOption = (sessionId: string, configId: string, value: string) =>
  req<AcpSetConfigResponse>("POST", `/sessions/${encodeURIComponent(sessionId)}/config`, { configId, value });

export const sendAcpPrompt = (sessionId: string, text: string, attachments: AcpPromptAttachment[] = []) =>
  req<AcpPromptResponse>("POST", `/sessions/${encodeURIComponent(sessionId)}/prompt`, { text, attachments });

export const cancelAcpTurn = (sessionId: string) =>
  req<{ ok: true }>("POST", `/sessions/${encodeURIComponent(sessionId)}/cancel`, {});

export const replyAcpPermission = (sessionId: string, requestId: string, optionId?: string, cancelled?: boolean) =>
  req<{ ok: true }>("POST", `/sessions/${encodeURIComponent(sessionId)}/permission`, { requestId, optionId, cancelled });

export const replyAcpElicit = (sessionId: string, requestId: string, action: "accept" | "decline" | "cancel", content?: unknown) =>
  req<{ ok: true }>("POST", `/sessions/${encodeURIComponent(sessionId)}/elicit`, { requestId, action, content });

export const forkAcpSession = (sessionId: string) =>
  req<AcpSessionDetail>("POST", `/sessions/${encodeURIComponent(sessionId)}/fork`, {});

export const streamAcpEvents = (onEvent: (event: unknown) => void, signal: AbortSignal) =>
  useHost().acp.stream("/events", onEvent, signal);
