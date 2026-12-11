import { isDesktop, isRemoteConnection } from "@/lib/platform";

export type RoutePolicy = "auto" | "directOnly" | "relayOnly";
export type MediaPath = "lan" | "direct" | "selfHostedRelay" | "officialRelay";
export type RelaySource = "selfHosted" | "official";
export type SessionMode = "viewOnly" | "control";

export type SelfHostedServerView = {
  configured: boolean;
  host?: string;
  port?: number;
  tlsHost?: string | null;
  tlsPort?: number | null;
  tcpEnabled?: boolean;
  urls?: string[];
  hasSecret?: boolean;
  updatedAt?: number;
};

export type RelayIceResponse = {
  iceServers: IceServerConfig[];
  expiresAt: number;
  relaySource: RelaySource;
};

export type SaveTurnPayload = {
  clear?: boolean;
  connectionString?: string;
  host?: string;
  port?: number;
  tlsHost?: string;
  tlsPort?: number;
  tcpEnabled?: boolean;
  secret?: string;
};

export type TestTurnPayload = {
  connectionString?: string;
  host?: string;
  port?: number;
  tlsHost?: string;
  tlsPort?: number;
  tcpEnabled?: boolean;
  secret?: string;
};

export type TurnTestResponse = {
  ok: boolean;
  udpUrl?: string;
  tcpUrl?: string;
  tlsUrl?: string;
  username: string;
  credential: string;
  ttlSecs: number;
};

export type DisplayInfo = {
  id: string;
  name: string;
  width: number;
  height: number;
  scale: number;
  primary: boolean;
};

export type HostCapabilities = {
  codecs: string[];
  hardwareEncode: boolean;
  controlSupported?: boolean;
  platform?: string;
  windowCapture: boolean;
  audio: boolean;
  displays: DisplayInfo[];
};

export type IceServerConfig = {
  urls: string[];
  username?: string;
  credential?: string;
};

export type RemoteDesktopStatus = {
  enabled: boolean;
  supported: boolean;
  hostDeviceId?: string;
  hostFingerprint: string | null;
  capabilities: HostCapabilities;
  routePolicy: RoutePolicy;
  iceServers: IceServerConfig[];
  publicStunEnabled: boolean;
  selfHostedConfigured?: boolean;
  activeSession: boolean;
  platformNote: string | null;
};

export type CreateSessionPayload = {
  videoCodecs?: string[];
  offerSdp: string;
  mode: SessionMode;
  viewport: { width: number; height: number; dpr: number };
  displayId?: string | null;
  viewerName: string;
  requireHostConfirm?: boolean;
};

export type CreateSessionResult = {
  sessionId: string;
  state: "pending" | "approved";
  mode: SessionMode;
  trusted?: boolean;
  pinRequired?: boolean;
  willReplaceActive?: boolean;
  hostDeviceId?: string;
  hostFingerprint: string;
  viewerFingerprint: string;
  shortCode: string;
  expiresAt: number;
};

export type CreateSessionResponse = CreateSessionResult;

export type SessionIceCandidate = {
  candidate: string;
  sdpMid?: string | null;
  sdpMLineIndex?: number | null;
};

export type SessionStreamEvent =
  | { type: "heartbeat" }
  | { type: "state"; state: "pending" | "approved" | "connecting" | "connected" | "closed" }
  | { type: "confirmed"; trusted: boolean; mode?: SessionMode }
  | { type: "rejected"; reason: string }
  | { type: "answer"; sdp: string; hostFingerprint: string }
  | { type: "candidate"; candidate: string; sdpMid?: string | null; sdpMLineIndex?: number | null }
  | { type: "error"; code: string; message: string }
  | { type: "closed"; reason: string };

export type TrustedDevice = {
  id: string;
  accountKey: string;
  fingerprint: string;
  selfReportedName: string;
  createdAt: number;
  expiresAt: number;
  lastUsedAt: number | null;
};

export type AuditEntry = {
  id: string;
  accountKey: string;
  viewerFingerprint: string;
  selfReportedDeviceName: string;
  startedAt: number;
  endedAt: number | null;
  durationMs: number | null;
  mediaPath: MediaPath | null;
  relayBytes?: number | null;
  mode: SessionMode;
  outcome: string;
};

export type PendingConfirmation = {
  sessionId: string;
  accountKey: string;
  viewerFingerprint: string;
  hostFingerprint?: string;
  selfReportedName: string;
  mode?: SessionMode;
  shortCode: string;
  expiresAt: number;
  willReplaceActive: boolean;
};

export type ActiveSessionSummary = {
  sessionId: string;
  accountKey: string;
  viewerFingerprint: string;
  selfReportedName: string;
  mode: SessionMode;
  controlAllowed?: boolean;
  hostPausedControl?: boolean;
  trusted?: boolean;
  mediaPath: MediaPath | null;
  relayBytes?: number | null;
  startedAt: number;
  connected: boolean;
};

export type UnattendedPinStatus = {
  configured: boolean;
  locked: boolean;
  hardLocked: boolean;
  lockedUntil?: number | null;
  consecutiveFailures: number;
  cumulativeFailures: number;
  remainingUntilSoftLock: number;
  remainingUntilHardLock: number;
  updatedAt?: number | null;
};

export type SavePinPayload = {
  pin?: string;
  clear?: boolean;
  unlock?: boolean;
};

export type RemoteDesktopSettingsView = {
  virtualDisplayAvailable?: boolean;
  allowVirtualDisplay?: boolean;
  enabled: boolean;
  publicStunEnabled: boolean;
  routePolicy: RoutePolicy;
  trustDays: number;
  fixedUdpPort?: number | null;
  selfHostedServer?: SelfHostedServerView;
  unattendedPin?: UnattendedPinStatus;
  supported: boolean;
  hostFingerprint: string | null;
  hostIdentityError?: string | null;
  missingPermission?: "screenRecording" | "accessibility" | null;
  capabilities: HostCapabilities;
  trustedDevices: TrustedDevice[];
  audit: AuditEntry[];
  pending: PendingConfirmation | null;
  activeSession: ActiveSessionSummary | null;
  platformNote: string | null;
};

export type HostSettingsView = RemoteDesktopSettingsView;

export interface ConfirmSessionResponse {
  ok: boolean;
  sessionId: string;
  allowed: boolean;
  trusted: boolean;
  warning?: string;
}

export type RemoteDesktopSettingsPatch = {
  allowVirtualDisplay?: boolean;
  enabled?: boolean;
  publicStunEnabled?: boolean;
  routePolicy?: RoutePolicy;
  trustDays?: number;
  fixedUdpPort?: number | null;
  clearFixedUdpPort?: boolean;
};

export type HostSettingsEvent =
  | { type: "heartbeat" }
  | { type: "snapshot"; pending: PendingConfirmation | null; activeSession: ActiveSessionSummary | null; enabled: boolean }
  | { type: "pending"; pending: PendingConfirmation }
  | { type: "pendingCleared"; sessionId?: string }
  | { type: "sessionUpdated"; activeSession: ActiveSessionSummary }
  | { type: "sessionClosed"; sessionId?: string; reason?: string }
  | { type: "warning"; code?: string; sessionId?: string; message?: string };

export type VideoFeedback = {
  packets: number;
  lost: number;
  decoded?: number;
  dropped?: number;
  decodeMs?: number;
  rttMs?: number;
};

export type StreamInfo = {
  streamId: number;
  displayId: string | null;
  displays: DisplayInfo[];
  virtualDisplay: boolean;
  codec: string;
  gpuInput: boolean;
  encoder: string;
  hardware: boolean;
  backend: string;
  rtpTimestamp?: number | null;
};

export type VideoPolicy = {
  gpuInput?: boolean;
  targetBps: number;
  fpsLimit: number;
  bitrateApplied: boolean;
  reason: "normal" | "network" | "encoder" | "decoder" | "recovering" | "relay";
};

export type ControlOutgoingMessage =
  | { type: "ready"; viewerVersion: string; supportsAbsCaptureTime: boolean; frameAck: boolean }
  | { type: "viewport"; width: number; height: number; dpr: number; original?: boolean }
  | { type: "listDisplays" }
  | { type: "selectDisplay"; displayId: string }
  | { type: "preferH264" }
  | { type: "pinProof"; proof: string }
  | { type: "setMode"; mode: SessionMode }
  | { type: "requestKeyframe" }
  | { type: "clientStats"; relayBytes?: number; video?: VideoFeedback }
  | { type: "ping"; ts: number }
  | { type: "disconnect"; reason: string };

export type ControlIncomingMessage =
  | { type: "pinChallenge"; challenge: string; saltHex: string; iterations: number }
  | {
      type: "pinResult";
      ok: boolean;
      mode: SessionMode;
      controlAllowed: boolean;
      message?: string;
      nextChallenge?: string;
      retryAfterSecs?: number;
      remainingAttempts?: number;
    }
  | {
      type: "ready";
      video?: StreamInfo;
      feedbackVersion?: number;
      pointerSequence?: boolean;
      mode: SessionMode;
      controlAllowed?: boolean;
      hostPausedControl?: boolean;
      mediaPath: MediaPath;
      hostFingerprint: string;
      encoder: string;
      hardwareEncode: boolean;
      captureBackend: string;
      absCaptureTime: boolean;
      width: number;
      height: number;
    }
  | { type: "displayChanged"; width: number; height: number; video?: StreamInfo }
  | { type: "displays"; displays: DisplayInfo[] }
  | { type: "displayRejected"; message: string }
  | { type: "mediaPathChanged"; mediaPath: MediaPath }
  | { type: "iceServersRefresh"; iceServers: IceServerConfig[] }
  | { type: "modeChanged"; mode: SessionMode; hostPausedControl?: boolean; byHost?: boolean }
  | { type: "stats"; fps: number; encodeMs: number; bitrateBps: number; framesSent: number; policy?: VideoPolicy }
  | { type: "pong"; ts: number }
  | { type: "error"; code: string; message: string }
  | { type: "disconnect"; reason: string };

export type MouseButtonName = "left" | "right" | "middle" | "back" | "forward";

export type InputOutgoingMessage =
  | { type: "framePresented"; streamId: number }
  | { type: "key"; code: string; pressed: boolean }
  | { type: "mouseButton"; button: MouseButtonName; pressed: boolean; x: number; y: number }
  | { type: "wheel"; deltaX: number; deltaY: number; x: number; y: number }
  | { type: "text"; text: string }
  | { type: "releaseAll" };

export type PointerOutgoingMessage = { type: "move"; x: number; y: number };

export type CursorIncomingMessage =
  | { type: "shape"; id: string; width: number; height: number; hotX: number; hotY: number; png: string }
  | { type: "state"; visible: boolean; x: number; y: number; shapeId: string | null };

type ApiEnvelope<T> = {
  code: number;
  data?: T;
  message?: string;
};

export class RemoteDesktopApiError extends Error {
  status?: number;
  code?: number;
  errorCode?: string;

  constructor(message: string, status?: number, code?: number, errorCode?: string) {
    super(message);
    this.name = "RemoteDesktopApiError";
    this.status = status;
    this.code = code;
    this.errorCode = errorCode;
  }
}

// 后端每 20 秒发送心跳字节；45 秒未收到任何字节判定断流并自动重开事件流。
const streamIdleTimeoutMs = 45_000;
const healthyStreamResetMs = 10_000;
const baseReconnectDelayMs = 800;
const maxReconnectDelayMs = 5_000;
const defaultMaxStreamRetries = 6;
const defaultMaxConsecutiveIdleTimeouts = 3;

function viewerHeaders(withJson = false): Record<string, string> {
  const headers: Record<string, string> = { "x-coda-workspace": "1" };
  if (isDesktop && !isRemoteConnection) headers["x-coda-desktop"] = "1";
  if (withJson) headers["Content-Type"] = "application/json";
  return headers;
}

function hostHeaders(withJson = false): Record<string, string> {
  const headers: Record<string, string> = {
    "x-coda-desktop": "1",
    "x-coda-workspace": "1",
  };
  if (withJson) headers["Content-Type"] = "application/json";
  return headers;
}

async function requestJson<T>(url: string, init: RequestInit): Promise<T> {
  const response = await fetch(url, { cache: "no-store", ...init });
  const text = await response.text().catch(() => "");
  let body: ApiEnvelope<T> | null = null;
  if (text) {
    try {
      body = JSON.parse(text) as ApiEnvelope<T>;
    } catch {
      body = null;
    }
  }
  const errData = body?.data as { code?: unknown } | undefined;
  const errorCode = typeof errData?.code === "string" ? errData.code : undefined;
  if (!response.ok) {
    throw new RemoteDesktopApiError(
      body?.message || `请求失败（HTTP ${response.status}）`,
      response.status,
      body?.code,
      errorCode,
    );
  }
  if (body && typeof body.code === "number" && body.code !== 200) {
    throw new RemoteDesktopApiError(body.message || `请求失败（${body.code}）`, response.status, body.code, errorCode);
  }
  return (body && "data" in body ? body.data : body) as T;
}

function waitDelay(ms: number, signal: AbortSignal): Promise<void> {
  if (signal.aborted) return Promise.resolve();
  return new Promise(resolve => {
    const timer = setTimeout(() => {
      signal.removeEventListener("abort", onAbort);
      resolve();
    }, ms);
    const onAbort = () => {
      clearTimeout(timer);
      resolve();
    };
    signal.addEventListener("abort", onAbort, { once: true });
  });
}

function isPermanentStreamStatus(status: number): boolean {
  return status === 400 || status === 401 || status === 403 || status === 404 || status === 410;
}

function isBusinessStreamEvent(event: unknown): boolean {
  if (!event || typeof event !== "object") return true;
  return (event as { type?: unknown }).type !== "heartbeat";
}

async function consumeNdjsonStream<T>(
  url: string,
  headers: Record<string, string>,
  signal: AbortSignal,
  options: {
    onEvent: (event: T) => void;
    onConnected?: () => void;
    onTransientError?: (error: unknown, attempt: number) => void;
    onStreamError?: (error: unknown) => void;
    shouldStopAfterEvent?: (event: T) => boolean;
    maxRetries?: number;
    idleTimeoutMs?: number;
    maxConsecutiveIdleTimeouts?: number;
  },
): Promise<void> {
  const maxRetries = options.maxRetries ?? defaultMaxStreamRetries;
  const idleTimeoutMs = options.idleTimeoutMs ?? streamIdleTimeoutMs;
  const maxConsecutiveIdleTimeouts = options.maxConsecutiveIdleTimeouts;
  let attempt = 0;
  let consecutiveIdleTimeouts = 0;
  while (!signal.aborted) {
    const attemptController = new AbortController();
    let idleTimedOut = false;
    let stopLoop = false;
    let receivedData = false;
    let receivedValidEvent = false;
    let connectedAt = 0;
    let healthyConnection = false;
    let idleTimer: ReturnType<typeof setTimeout> | undefined;

    const resetIdleTimer = () => {
      if (idleTimer !== undefined) clearTimeout(idleTimer);
      if (idleTimeoutMs <= 0) return;
      idleTimer = setTimeout(() => {
        idleTimedOut = true;
        attemptController.abort();
      }, idleTimeoutMs);
    };

    const clearIdleTimer = () => {
      if (idleTimer !== undefined) {
        clearTimeout(idleTimer);
        idleTimer = undefined;
      }
    };

    const markHealthyIfElapsed = () => {
      if (connectedAt > 0 && Date.now() - connectedAt >= healthyStreamResetMs) {
        healthyConnection = true;
        attempt = 0;
        consecutiveIdleTimeouts = 0;
      }
    };

    const handleParsedEvent = (parsed: T) => {
      receivedValidEvent = true;
      // 仅当收到非 heartbeat 业务事件，或单次连接已持续健康运行 >= 10 秒时才重置重连退避。
      if (isBusinessStreamEvent(parsed)) {
        attempt = 0;
      }
      markHealthyIfElapsed();
      options.onEvent(parsed);
      if (options.shouldStopAfterEvent?.(parsed)) {
        stopLoop = true;
      }
    };

    const onOuterAbort = () => {
      clearIdleTimer();
      attemptController.abort();
    };
    signal.addEventListener("abort", onOuterAbort, { once: true });

    try {
      resetIdleTimer();
      const response = await fetch(url, {
        method: "GET",
        headers: { ...headers, Accept: "application/x-ndjson, application/json" },
        cache: "no-store",
        signal: attemptController.signal,
      });

      if (!response.ok) {
        let message = `事件流连接失败（HTTP ${response.status}）`;
        try {
          const errBody = await response.json() as { message?: string };
          if (errBody?.message) message = errBody.message;
        } catch {
          // 忽略非 JSON 错误体
        }
        const error = new RemoteDesktopApiError(message, response.status);
        if (isPermanentStreamStatus(response.status)) {
          options.onStreamError?.(error);
          return;
        }
        throw error;
      }

      if (!response.body) {
        options.onStreamError?.(new RemoteDesktopApiError("浏览器不支持流式读取事件响应"));
        return;
      }

      connectedAt = Date.now();
      options.onConnected?.();

      const reader = response.body.getReader();
      const decoder = new TextDecoder("utf-8");
      let buffer = "";

      try {
        while (!signal.aborted) {
          const { value, done } = await reader.read();
          if (value && value.byteLength > 0) {
            receivedData = true;
            resetIdleTimer();
            buffer += decoder.decode(value, { stream: true });
            let newlineIndex = buffer.indexOf("\n");
            while (newlineIndex !== -1) {
              const line = buffer.slice(0, newlineIndex).trim();
              buffer = buffer.slice(newlineIndex + 1);
              if (line) {
                try {
                  const parsed = JSON.parse(line) as T;
                  handleParsedEvent(parsed);
                  if (stopLoop) break;
                } catch {
                  // 忽略格式损坏的单行，等待后续事件
                }
              }
              newlineIndex = buffer.indexOf("\n");
            }
            if (stopLoop) break;
          }
          if (done) {
            const tail = (buffer + decoder.decode()).trim();
            if (tail) {
              receivedData = true;
              try {
                const parsed = JSON.parse(tail) as T;
                handleParsedEvent(parsed);
              } catch {
                // 忽略残缺尾行
              }
            }
            break;
          }
        }
      } finally {
        await reader.cancel().catch(() => {});
      }

      if (stopLoop || signal.aborted) return;
      if (receivedValidEvent) markHealthyIfElapsed();
      // 非正常结束（例如代理提前 EOF）：按瞬时波动指数退避重连，超出上限再报告永久失败。
      const eofError = new RemoteDesktopApiError("事件流连接提前结束");
      attempt += 1;
      if (attempt > maxRetries) {
        options.onStreamError?.(eofError);
        return;
      }
      options.onTransientError?.(eofError, attempt);
      const delay = Math.min(baseReconnectDelayMs * Math.pow(1.6, attempt - 1), maxReconnectDelayMs);
      await waitDelay(delay, signal);
    } catch (error) {
      if (signal.aborted) return;
      if (idleTimedOut) {
        consecutiveIdleTimeouts += 1;
        const timeoutError = new RemoteDesktopApiError(
          receivedData ? "事件流心跳超时" : "事件流长时间未收到响应",
        );
        // 限制会话事件流连续空闲超时重连上限，避免后台静默无限重连。
        if (
          maxConsecutiveIdleTimeouts !== undefined &&
          consecutiveIdleTimeouts >= maxConsecutiveIdleTimeouts
        ) {
          options.onStreamError?.(timeoutError);
          return;
        }
        if (!healthyConnection) {
          attempt += 1;
          if (attempt > maxRetries) {
            options.onStreamError?.(timeoutError);
            return;
          }
        }
        options.onTransientError?.(timeoutError, Math.max(attempt, consecutiveIdleTimeouts));
        if (attempt > 0) {
          const delay = Math.min(baseReconnectDelayMs * Math.pow(1.6, attempt - 1), maxReconnectDelayMs);
          await waitDelay(delay, signal);
        }
        continue;
      }
      if (receivedValidEvent) markHealthyIfElapsed();
      attempt += 1;
      if (attempt > maxRetries) {
        options.onStreamError?.(error);
        return;
      }
      options.onTransientError?.(error, attempt);
      const delay = Math.min(baseReconnectDelayMs * Math.pow(1.8, attempt - 1), maxReconnectDelayMs);
      await waitDelay(delay, signal);
    } finally {
      clearIdleTimer();
      signal.removeEventListener("abort", onOuterAbort);
    }
  }
}

// ---------------------------------------------------------------------------
// 查看端接口
// ---------------------------------------------------------------------------

export function fetchRemoteDesktopStatus(signal?: AbortSignal): Promise<RemoteDesktopStatus> {
  return requestJson<RemoteDesktopStatus>("/api/remoteDesktop/status", {
    method: "GET",
    headers: viewerHeaders(false),
    signal,
  });
}

export function createRemoteDesktopSession(
  payload: CreateSessionPayload,
  signal?: AbortSignal,
): Promise<CreateSessionResult> {
  return requestJson<CreateSessionResult>("/api/remoteDesktop/sessions", {
    method: "POST",
    headers: viewerHeaders(true),
    body: JSON.stringify(payload),
    signal,
  });
}

export async function postSessionCandidates(
  sessionId: string,
  candidates: SessionIceCandidate[],
  signal?: AbortSignal,
): Promise<void> {
  if (!candidates.length) return;
  await requestJson<unknown>(`/api/remoteDesktop/sessions/${encodeURIComponent(sessionId)}/candidates`, {
    method: "POST",
    headers: viewerHeaders(true),
    body: JSON.stringify({ candidates }),
    signal,
  });
}

export async function postSessionOffer(
  sessionId: string,
  offerSdp: string,
  signal?: AbortSignal,
): Promise<void> {
  await requestJson<unknown>(`/api/remoteDesktop/sessions/${encodeURIComponent(sessionId)}/offer`, {
    method: "POST",
    headers: viewerHeaders(true),
    body: JSON.stringify({ offerSdp }),
    signal,
  });
}

export function acquireRemoteDesktopSessionRelay(
  sessionId: string,
  signal?: AbortSignal,
): Promise<RelayIceResponse> {
  return requestJson<RelayIceResponse>(
    `/api/remoteDesktop/sessions/${encodeURIComponent(sessionId)}/relay`,
    {
      method: "POST",
      headers: viewerHeaders(true),
      body: JSON.stringify({}),
      signal,
    },
  );
}

export async function deleteRemoteDesktopSession(sessionId: string): Promise<void> {
  await requestJson<unknown>(`/api/remoteDesktop/sessions/${encodeURIComponent(sessionId)}`, {
    method: "DELETE",
    headers: viewerHeaders(false),
  });
}

export function subscribeSessionEvents(
  sessionId: string,
  handlers: {
    onEvent: (event: SessionStreamEvent) => void;
    onConnected?: () => void;
    onTransientError?: (error: unknown, attempt: number) => void;
    onStreamError?: (error: unknown) => void;
    maxRetries?: number;
  },
  signal: AbortSignal,
): Promise<void> {
  return consumeNdjsonStream<SessionStreamEvent>(
    `/api/remoteDesktop/sessions/${encodeURIComponent(sessionId)}/events`,
    viewerHeaders(false),
    signal,
    {
      onEvent: handlers.onEvent,
      onConnected: handlers.onConnected,
      onTransientError: handlers.onTransientError,
      onStreamError: handlers.onStreamError,
      maxRetries: handlers.maxRetries,
      idleTimeoutMs: streamIdleTimeoutMs,
      maxConsecutiveIdleTimeouts: defaultMaxConsecutiveIdleTimeouts,
      shouldStopAfterEvent: event => event.type === "closed" || event.type === "rejected",
    },
  );
}

// ---------------------------------------------------------------------------
// 宿主机本机管理接口
// ---------------------------------------------------------------------------

export function fetchRemoteDesktopSettings(signal?: AbortSignal, refresh = false): Promise<RemoteDesktopSettingsView> {
  const url = refresh ? "/api/remoteDesktop/settings?refresh=1" : "/api/remoteDesktop/settings";
  return requestJson<RemoteDesktopSettingsView>(url, {
    method: "GET",
    headers: hostHeaders(false),
    signal,
  });
}

export function openRemoteDesktopPrivacy(pane: "screenRecording" | "accessibility") {
  return requestJson<{ ok: boolean }>(`/api/remoteDesktop/settings?openPrivacy=${pane}`, {
    method: "POST",
    headers: hostHeaders(true),
    body: "{}",
  });
}

export function updateRemoteDesktopSettings(
  patch: RemoteDesktopSettingsPatch,
  signal?: AbortSignal,
): Promise<RemoteDesktopSettingsView> {
  return requestJson<RemoteDesktopSettingsView>("/api/remoteDesktop/settings", {
    method: "POST",
    headers: hostHeaders(true),
    body: JSON.stringify(patch),
    signal,
  });
}

export function saveRemoteDesktopTurn(
  payload: SaveTurnPayload,
  signal?: AbortSignal,
): Promise<RemoteDesktopSettingsView> {
  return requestJson<RemoteDesktopSettingsView>("/api/remoteDesktop/settings/turn", {
    method: "POST",
    headers: hostHeaders(true),
    body: JSON.stringify(payload),
    signal,
  });
}

export function testRemoteDesktopTurn(
  payload: TestTurnPayload = {},
  signal?: AbortSignal,
): Promise<TurnTestResponse> {
  return requestJson<TurnTestResponse>("/api/remoteDesktop/settings/turn/test", {
    method: "POST",
    headers: hostHeaders(true),
    body: JSON.stringify(payload),
    signal,
  });
}

export function saveRemoteDesktopPin(
  payload: SavePinPayload,
  signal?: AbortSignal,
): Promise<RemoteDesktopSettingsView> {
  return requestJson<RemoteDesktopSettingsView>("/api/remoteDesktop/settings/pin", {
    method: "POST",
    headers: hostHeaders(true),
    body: JSON.stringify(payload),
    signal,
  });
}

export function setHostRemoteDesktopMode(
  payload: { sessionId?: string; mode: SessionMode },
  signal?: AbortSignal,
): Promise<ActiveSessionSummary> {
  return requestJson<ActiveSessionSummary>("/api/remoteDesktop/settings/mode", {
    method: "POST",
    headers: hostHeaders(true),
    body: JSON.stringify(payload),
    signal,
  });
}

export async function confirmRemoteDesktopSession(payload: {
  sessionId: string;
  allow: boolean;
  trustDevice: boolean;
  mode?: SessionMode;
}): Promise<ConfirmSessionResponse> {
  const data = await requestJson<Partial<ConfirmSessionResponse> | undefined>(
    "/api/remoteDesktop/settings/confirm",
    {
      method: "POST",
      headers: hostHeaders(true),
      body: JSON.stringify(payload),
    },
  );
  return {
    ok: data?.ok ?? true,
    sessionId: data?.sessionId ?? payload.sessionId,
    allowed: data?.allowed ?? payload.allow,
    trusted: data?.trusted ?? false,
    ...(typeof data?.warning === "string" && data.warning.trim() ? { warning: data.warning } : {}),
  };
}

export async function disconnectHostSession(sessionId?: string): Promise<void> {
  await requestJson<unknown>("/api/remoteDesktop/settings/disconnect", {
    method: "POST",
    headers: hostHeaders(true),
    body: JSON.stringify(sessionId ? { sessionId } : {}),
  });
}

export async function revokeTrustedDevice(id: string): Promise<void> {
  await requestJson<unknown>("/api/remoteDesktop/settings/trusted/revoke", {
    method: "POST",
    headers: hostHeaders(true),
    body: JSON.stringify({ id }),
  });
}

export async function clearRemoteDesktopAudit(): Promise<void> {
  await requestJson<unknown>("/api/remoteDesktop/settings/audit/clear", {
    method: "POST",
    headers: hostHeaders(true),
    body: JSON.stringify({}),
  });
}

export function rotateHostIdentity(): Promise<RemoteDesktopSettingsView | undefined> {
  return requestJson<RemoteDesktopSettingsView | undefined>("/api/remoteDesktop/settings/identity/rotate", {
    method: "POST",
    headers: hostHeaders(true),
    body: JSON.stringify({}),
  });
}

export function subscribeHostSettingsEvents(
  handlers: {
    onEvent: (event: HostSettingsEvent) => void;
    onConnected?: () => void;
    onTransientError?: (error: unknown, attempt: number) => void;
    onStreamError?: (error: unknown) => void;
  },
  signal: AbortSignal,
): Promise<void> {
  return consumeNdjsonStream<HostSettingsEvent>(
    "/api/remoteDesktop/settings/events",
    hostHeaders(false),
    signal,
    {
      onEvent: handlers.onEvent,
      onConnected: handlers.onConnected,
      onTransientError: handlers.onTransientError,
      onStreamError: handlers.onStreamError,
      maxRetries: Number.POSITIVE_INFINITY,
      idleTimeoutMs: streamIdleTimeoutMs,
    },
  );
}

// ---------------------------------------------------------------------------
// 通用展示文案格式化
// ---------------------------------------------------------------------------

export function formatMediaPathLabel(path: MediaPath | null | undefined): string {
  if (path === "lan") return "局域网";
  if (path === "direct") return "跨网直连";
  if (path === "selfHostedRelay") return "自建中转";
  if (path === "officialRelay") return "官方中转";
  return "协商中";
}

export function formatRelayBytesLabel(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes) || bytes < 0) return "—";
  if (bytes >= 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  if (bytes >= 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${Math.round(bytes)} B`;
}

export function formatRoutePolicyLabel(policy: RoutePolicy): string {
  if (policy === "directOnly") return "仅直连";
  if (policy === "relayOnly") return "仅中转";
  return "自动";
}

export function formatSessionModeLabel(mode: SessionMode): string {
  return mode === "control" ? "控制" : "仅查看";
}

export function formatFingerprintShort(fingerprint: string | null | undefined): string {
  if (!fingerprint) return "—";
  const body = fingerprint.replace(/^sha-256\s+/i, "").trim();
  const pairs = body.split(":").filter(Boolean);
  if (pairs.length <= 8) return body.toUpperCase();
  return `${pairs.slice(0, 4).join(":")} … ${pairs.slice(-4).join(":")}`.toUpperCase();
}

export function getApiErrorMessage(cause: unknown, fallback = "操作失败，请重试"): string {
  if (cause instanceof Error && cause.message) return cause.message;
  return fallback;
}
