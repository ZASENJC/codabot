import type {
  AcpAuthResponse,
  AcpListSessionsResponse,
  AcpPromptAttachment,
  AcpPromptResponse,
  AcpSessionDetail,
  AcpSetConfigResponse,
  AcpSettingsUpdateRequest,
  AcpStatusResponse,
  AcpVendor,
  CodexAction,
  CodexActionResult,
  HarnessAccountQuota,
} from "@coda/contracts/harnessAcp";
import { useHost } from "../host";

// 外部 ACP 内核路由封装：路径相对 `/api/harness/acp`，请求头与信封由宿主 `acp` 桥处理。
// 每个供应商（`agy` / `dsh` / `codex`）一套：所有请求（含事件流）都带查询参数 `vendor`，由后端选对应的中枢；路径已有查询参数时用 `&` 接上。
export function createAcpApi(vendor: AcpVendor) {
  const withVendor = (path: string) => `${path}${path.includes("?") ? "&" : "?"}vendor=${vendor}`;
  const req = <T>(method: "GET" | "POST" | "PATCH" | "DELETE", path: string, body?: unknown, signal?: AbortSignal) =>
    useHost().acp.request<T>(method, withVendor(path), body, signal);
  const sessionPath = (sessionId: string, action: string) => `/sessions/${encodeURIComponent(sessionId)}/${action}`;

  return {
    fetchAcpStatus: (connect = true, signal?: AbortSignal) =>
      req<AcpStatusResponse>("GET", `/status?connect=${connect ? "1" : "0"}`, undefined, signal),

    fetchAcpUsage: (force = false, signal?: AbortSignal) =>
      req<HarnessAccountQuota>("GET", `/usage${force ? "?force=1" : ""}`, undefined, signal),

    updateAcpSettings: (patch: AcpSettingsUpdateRequest) =>
      req<AcpStatusResponse>("PATCH", "/settings", patch),

    triggerAcpAuth: (methodId: string) =>
      req<AcpAuthResponse>("POST", "/auth", { methodId }),

    logoutAcp: () =>
      req<AcpStatusResponse>("POST", "/logout", {}),

    listAcpSessions: (directory: string, limit?: number, signal?: AbortSignal) =>
      req<AcpListSessionsResponse>(
        "POST",
        "/sessions/list",
        limit === undefined ? { directory } : { directory, limit },
        signal,
      ),

    createAcpSession: (directory: string) =>
      req<AcpSessionDetail>("POST", "/sessions/create", { directory }),

    openAcpSession: (directory: string, sessionId: string, mode: "load" | "resume" = "load") =>
      req<AcpSessionDetail>("POST", "/sessions/open", { directory, sessionId, mode }),

    closeAcpSession: (sessionId: string) =>
      req<{ ok: true }>("POST", "/sessions/close", { sessionId }),

    setAcpConfigOption: (sessionId: string, configId: string, value: string) =>
      req<AcpSetConfigResponse>("POST", sessionPath(sessionId, "config"), { configId, value }),

    // 让后端重算该会话的模型目录（`dsh` / `codex` 的 Coda 模型随登录与供应商变化）；结果经 `acp.session.updated` 推回，不支持时返回 404。
    refreshAcpModels: (sessionId: string) =>
      req<{ ok: true }>("POST", sessionPath(sessionId, "models/refresh"), {}),

    sendAcpPrompt: (sessionId: string, text: string, attachments: AcpPromptAttachment[], promptId: string) =>
      req<AcpPromptResponse>("POST", sessionPath(sessionId, "prompt"), { text, attachments, promptId }),

    cancelAcpTurn: (sessionId: string) =>
      req<{ ok: true }>("POST", sessionPath(sessionId, "cancel"), {}),

    replyAcpPermission: (sessionId: string, requestId: string, optionId?: string, cancelled?: boolean) =>
      req<{ ok: true }>("POST", sessionPath(sessionId, "permission"), { requestId, optionId, cancelled }),

    replyAcpElicit: (sessionId: string, requestId: string, action: "accept" | "decline" | "cancel", content?: unknown) =>
      req<{ ok: true }>("POST", sessionPath(sessionId, "elicit"), { requestId, action, content }),

    codexAction: (sessionId: string, body: CodexAction, signal?: AbortSignal) =>
      req<CodexActionResult>("POST", sessionPath(sessionId, "codex"), body, signal),

    forkAcpSession: (sessionId: string) =>
      req<AcpSessionDetail>("POST", sessionPath(sessionId, "fork"), {}),

    streamAcpEvents: (onEvent: (event: unknown) => void, signal: AbortSignal) =>
      useHost().acp.stream(withVendor("/events"), onEvent, signal),
  };
}

export type AcpApi = ReturnType<typeof createAcpApi>;
