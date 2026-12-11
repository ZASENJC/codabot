import axios from "axios";
import { isDesktop, moduleWindowId } from "@/lib/platform";

// 本机跨窗口消息通道（docs/moduleSplitDesign.md MS-D10）：页面 → 本机服务 /api/desktop/window/post → 外壳 → 目标窗口的
// `coda:window-message` 事件。不用 BroadcastChannel（多个 WebView 是否共享不在保证范围内）。
// 窗口名：主窗口是 "main"，模块独立窗口是模块 id（work / harness / science / news）。

export type WindowName = "main" | "work" | "harness" | "science" | "news";
export type WindowMessage = { type: string; from: WindowName } & Record<string, unknown>;
export type ModuleWindowBounds = { x: number; y: number; width: number; height: number };
export type ModuleWindowInfo = { module: string; bounds?: ModuleWindowBounds | null; focused: boolean };
export type ModuleWindowEvent = { type: "closed" | "focused"; module: string; bounds?: ModuleWindowBounds | null };

declare global {
  interface WindowEventMap {
    "coda:window-message": CustomEvent<WindowMessage>;
    "coda:module-window": CustomEvent<ModuleWindowEvent>;
    "coda:window-close-requested": Event;
  }
}

export const windowName: WindowName = moduleWindowId ?? "main";
const desktopHeaders = { "x-coda-desktop": "1" };

export async function postWindowMessage(target: WindowName, message: { type: string } & Record<string, unknown>) {
  if (!isDesktop) throw new Error("当前环境没有独立窗口");
  await axios.post("/api/desktop/window/post", { target, message: { ...message, from: windowName } }, { headers: desktopHeaders });
}

export async function focusWindow(target: WindowName) {
  await axios.post("/api/desktop/window/focus", { module: target }, { headers: desktopHeaders });
}

export async function openWindow(request: { module: string; title: string; route: string; bounds?: ModuleWindowBounds }) {
  await axios.post("/api/desktop/window/open", request, { headers: desktopHeaders });
}

export async function closeWindow(module: string) {
  await axios.post("/api/desktop/window/close", { module }, { headers: desktopHeaders });
}

// 页面接手 / 放弃外壳转来的关闭请求（见 shell window.rs holdModuleWindowClose）。
export async function holdWindowClose(module: string, hold: boolean) {
  await axios.post("/api/desktop/window/close", { module, hold }, { headers: desktopHeaders });
}

export async function listWindows() {
  const { data } = await axios.get<{ data?: { windows?: ModuleWindowInfo[] } }>("/api/desktop/window/list", { headers: desktopHeaders });
  return data.data?.windows ?? [];
}

export function onWindowMessage(type: string, handler: (message: WindowMessage) => void) {
  const listener = (event: WindowEventMap["coda:window-message"]) => {
    if (event.detail?.type === type) handler(event.detail);
  };
  window.addEventListener("coda:window-message", listener);
  return () => window.removeEventListener("coda:window-message", listener);
}

// 跨窗口调用：请求带 id，对方经 handleWindowCall 注册的处理函数执行后回 rpcResult；本地 signal 取消时通知对方取消。
type Pending = { resolve(value: unknown): void; reject(reason: unknown): void; target: WindowName };
const pendingCalls = new Map<string, Pending>();
const callHandlers = new Map<string, (args: Record<string, unknown>, signal: AbortSignal) => Promise<unknown> | unknown>();
const runningCalls = new Map<string, AbortController>();

export function callWindow<T = unknown>(target: WindowName, method: string, args: Record<string, unknown> = {}, signal?: AbortSignal): Promise<T> {
  signal?.throwIfAborted();
  const id = crypto.randomUUID();
  return new Promise<T>((resolve, reject) => {
    const cancel = () => {
      pendingCalls.delete(id);
      void postWindowMessage(target, { type: "rpcCancel", id }).catch(() => {});
      reject(signal?.reason);
    };
    signal?.addEventListener("abort", cancel, { once: true });
    pendingCalls.set(id, {
      target,
      resolve: value => { signal?.removeEventListener("abort", cancel); resolve(value as T); },
      reject: reason => { signal?.removeEventListener("abort", cancel); reject(reason); },
    });
    postWindowMessage(target, { type: "rpc", id, method, args }).catch(error => {
      pendingCalls.get(id)?.reject(error);
      pendingCalls.delete(id);
    });
  });
}

export function handleWindowCall(method: string, handler: (args: Record<string, unknown>, signal: AbortSignal) => Promise<unknown> | unknown) {
  callHandlers.set(method, handler);
  return () => { if (callHandlers.get(method) === handler) callHandlers.delete(method); };
}

// 目标窗口关闭时，发给它的调用一律失败，不让调用方一直等。
export function failCallsTo(target: WindowName, reason: string) {
  for (const [id, call] of pendingCalls) {
    if (call.target !== target) continue;
    pendingCalls.delete(id);
    call.reject(new Error(reason));
  }
}

if (isDesktop) {
  onWindowMessage("rpc", message => {
    const id = String(message.id ?? "");
    const handler = callHandlers.get(String(message.method ?? ""));
    const reply = (body: Record<string, unknown>) => postWindowMessage(message.from, { type: "rpcResult", id, ...body }).catch(() => {});
    if (!id) return;
    if (!handler) {
      void reply({ error: "对方窗口不支持这个操作" });
      return;
    }
    const controller = new AbortController();
    runningCalls.set(id, controller);
    void Promise.resolve()
      .then(() => handler((message.args ?? {}) as Record<string, unknown>, controller.signal))
      .then(result => reply({ result: result ?? null }), error => reply({ error: error instanceof Error ? error.message : String(error) }))
      .finally(() => runningCalls.delete(id));
  });
  onWindowMessage("rpcCancel", message => {
    runningCalls.get(String(message.id ?? ""))?.abort(new Error("调用已取消"));
  });
  onWindowMessage("rpcResult", message => {
    const id = String(message.id ?? "");
    const call = pendingCalls.get(id);
    if (!call) return;
    pendingCalls.delete(id);
    if (typeof message.error === "string") call.reject(new Error(message.error));
    else call.resolve(message.result);
  });
}
