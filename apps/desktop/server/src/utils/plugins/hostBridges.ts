import type { HostInput } from "@coda/contracts/hostApi";
import {
  createBunAsrResponder,
  type AsrContext,
  type AsrHandler,
  type AsrWireIn,
  type AsrWireOut,
} from "@coda/host/asrBridge";
import {
  createBunBrowserResponder,
  type BrowserContext,
  type BrowserHandler,
  type BrowserWireIn,
  type BrowserWireOut,
} from "@coda/host/browser";
import {
  createBunFfmpegResponder,
  type FfmpegContext,
  type FfmpegHandler,
  type FfmpegWireIn,
  type FfmpegWireOut,
} from "@coda/host/ffmpegBridge";
import {
  createBunServiceResponder,
  type ServiceContext,
  type ServiceWireIn,
  type ServiceWireOut,
} from "@coda/host/serviceBridge";
import type { ServiceHandler } from "@coda/host/services";
import type { BrowserCapabilityOptions } from "./browserHandler";
import type { ServiceRouterContext } from "./serviceRouter";

type FileRoot = HostInput<"ffmpeg">["inputs"][number]["root"];

export const pluginServiceEnvelopeType = "pluginService" as const;
export const pluginBrowserEnvelopeType = "pluginBrowser" as const;
export const pluginFfmpegEnvelopeType = "pluginFfmpeg" as const;
export const pluginAsrEnvelopeType = "pluginAsr" as const;
/** 低於 Rust `controlChannelMaxLineBytes`（3 MiB + 64 KiB），為 key 前綴與換行保留 32 KiB 餘裕。 */
export const controlChannelMaxReplyBytes = 3 * 1024 * 1024 + 32 * 1024;

export type PluginServiceEnvelope = {
  type: "pluginService";
  frame: ServiceWireOut | ServiceWireIn;
};

export type PluginBrowserEnvelope = {
  type: "pluginBrowser";
  frame: BrowserWireOut | BrowserWireIn;
};

export type PluginFfmpegEnvelope = {
  type: "pluginFfmpeg";
  frame: FfmpegWireOut | FfmpegWireIn;
};

export type PluginAsrEnvelope = {
  type: "pluginAsr";
  frame: AsrWireOut | AsrWireIn;
};

export type PluginHostBridgeEnvelope =
  | PluginServiceEnvelope
  | PluginBrowserEnvelope
  | PluginFfmpegEnvelope
  | PluginAsrEnvelope;

export interface PluginHostTurnRegistration {
  callId: string;
  pluginId?: string;
  instanceId?: string;
  workspaceId?: string | null;
  codaId?: string | null;
  isOwner?: boolean;
  accountScope?: string | null;
  restricted?: boolean;
  service?: ServiceRouterContext;
  enableCompanionWindow?: boolean;
  browser?: BrowserCapabilityOptions;
  fsRoots?: Partial<Record<FileRoot, string>>;
  enableFfmpeg?: boolean;
  enableAsr?: boolean;
}

export interface PluginHostBridgesControl {
  receive(envelope: unknown): boolean;
  inFlightCount(): { service: number; browser: number; ffmpeg: number; asr: number };
  close(): void;
}

interface RegisteredTurnEntry {
  callId: string;
  registration: PluginHostTurnRegistration;
  serviceHandler?: ServiceHandler;
  serviceRouterPromise?: Promise<ServiceHandler>;
  browserHandler?: BrowserHandler;
  browserCapabilityPromise?: Promise<BrowserHandler>;
  ffmpegHandler?: FfmpegHandler;
  ffmpegCapabilityPromise?: Promise<FfmpegHandler>;
  asrHandler?: AsrHandler;
  asrCapabilityPromise?: Promise<AsrHandler>;
}

const maxRegisteredTurns = 256;
const maxCallIdLength = 128;
const maxRequestIdLength = 256;

const registeredTurns = new Map<string, RegisteredTurnEntry>();
let activeBridges: PluginHostBridgesControl | undefined;

let serviceRouterModulePromise: Promise<typeof import("./serviceRouter")> | undefined;
let companionWindowModulePromise: Promise<typeof import("./companionWindow")> | undefined;
let browserHandlerModulePromise: Promise<typeof import("./browserHandler")> | undefined;
let ffmpegAsrHandlersModulePromise: Promise<typeof import("./ffmpegAsrHandlers")> | undefined;

function loadServiceRouterModule() {
  serviceRouterModulePromise ??= import("./serviceRouter").catch(err => {
    serviceRouterModulePromise = undefined;
    throw err;
  });
  return serviceRouterModulePromise;
}

function loadCompanionWindowModule() {
  companionWindowModulePromise ??= import("./companionWindow").catch(err => {
    companionWindowModulePromise = undefined;
    throw err;
  });
  return companionWindowModulePromise;
}

function loadBrowserHandlerModule() {
  browserHandlerModulePromise ??= import("./browserHandler").catch(err => {
    browserHandlerModulePromise = undefined;
    throw err;
  });
  return browserHandlerModulePromise;
}

function loadFfmpegAsrHandlersModule() {
  ffmpegAsrHandlersModulePromise ??= import("./ffmpegAsrHandlers").catch(err => {
    ffmpegAsrHandlersModulePromise = undefined;
    throw err;
  });
  return ffmpegAsrHandlersModulePromise;
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isValidRequestId(value: unknown): value is string {
  return typeof value === "string" && value.length >= 1 && value.length <= maxRequestIdLength;
}

function isBasicBridgeFrame(
  frame: unknown,
): frame is { type: "call" | "cancel"; requestId: string; args?: unknown } {
  if (!isPlainRecord(frame)) return false;
  return (frame.type === "call" || frame.type === "cancel") && isValidRequestId(frame.requestId);
}

function matchesCommonIdentity(
  reg: PluginHostTurnRegistration,
  context: {
    pluginId: string;
    instanceId: string;
    workspaceId: string | null;
    isOwner: boolean;
  },
): boolean {
  if (reg.pluginId !== undefined && context.pluginId !== reg.pluginId) return false;
  if (reg.instanceId !== undefined && context.instanceId !== reg.instanceId) return false;
  if (reg.workspaceId !== undefined && (context.workspaceId ?? null) !== reg.workspaceId) return false;
  if (reg.isOwner !== undefined && context.isOwner !== reg.isOwner) return false;
  return true;
}

function resolveServiceHandler(context: ServiceContext): ServiceHandler | null {
  const entry = registeredTurns.get(context.callId);
  if (!entry) return null;
  const reg = entry.registration;
  if (reg.restricted === true || context.restricted || !reg.service) return null;
  if (!matchesCommonIdentity(reg, context)) return null;
  if (reg.codaId !== undefined && (context.codaId ?? null) !== reg.codaId) return null;
  if (reg.accountScope !== undefined && (context.accountScope ?? null) !== reg.accountScope) return null;

  if (!entry.serviceHandler) {
    const serviceContext = reg.service;
    const enableCompanionWindow = reg.enableCompanionWindow === true;
    const turnCallId = entry.callId;
    entry.serviceHandler = async (service, action, args, signal) => {
      signal.throwIfAborted();
      if (!entry.serviceRouterPromise) {
        entry.serviceRouterPromise = (async () => {
          const { createServiceRouter } = await loadServiceRouterModule();
          let routerContext: ServiceRouterContext = serviceContext;
          if (enableCompanionWindow && !serviceContext.companionWindow) {
            const { createCompanionWindowService } = await loadCompanionWindowModule();
            routerContext = {
              ...serviceContext,
              companionWindow: createCompanionWindowService(),
            };
          }
          if (registeredTurns.get(turnCallId) !== entry) {
            throw Object.assign(
              new Error("No active service handler for this context"),
              { status: 403, code: "FORBIDDEN" },
            );
          }
          return createServiceRouter(routerContext, turnCallId, false);
        })().catch(err => {
          entry.serviceRouterPromise = undefined;
          throw err;
        });
      }
      const router = await entry.serviceRouterPromise;
      signal.throwIfAborted();
      if (registeredTurns.get(turnCallId) !== entry) {
        throw Object.assign(
          new Error("No active service handler for this context"),
          { status: 403, code: "FORBIDDEN" },
        );
      }
      return await router(service, action, args, signal);
    };
  }
  return entry.serviceHandler;
}

function resolveBrowserHandler(context: BrowserContext): BrowserHandler | null {
  const entry = registeredTurns.get(context.callId);
  if (!entry) return null;
  const reg = entry.registration;
  if (reg.restricted === true || context.restricted || context.mobile) return null;
  if (!reg.browser || reg.browser.restricted === true) return null;
  if (!reg.browser.ownerSessionId || context.ownerSessionId !== reg.browser.ownerSessionId) return null;
  if (!matchesCommonIdentity(reg, context)) return null;

  if (!entry.browserHandler) {
    const browserOptions = reg.browser;
    const turnCallId = entry.callId;
    entry.browserHandler = async (action, session, args, signal) => {
      signal.throwIfAborted();
      if (!entry.browserCapabilityPromise) {
        entry.browserCapabilityPromise = (async () => {
          const { createBrowserCapabilityHandler } = await loadBrowserHandlerModule();
          if (registeredTurns.get(turnCallId) !== entry) {
            throw Object.assign(
              new Error("No active browser handler for this context"),
              { status: 403, code: "FORBIDDEN" },
            );
          }
          return createBrowserCapabilityHandler(browserOptions);
        })().catch(err => {
          entry.browserCapabilityPromise = undefined;
          throw err;
        });
      }
      const handler = await entry.browserCapabilityPromise;
      signal.throwIfAborted();
      if (registeredTurns.get(turnCallId) !== entry) {
        throw Object.assign(
          new Error("No active browser handler for this context"),
          { status: 403, code: "FORBIDDEN" },
        );
      }
      return await handler(action, session, args, signal);
    };
  }
  return entry.browserHandler;
}

function resolveFfmpegHandler(context: FfmpegContext): FfmpegHandler | null {
  const entry = registeredTurns.get(context.callId);
  if (!entry) return null;
  const reg = entry.registration;
  if (reg.restricted === true || context.restricted || reg.enableFfmpeg !== true || !reg.fsRoots) return null;
  if (!matchesCommonIdentity(reg, context)) return null;

  if (!entry.ffmpegHandler) {
    const fsRoots = reg.fsRoots;
    const turnCallId = entry.callId;
    entry.ffmpegHandler = async (request, signal) => {
      signal.throwIfAborted();
      if (registeredTurns.get(turnCallId) !== entry) {
        throw Object.assign(
          new Error("No active FFmpeg handler for this context"),
          { status: 403, code: "FORBIDDEN" },
        );
      }
      if (!entry.ffmpegCapabilityPromise) {
        entry.ffmpegCapabilityPromise = (async () => {
          const { createFfmpegCapabilityHandler } = await loadFfmpegAsrHandlersModule();
          if (registeredTurns.get(turnCallId) !== entry) {
            throw Object.assign(
              new Error("No active FFmpeg handler for this context"),
              { status: 403, code: "FORBIDDEN" },
            );
          }
          return createFfmpegCapabilityHandler({ fsRoots, restricted: false });
        })().catch(err => {
          entry.ffmpegCapabilityPromise = undefined;
          throw err;
        });
      }
      const handler = await entry.ffmpegCapabilityPromise;
      signal.throwIfAborted();
      if (registeredTurns.get(turnCallId) !== entry) {
        throw Object.assign(
          new Error("No active FFmpeg handler for this context"),
          { status: 403, code: "FORBIDDEN" },
        );
      }
      const result = await handler(request, signal);
      signal.throwIfAborted();
      if (registeredTurns.get(turnCallId) !== entry) {
        throw Object.assign(
          new Error("No active FFmpeg handler for this context"),
          { status: 403, code: "FORBIDDEN" },
        );
      }
      return result;
    };
  }
  return entry.ffmpegHandler;
}

function resolveAsrHandler(context: AsrContext): AsrHandler | null {
  const entry = registeredTurns.get(context.callId);
  if (!entry) return null;
  const reg = entry.registration;
  if (reg.restricted === true || context.restricted || reg.enableAsr !== true || !reg.fsRoots) return null;
  if (!matchesCommonIdentity(reg, context)) return null;

  if (!entry.asrHandler) {
    const fsRoots = reg.fsRoots;
    const turnCallId = entry.callId;
    entry.asrHandler = async (request, signal) => {
      signal.throwIfAborted();
      if (registeredTurns.get(turnCallId) !== entry) {
        throw Object.assign(
          new Error("No active ASR handler for this context"),
          { status: 403, code: "FORBIDDEN" },
        );
      }
      if (!entry.asrCapabilityPromise) {
        entry.asrCapabilityPromise = (async () => {
          const { createAsrCapabilityHandler } = await loadFfmpegAsrHandlersModule();
          if (registeredTurns.get(turnCallId) !== entry) {
            throw Object.assign(
              new Error("No active ASR handler for this context"),
              { status: 403, code: "FORBIDDEN" },
            );
          }
          return createAsrCapabilityHandler({ fsRoots, restricted: false });
        })().catch(err => {
          entry.asrCapabilityPromise = undefined;
          throw err;
        });
      }
      const handler = await entry.asrCapabilityPromise;
      signal.throwIfAborted();
      if (registeredTurns.get(turnCallId) !== entry) {
        throw Object.assign(
          new Error("No active ASR handler for this context"),
          { status: 403, code: "FORBIDDEN" },
        );
      }
      const result = await handler(request, signal);
      signal.throwIfAborted();
      if (registeredTurns.get(turnCallId) !== entry) {
        throw Object.assign(
          new Error("No active ASR handler for this context"),
          { status: 403, code: "FORBIDDEN" },
        );
      }
      return result;
    };
  }
  return entry.asrHandler;
}

export function registerPluginHostTurn(registration: PluginHostTurnRegistration): () => void {
  const callId = typeof registration.callId === "string" ? registration.callId.trim() : "";
  if (!callId || callId.length > maxCallIdLength) {
    throw new Error("無效的插件宿主回合 callId");
  }
  let normalizedBrowser = registration.browser;
  if (normalizedBrowser !== undefined) {
    const rawOwnerSessionId = normalizedBrowser.ownerSessionId;
    const ownerSessionId = typeof rawOwnerSessionId === "string" ? rawOwnerSessionId.trim() : "";
    if (!ownerSessionId || ownerSessionId.length > maxCallIdLength || ownerSessionId !== rawOwnerSessionId) {
      throw new Error("無效的瀏覽器回合 ownerSessionId");
    }
    normalizedBrowser = { ...normalizedBrowser, ownerSessionId };
  }
  if (registeredTurns.has(callId)) {
    throw new Error("插件宿主回合已重複登記");
  }
  if (registeredTurns.size >= maxRegisteredTurns) {
    throw new Error("已達插件宿主回合登記上限");
  }
  const normalizedFsRoots = registration.fsRoots !== undefined ? { ...registration.fsRoots } : undefined;
  const entry: RegisteredTurnEntry = {
    callId,
    registration: {
      ...registration,
      callId,
      ...(normalizedBrowser !== undefined ? { browser: normalizedBrowser } : {}),
      ...(normalizedFsRoots !== undefined ? { fsRoots: normalizedFsRoots } : {}),
    },
  };
  registeredTurns.set(callId, entry);

  let released = false;
  return () => {
    if (released) return;
    released = true;
    if (registeredTurns.get(callId) === entry) {
      registeredTurns.delete(callId);
    }
  };
}

export function unregisterPluginHostTurn(callId: string): boolean {
  const normalized = typeof callId === "string" ? callId.trim() : "";
  if (!normalized) return false;
  return registeredTurns.delete(normalized);
}

export function hasPluginHostTurn(callId: string): boolean {
  const normalized = typeof callId === "string" ? callId.trim() : "";
  if (!normalized) return false;
  return registeredTurns.has(normalized);
}

export function activePluginHostTurnCount(): number {
  return registeredTurns.size;
}

export function hasPluginHostBridges(): boolean {
  return !!activeBridges;
}

export function attachPluginHostBridges(send: (frame: object) => unknown): PluginHostBridgesControl {
  if (activeBridges) throw new Error("插件宿主橋接已連線");

  let closed = false;

  const sendBridgeReply = async (
    envelopeType:
      | typeof pluginServiceEnvelopeType
      | typeof pluginBrowserEnvelopeType
      | typeof pluginFfmpegEnvelopeType
      | typeof pluginAsrEnvelopeType,
    reply: ServiceWireIn | BrowserWireIn | FfmpegWireIn | AsrWireIn,
  ) => {
    if (closed) return;
    const envelope = { type: envelopeType, frame: reply };
    let encoded: string | undefined;
    try {
      encoded = JSON.stringify(envelope);
    } catch {
      encoded = undefined;
    }
    if (encoded === undefined || Buffer.byteLength(encoded, "utf8") > controlChannelMaxReplyBytes) {
      await send({
        type: envelopeType,
        frame: {
          type: "error",
          requestId: reply.requestId,
          status: 413,
          code: "FRAME_LIMIT",
          message: "响应体积超出控制通道安全上限",
        },
      });
      return;
    }
    await send(envelope);
  };

  const serviceResponder = createBunServiceResponder({
    send: reply => sendBridgeReply(pluginServiceEnvelopeType, reply),
    resolveHandler: resolveServiceHandler,
  });

  const browserResponder = createBunBrowserResponder({
    send: reply => sendBridgeReply(pluginBrowserEnvelopeType, reply),
    resolveHandler: resolveBrowserHandler,
  });

  const ffmpegResponder = createBunFfmpegResponder({
    send: reply => sendBridgeReply(pluginFfmpegEnvelopeType, reply),
    resolveHandler: resolveFfmpegHandler,
  });

  const asrResponder = createBunAsrResponder({
    send: reply => sendBridgeReply(pluginAsrEnvelopeType, reply),
    resolveHandler: resolveAsrHandler,
  });

  const generation: PluginHostBridgesControl = {
    receive(envelope: unknown): boolean {
      if (!isPlainRecord(envelope)) return false;
      const envelopeType = envelope.type;
      if (
        envelopeType !== pluginServiceEnvelopeType
        && envelopeType !== pluginBrowserEnvelopeType
        && envelopeType !== pluginFfmpegEnvelopeType
        && envelopeType !== pluginAsrEnvelopeType
      ) {
        return false;
      }
      if (closed) return true;
      const frame = envelope.frame;
      if (!isBasicBridgeFrame(frame)) return true;
      if (
        (envelopeType === pluginServiceEnvelopeType || envelopeType === pluginBrowserEnvelopeType)
        && frame.type === "call"
        && !isPlainRecord(frame.args)
      ) {
        void sendBridgeReply(envelopeType, {
          type: "error",
          requestId: frame.requestId,
          status: 400,
          code: "INVALID_INPUT",
          message: "请求参数必须是 JSON 对象",
        }).catch(() => {});
        return true;
      }
      if (envelopeType === pluginServiceEnvelopeType) {
        serviceResponder.receive(frame as ServiceWireOut);
      } else if (envelopeType === pluginBrowserEnvelopeType) {
        browserResponder.receive(frame as BrowserWireOut);
      } else if (envelopeType === pluginFfmpegEnvelopeType) {
        ffmpegResponder.receive(frame as FfmpegWireOut);
      } else {
        asrResponder.receive(frame as AsrWireOut);
      }
      return true;
    },
    inFlightCount() {
      return {
        service: serviceResponder.inFlightCount(),
        browser: browserResponder.inFlightCount(),
        ffmpeg: ffmpegResponder.inFlightCount(),
        asr: asrResponder.inFlightCount(),
      };
    },
    close() {
      if (closed) return;
      closed = true;
      serviceResponder.close();
      browserResponder.close();
      ffmpegResponder.close();
      asrResponder.close();
      if (activeBridges === generation) {
        activeBridges = undefined;
      }
    },
  };

  activeBridges = generation;
  return generation;
}
