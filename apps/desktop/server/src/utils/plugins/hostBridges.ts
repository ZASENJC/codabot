import {
  createBunBrowserResponder,
  type BrowserContext,
  type BrowserHandler,
  type BrowserWireIn,
  type BrowserWireOut,
} from "@coda/host/browser";
import {
  createBunServiceResponder,
  type ServiceContext,
  type ServiceWireIn,
  type ServiceWireOut,
} from "@coda/host/serviceBridge";
import type { ServiceHandler } from "@coda/host/services";
import type { BrowserCapabilityOptions } from "./browserHandler";
import type { ServiceRouterContext } from "./serviceRouter";

export const pluginServiceEnvelopeType = "pluginService" as const;
export const pluginBrowserEnvelopeType = "pluginBrowser" as const;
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

export type PluginHostBridgeEnvelope = PluginServiceEnvelope | PluginBrowserEnvelope;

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
}

export interface PluginHostBridgesControl {
  receive(envelope: unknown): boolean;
  inFlightCount(): { service: number; browser: number };
  close(): void;
}

interface RegisteredTurnEntry {
  callId: string;
  registration: PluginHostTurnRegistration;
  serviceHandler?: ServiceHandler;
  serviceRouterPromise?: Promise<ServiceHandler>;
  browserHandler?: BrowserHandler;
  browserCapabilityPromise?: Promise<BrowserHandler>;
}

const maxRegisteredTurns = 256;
const maxCallIdLength = 128;
const maxRequestIdLength = 128;

const registeredTurns = new Map<string, RegisteredTurnEntry>();
let activeBridges: PluginHostBridgesControl | undefined;

let serviceRouterModulePromise: Promise<typeof import("./serviceRouter")> | undefined;
let companionWindowModulePromise: Promise<typeof import("./companionWindow")> | undefined;
let browserHandlerModulePromise: Promise<typeof import("./browserHandler")> | undefined;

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
  const entry: RegisteredTurnEntry = {
    callId,
    registration: {
      ...registration,
      callId,
      ...(normalizedBrowser !== undefined ? { browser: normalizedBrowser } : {}),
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
    envelopeType: typeof pluginServiceEnvelopeType | typeof pluginBrowserEnvelopeType,
    reply: ServiceWireIn | BrowserWireIn,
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

  const generation: PluginHostBridgesControl = {
    receive(envelope: unknown): boolean {
      if (!isPlainRecord(envelope)) return false;
      const envelopeType = envelope.type;
      if (envelopeType !== pluginServiceEnvelopeType && envelopeType !== pluginBrowserEnvelopeType) {
        return false;
      }
      if (closed) return true;
      const frame = envelope.frame;
      if (!isBasicBridgeFrame(frame)) return true;
      if (frame.type === "call" && !isPlainRecord(frame.args)) {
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
      } else {
        browserResponder.receive(frame as BrowserWireOut);
      }
      return true;
    },
    inFlightCount() {
      return {
        service: serviceResponder.inFlightCount(),
        browser: browserResponder.inFlightCount(),
      };
    },
    close() {
      if (closed) return;
      closed = true;
      serviceResponder.close();
      browserResponder.close();
      if (activeBridges === generation) {
        activeBridges = undefined;
      }
    },
  };

  activeBridges = generation;
  return generation;
}
