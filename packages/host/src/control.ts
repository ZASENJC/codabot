import { hostOperations, type HostCapabilities } from "@coda/contracts/hostApi";
import {
  assertBrowserGuestArgsSafe,
  assertBrowserWireSizeWithinLimit,
  isAllowedBrowserAction,
  type BrowserHandler,
} from "./browser";
import { connectHost } from "./bun";
import { isAllowedServiceAction, type ServiceHandler } from "./services";

const forbidden = () => Object.assign(new Error("此工具呼叫未獲准存取該來源"), { code: "FORBIDDEN", status: 403 });
type Control = { request(op: string, session: string, data?: object): Promise<unknown>; signal: AbortSignal };
let control: Control | undefined;
export const hasHostControl = () => !!control;

/** Called by the trusted sidecar after its private boot handshake. Never exposed to the guest. */
export function attachHostControl(send: (frame: object) => unknown) {
  if (control) throw new Error("插件宿主已連線");
  const lifetime = new AbortController();
  const pending = new Map<string, ReturnType<typeof Promise.withResolvers<unknown>>>();
  const request: Control["request"] = async (op, session, data) => {
    lifetime.signal.throwIfAborted();
    if (pending.size >= 64) throw new Error("插件宿主忙碌");
    const id = crypto.randomUUID();
    const result = Promise.withResolvers<unknown>();
    const timer = setTimeout(() => result.reject(new Error("插件宿主未回應")), 5000);
    pending.set(id, result);
    try {
      void Promise.resolve(send({ ...data, type: "pluginHost", op, session, id })).catch(result.reject);
      return await result.promise;
    } finally { clearTimeout(timer); pending.delete(id); }
  };
  const generation = control = { request, signal: lifetime.signal };
  return {
    receive(frame: { type?: string; id?: string; ok?: boolean; value?: unknown }) {
      if (frame.type !== "pluginHost" || !frame.id) return;
      const result = pending.get(frame.id);
      if (frame.ok === true) result?.resolve(frame.value);
      else result?.reject(forbidden());
    },
    close() {
      if (control === generation) control = undefined;
      lifetime.abort(new Error("插件宿主已斷線"));
      for (const result of pending.values()) result.reject(new Error("插件宿主已斷線"));
      pending.clear();
    },
  };
}

export type OriginCard = (origin: string, signal: AbortSignal) => Promise<boolean>;
export async function openInvocation(
  declared: HostCapabilities,
  restricted: boolean,
  card: OriginCard | undefined,
  signal: AbortSignal,
  service?: ServiceHandler,
  browser?: BrowserHandler,
) {
  const generation = control;
  if (!generation || restricted) throw forbidden();
  const channel = generation.request;
  signal.throwIfAborted();
  const session = crypto.randomUUID();
  const lifetime = new AbortController();
  const combined = AbortSignal.any([signal, lifetime.signal, generation.signal]);
  const close = () => {
    if (lifetime.signal.aborted) return;
    lifetime.abort();
    signal.removeEventListener("abort", close);
    void channel("close", session).catch(() => {});
  };
  signal.addEventListener("abort", close, { once: true });
  try {
    const ticket = await channel("open", session, { declared, restricted, ownerCard: !!card });
    const host = await connectHost(ticket as Parameters<typeof connectHost>[0], combined);
    let approved = "";
    const call: typeof host.call = async (method, input, innerSignal) => {
      const active = innerSignal ? AbortSignal.any([combined, innerSignal]) : combined;
      active.throwIfAborted();
      if (method === "service") {
        const req = hostOperations.service.input.parse(input);
        if (!service || !declared.services?.includes(req.service) || !isAllowedServiceAction(req.service, req.action)) {
          throw forbidden();
        }
        const output = await service(req.service, req.action, req.args, active);
        active.throwIfAborted();
        return hostOperations.service.output.parse(output) as Awaited<ReturnType<typeof host.call<typeof method>>>;
      }
      if (method === "browser") {
        const req = hostOperations.browser.input.parse(input);
        if (!browser || !declared.browser?.includes(req.action) || !isAllowedBrowserAction(req.action)) {
          throw forbidden();
        }
        assertBrowserGuestArgsSafe(req.args);
        const output = await browser(req.action, req.session, req.args, active);
        active.throwIfAborted();
        assertBrowserWireSizeWithinLimit(req.action, output);
        return hostOperations.browser.output.parse(output) as Awaited<ReturnType<typeof host.call<typeof method>>>;
      }
      if (method === "fetch") {
        const req = hostOperations.fetch.input.parse(input);
        if (req.body !== undefined || req.credential || !["HEAD", "GET"].includes(req.method)) throw forbidden();
        const origin = new URL(req.url).origin;
        if (origin !== approved && declared.network?.requestOrigin && card) {
          const proof = await channel("challenge", session, { origin }) as { origin: string; nonce: string };
          if (proof.origin !== origin || typeof proof.nonce !== "string") throw forbidden();
          active.throwIfAborted();
          const allowed = await card(proof.origin, active);
          active.throwIfAborted();
          await channel("answer", session, { ...proof, allowed: allowed === true });
          if (!allowed) throw forbidden();
          approved = origin;
        }
      }
      return host.call(method, input, active);
    };
    return { call, events: host.events, close };
  } catch (error) { close(); throw error; }
}
