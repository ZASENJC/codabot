import type { GeneratedMedia, MediaGenerationRequest, MediaModel, MusicGenerationRequest, MusicTaskPayload } from "@coda/media/types";
import type { ToolContext } from "@coda/tools-scaffold/runtime";
import { musicRequest, type MusicAction } from "@/utils/desktop/music";

type NativeMediaBridgeConfig = {
  proxyUrl: string;
  proxyToken: string;
};

let bridge: NativeMediaBridgeConfig | undefined;

export function attachNativeMediaAuthority(config: NativeMediaBridgeConfig): void {
  bridge = config;
}

export function isNativeMediaManaged(): boolean {
  return bridge !== undefined;
}

const rustMusicSourceActions = new Set<MusicAction>([
  "musicConnectionStatus",
  "musicWorks",
  "musicUploadCreate",
  "musicUploadContent",
  "musicUploadStatus",
  "musicUploadRemove",
  "musicBilibiliResolve",
  "musicBilibiliExtract",
]);

async function callNativeMedia<T>(
  input: {
    directory: string;
    restricted: boolean;
    isOwner: boolean;
    action: string;
    args?: Record<string, unknown>;
  },
  signal?: AbortSignal,
): Promise<T> {
  const current = bridge;
  if (!current) {
    throw Object.assign(new Error("桌面原生媒体服务未就绪"), { status: 503 });
  }
  signal?.throwIfAborted();
  const response = await fetch(`${current.proxyUrl}/_control/native/media`, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      "x-coda-vault-proxy-token": current.proxyToken,
    },
    body: JSON.stringify({
      directory: input.directory,
      restricted: input.restricted,
      isOwner: input.isOwner,
      action: input.action,
      args: input.args ?? {},
    }),
    redirect: "error",
    signal,
  }).catch((cause) => {
    if (signal?.aborted) throw signal.reason;
    throw Object.assign(new Error("桌面原生媒体服务暂时不可用"), { status: 503, cause });
  });
  if (!response.ok) {
    throw Object.assign(new Error("桌面原生媒体服务暂时不可用"), { status: response.status >= 400 ? response.status : 503 });
  }
  const envelope = await response.json() as {
    ok?: boolean;
    value?: T;
    status?: number;
    code?: string;
    message?: string;
    data?: unknown;
  };
  if (envelope.ok === true) {
    return envelope.value as T;
  }
  throw Object.assign(new Error(envelope.message || "媒体请求未完成"), {
    status: typeof envelope.status === "number" ? envelope.status : 503,
    ...(envelope.code ? { code: envelope.code } : {}),
    ...(envelope.data !== undefined ? { data: envelope.data } : {}),
  });
}

function stripOutputDirectory(request: MediaGenerationRequest): Record<string, unknown> {
  const { outputDirectory: _ignored, ...rest } = request;
  return rest;
}

export function createNativeMediaContext(options: {
  cwd: string;
  restricted: boolean;
  isOwner: boolean;
}): NonNullable<ToolContext["media"]> {
  const base = {
    directory: options.cwd,
    restricted: options.restricted,
    isOwner: options.isOwner,
  };
  return {
    listModels: () => callNativeMedia<MediaModel[]>({ ...base, action: "listModels" }),
    getStatus: (requestId, signal) => callNativeMedia({ ...base, action: "getStatus", args: { requestId } }, signal),
    generateImage: (request, signal, requestId) => callNativeMedia<GeneratedMedia[]>({
      ...base,
      action: "generateImage",
      args: { ...stripOutputDirectory(request), ...(requestId ? { requestId } : {}) },
    }, signal),
    generateVideo: (request, signal, requestId) => callNativeMedia<GeneratedMedia[]>({
      ...base,
      action: "generateVideo",
      args: { ...stripOutputDirectory(request), ...(requestId ? { requestId } : {}) },
    }, signal),
    generateAudio: (request, signal, requestId) => callNativeMedia<GeneratedMedia[]>({
      ...base,
      action: "generateAudio",
      args: { ...stripOutputDirectory(request), ...(requestId ? { requestId } : {}) },
    }, signal),
    music: {
      submit: (request: MusicGenerationRequest, signal) => callNativeMedia<{ taskId: string }>({
        ...base,
        action: "generateMusic",
        args: { requestId: request.requestId, input: request.input },
      }, signal ?? AbortSignal.timeout(30000)),
      status: (taskId, signal) => callNativeMedia<{ taskId: string; state?: string; result?: { code: number; data: MusicTaskPayload | null; message: string } }>({
        ...base,
        action: "getMusicStatus",
        args: { requestId: taskId },
      }, signal ?? AbortSignal.timeout(30000)),
      recover: (taskId, signal) => callNativeMedia<{ taskId: string }>({
        ...base,
        action: "recoverMusic",
        args: { requestId: taskId },
      }, signal ? AbortSignal.any([signal, AbortSignal.timeout(30000)]) : AbortSignal.timeout(30000)),
      stop: async (taskId, signal) => {
        await callNativeMedia({
          ...base,
          action: "stopMusic",
          args: { requestId: taskId },
        }, signal ?? AbortSignal.timeout(10000));
      },
      source: (action, input, signal) => {
        if (rustMusicSourceActions.has(action as MusicAction)) {
          return callNativeMedia({
            ...base,
            action,
            args: input,
          }, signal);
        }
        return musicRequest(options.cwd, action as MusicAction, input, signal);
      },
    },
  };
}
