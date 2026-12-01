import type { MusicModelCapabilities } from "@coda/music";
import type { AudioRequest, ImageRequest, MediaAsset, VideoRequest, MusicRequest, MusicResult } from "../../types";
import {
  assertCompatAudioRequest, assertCompatImageRequest, assertCompatMusicRequest, assertCompatVideoRequest,
  executeCompatAudio, executeCompatImage, executeCompatMusic, executeCompatVideo,
  recoverCompatAudio, recoverCompatMusic, recoverCompatVideo,
  validateCompatMusicModelPair, resolveCompatBaseUrl, isCompatMultipartBody, invalid, failure, safeReason,
} from "../compat";
import type { CompatAuthContext, CompatHttpTransport, MediaVendorFamily } from "../compat";

export type NewApiMediaModel = {
  modelId: string;
  upstreamModelId?: string;
  type: "image" | "video" | "audio";
  protocol: "openaiImages" | "newApiVideoAsync" | "openaiSpeech" | "newApiMusicAsync";
  vendor?: MediaVendorFamily;
  endpointStyle?: "auto" | "unified" | "official";
  imageSizes?: string[];
  imageRatios?: string[];
  qualities?: string[];
  outputFormats?: string[];
  maxReferences?: number;
  supportsMask?: boolean;
  formats?: string[];
  sampleRates?: number[];
  mode?: unknown;
  durationResolutionMap?: { duration: number[]; resolution: string[]; modes?: string[] }[];
  audio?: boolean | "optional";
  voices?: { title: string; voice: string }[];
  music?: MusicModelCapabilities;
};

export type NewApiMediaAuthorization = { apiKey: string };
export type NewApiMediaProvider = {
  generateImage(request: ImageRequest): Promise<MediaAsset[]>;
  generateVideo(request: VideoRequest): Promise<MediaAsset[]>;
  generateAudio(request: AudioRequest): Promise<MediaAsset[]>;
  recoverVideo(taskId: string): Promise<MediaAsset[]>;
  recoverAudio(taskId: string): Promise<MediaAsset[]>;
  generateMusic(request: MusicRequest): Promise<MusicResult>;
  recoverMusic(identifier: { taskId: string } | { requestId: string }): Promise<MusicResult>;
};

export function validateNewApiMediaRequest(model: NewApiMediaModel, mediaType: NewApiMediaModel["type"], request: ImageRequest | VideoRequest | AudioRequest | MusicRequest) {
  if ("input" in request) {
    if (mediaType !== "audio") invalid("所选模型未声明音乐能力");
    assertCompatMusicRequest(model, request);
  } else if (mediaType === "image") assertCompatImageRequest(model, request as ImageRequest);
  else if (mediaType === "video") assertCompatVideoRequest(model, request as VideoRequest);
  else assertCompatAudioRequest(model, request as AudioRequest);
}

export function validateMusicModelPair(generate: NewApiMediaModel, cover: NewApiMediaModel) {
  validateCompatMusicModelPair(generate, cover);
}

async function responseReason(response: Response, apiKey?: string) {
  const reader = response.body?.getReader();
  if (!reader) return { reason: "", code: "", noCharge: response.headers.get("X-Partner-No-Charge")?.toLowerCase() === "true" };
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    while (size < 8192) {
      const { done, value } = await reader.read();
      if (done) break;
      const chunk = value.subarray(0, 8192 - size);
      chunks.push(chunk);
      size += chunk.byteLength;
    }
  } catch { /* 保留已读取的错误摘要。 */ }
  finally { try { await reader.cancel(); } catch { /* 响应已经关闭。 */ } }
  const text = new TextDecoder().decode(Buffer.concat(chunks, size));
  let message = text;
  let noCharge = response.headers.get("X-Partner-No-Charge")?.toLowerCase() === "true";
  let code = "";
  try {
    const parsed = JSON.parse(text);
    message = typeof parsed?.error?.message === "string" ? parsed.error.message : typeof parsed?.message === "string" ? parsed.message : "";
    noCharge ||= parsed?.error?.no_charge === true;
    code = typeof parsed?.error?.code === "string" ? parsed.error.code : "";
  } catch {
    if (/^[<{]/.test(text.trim())) message = "";
  }
  return { reason: safeReason(message, apiKey), code, noCharge: noCharge && code !== "idempotency_key_reused" };
}

export function createNewApiMediaProvider({ origin, model, authorize, reportTask, musicRequest, gateway = false, requestId: generationRequestId, signal, outputSizeLimit = 200 * 1024 * 1024, fetchRequest = fetch, compat }: {
  origin: string;
  model: NewApiMediaModel;
  authorize(queryOnly: boolean): Promise<NewApiMediaAuthorization>;
  reportTask?(taskId: string): Promise<void>;
  musicRequest?(path: string, queryOnly: boolean, body?: unknown, requestId?: string): Promise<Response>;
  gateway?: boolean;
  requestId?: string;
  signal?: AbortSignal;
  outputSizeLimit?: number;
  fetchRequest?: typeof fetch;
  compat?: { siteId?: "siteA" | "siteB"; baseUrl?: string; apiKey?: string; endpointStyle?: "auto" | "unified" | "official"; vendor?: MediaVendorFamily };
}): NewApiMediaProvider {
  if ((compat?.baseUrl === undefined) !== (compat?.apiKey === undefined)) throw new Error("自定义媒体服务需要地址和 API Key");
  const auth: CompatAuthContext = compat?.baseUrl !== undefined && compat.apiKey !== undefined
    ? { mode: "custom", baseUrl: compat.baseUrl, apiKey: compat.apiKey, endpointStyle: compat.endpointStyle, vendor: compat.vendor }
    : { mode: "site", origin, siteId: compat?.siteId, authorize };
  const site = resolveCompatBaseUrl(auth);
  const compatModel = { ...model, vendor: compat?.vendor ?? model.vendor, endpointStyle: compat?.endpointStyle ?? model.endpointStyle };
  const endpointStyle = compat?.endpointStyle ?? model.endpointStyle;

  async function send(path: string, queryOnly: boolean, body?: unknown, requestId?: string, method?: "GET" | "POST" | "DELETE"): Promise<Response> {
    const idempotencyKey = !queryOnly ? requestId ?? generationRequestId : requestId;
    const { apiKey } = auth.mode === "site" ? await auth.authorize(queryOnly) : auth;
    signal?.throwIfAborted();
    const timeout = AbortSignal.timeout(queryOnly ? 30000 : 120000);
    const requestSignal = signal ? AbortSignal.any([signal, timeout]) : timeout;
    const partner = auth.mode === "site" && !!musicRequest && (path.startsWith("/music/v1/") || path.startsWith("/api/partner/coda/v1/tasks?"));
    const useGatewayMusic = auth.mode === "site" && gateway && !partner;
    let targetPath = path;
    if (useGatewayMusic) {
      if (path === "/music/v1/tasks" || path.startsWith("/music/v1/tasks/")) {
        targetPath = path.replace("/music/v1/tasks", "/v1/music/tasks");
      } else if (path.startsWith("/api/partner/coda/v1/tasks?")) {
        const queryIndex = path.indexOf("?");
        const params = new URLSearchParams(queryIndex >= 0 ? path.slice(queryIndex + 1) : "");
        const key = params.get("idempotency_key") ?? "";
        targetPath = `/v1/music/requests/${encodeURIComponent(key)}`;
      }
    }
    let response: Response;
    try {
      const requestUrl = auth.mode === "custom" && site.pathname !== "/"
        ? new URL(targetPath.replace(/^\/+/, ""), site)
        : new URL(targetPath, site);
      const multipart = isCompatMultipartBody(body);
      response = partner ? await musicRequest!(path, queryOnly, body, idempotencyKey) : await fetchRequest(requestUrl, {
        method: method ?? (body === undefined ? "GET" : "POST"),
        headers: {
          Accept: body === undefined && path.startsWith("/v1/videos/") ? "application/json" : "*/*",
          ...(apiKey ? { Authorization: `Bearer ${apiKey}` } : {}),
          ...(body === undefined ? {} : { "Content-Type": multipart ? body.contentType : "application/json" }),
          ...(idempotencyKey ? { "Idempotency-Key": idempotencyKey } : {}),
        },
        ...(body === undefined ? {} : { body: multipart ? body.bytes : JSON.stringify(body) }), signal: requestSignal, redirect: "error",
      });
    } catch (cause) {
      if (signal?.aborted) throw signal.reason;
      throw failure("站点媒体服务暂时不可用", 503, partner ? undefined : { cause });
    }
    if (!response.ok) {
      const { reason, code, noCharge: reportedNoCharge } = await responseReason(response, apiKey);
      const replyRequestId = response.headers.get("x-coda-request-id");
      const noCharge = reportedNoCharge && (!useGatewayMusic || !replyRequestId || replyRequestId === idempotencyKey);
      const taskChanged = gateway && queryOnly && response.status === 409 && code === "task_changed";
      const rejected = response.status >= 400 && response.status < 500 && response.status !== 429 && !taskChanged;
      const status = taskChanged ? 503 : rejected ? ([401, 402, 403, 404].includes(response.status) || (partner && response.status === 410) ? response.status : 400) : response.status === 429 ? 429 : response.status >= 500 ? 503 : 502;
      const musicSubmission = !queryOnly && path === "/music/v1/tasks";
      const voided = (partner || useGatewayMusic) && path.startsWith("/api/partner/coda/v1/tasks?") && response.status === 404 && noCharge;
      const missingDirectSource = musicSubmission && response.status === 404 && code === "source_not_found";
      const message = missingDirectSource
        ? "来源音频不存在或已失效，请重新上传后再提交"
        : `站点媒体请求被拒绝（HTTP ${response.status}）${!partner && reason ? `：${reason}` : ""}`;
      throw failure(message, status, {
        httpStatus: response.status, upstreamAuth: response.status === 401,
        ...(voided ? { code: "E_NO_TASK", noCharge: true, upstreamTerminal: true } : musicSubmission ? { ...(missingDirectSource ? { code: "source_not_found" } : {}), noCharge, submissionOutcome: noCharge ? "rejected" : "unknown", ...(noCharge ? { upstreamRejected: true } : {}) } : rejected && !queryOnly ? { upstreamRejected: true } : {}),
      });
    }
    return response;
  }

  async function json(path: string, queryOnly: boolean, body?: unknown, requestId?: string, method?: "GET" | "POST" | "DELETE") {
    const response = await send(path, queryOnly, body, requestId, method);
    try { return await response.json(); }
    catch (cause) { throw failure("站点媒体服务响应不是有效 JSON", 502, { cause }); }
  }

  function isTransientPollError(error: unknown) {
    if (signal?.aborted) return false;
    const info = error as { status?: number; upstreamTerminal?: boolean; upstreamAuth?: boolean } | undefined;
    if (info?.upstreamTerminal || info?.upstreamAuth) return false;
    return info?.status === 429 || info?.status === 502 || info?.status === 503;
  }

  function wait() {
    signal?.throwIfAborted();
    return new Promise<void>((resolve, reject) => {
      const abort = () => { clearTimeout(timer); reject(signal!.reason); };
      const done = () => { signal?.removeEventListener("abort", abort); resolve(); };
      const timer = setTimeout(done, 3000);
      signal?.addEventListener("abort", abort, { once: true });
    });
  }

  const transport: CompatHttpTransport = { send, json, wait, isTransientPollError, reportTask, signal, outputSizeLimit };
  return {
    generateImage: request => executeCompatImage(transport, compatModel, request, endpointStyle),
    generateVideo: request => executeCompatVideo(transport, compatModel, request, endpointStyle),
    generateAudio: request => executeCompatAudio(transport, compatModel, request, endpointStyle),
    generateMusic: request => executeCompatMusic(transport, compatModel, request, endpointStyle),
    recoverVideo: taskId => recoverCompatVideo(transport, compatModel, taskId, endpointStyle),
    recoverAudio: taskId => recoverCompatAudio(transport, compatModel, taskId, endpointStyle),
    recoverMusic: identifier => recoverCompatMusic(transport, compatModel, identifier, auth.mode === "site" && (!!musicRequest || gateway), endpointStyle),
  };
}
