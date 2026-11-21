import variant from "@jitl/quickjs-singlefile-browser-release-sync";
import { newQuickJSWASMModuleFromVariant, type QuickJSHandle } from "quickjs-emscripten-core";
import { hostCallSchema, type HostMethod, type HostInput } from "@coda/contracts/hostApi";
import { kernelCommands, kernelToolResultSchema, parseKernelInput, type KernelToolResult } from "@coda/contracts/kernelEvent";
import type { openInvocation } from "./control";
import { scanBackend } from "./source";

type Host = Awaited<ReturnType<typeof openInvocation>>;
const maxWire = 3 * 1024 * 1024;
const invalid = () => new Error("v2 插件傳回無效資料或超過執行限制");
let engine: ReturnType<typeof newQuickJSWASMModuleFromVariant> | undefined;
let active = 0;

// This code and the plugin both run inside WASM. No Bun globals, I/O, credentials or native handles.
const guest = `
const jobs = [], waiting = new Map(); let seq = 0;
function rpc(kind, input, signal) {
  if (waiting.size >= 4 || ++seq > 256) throw Error("Too many host calls");
  signal?.throwIfAborted();
  const id = seq;
  jobs.push({id,kind,input,deadline:signal?.deadline});
  return new Promise((resolve,reject) => waiting.set(id, {resolve,reject}));
}
function reply(id, ok, value) {
  const task = waiting.get(id);
  if (task) { waiting.delete(id); if(ok) task.resolve(value); else task.reject(Object.assign(Error(value.message),value)); }
}
function update(value) {
  if (jobs.length >= 4 || ++seq > 256) throw Error("Too many host calls");
  jobs.push({id:seq,kind:"update",input:value});
}
const now = Date.now.bind(Date);
class AbortSignal {
  #deadline;
  get deadline() { return this.#deadline; }
  get aborted() { return this.#deadline !== undefined && now() >= this.#deadline; }
  throwIfAborted() { if (this.aborted) throw Error("Timeout"); }
  static timeout(ms) {
    if (!Number.isSafeInteger(ms) || ms < 0) throw RangeError("Invalid timeout");
    const s = new AbortSignal(); s.#deadline = now() + ms; return s;
  }
}
const signal = new AbortSignal();
class TextDecoder {
  constructor(label="utf-8") { this.label = String(label); }
  decode(bytes) { return decodeBytes(this.label, bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset+bytes.byteLength)); }
}
Uint8Array.fromBase64 = text => new Uint8Array(base64Bytes(text));
`;
const virtualHost = `
export const call = (method,input,signal) => rpc("call",{method,input},signal);
export async function* events(signal) {
  const key = await rpc("subscribe",null,signal);
  try { while(true) { const item=await rpc("next",key,signal); if(item.done) return; yield item.value; } }
  finally { await rpc("unsubscribe",key); }
}
`;

function literal(data: unknown) {
  const json = JSON.stringify(data);
  if (!json || Buffer.byteLength(json) > maxWire) throw invalid();
  return `JSON.parse(${JSON.stringify(json)})`;
}

export async function prepareBackend(source: string) {
  scanBackend(source);
  const library = await (engine ??= newQuickJSWASMModuleFromVariant(variant));
  function machine(signal?: AbortSignal) {
    if (active >= 8) throw new Error("v2 插件執行器忙碌");
    const ctx = library.newContext();
    active++;
    const rt = ctx.runtime;
    rt.setMemoryLimit(32 * 1024 * 1024);
    rt.setMaxStackSize(512 * 1024);
    let budget = 1500, deadline = performance.now() + budget;
    rt.setInterruptHandler(() => !!signal?.aborted || performance.now() >= deadline);
    rt.setModuleLoader(name => {
      if (name !== "@coda/host") throw invalid();
      return virtualHost;
    }, (_, name) => name);
    function cpu<T>(fn: () => T) {
      signal?.throwIfAborted();
      const start = performance.now();
      if (budget <= 0) throw invalid();
      deadline = start + budget;
      try { return fn(); } finally { budget -= performance.now() - start; }
    }
    function evaluate(code: string, module = false) {
      return cpu(() => {
        const result = ctx.evalCode(code, module ? "plugin" : "driver", { type: module ? "module" : "global" });
        if (result.error) { result.error.dispose(); throw invalid(); }
        return result.value;
      });
    }
    function string(handle: QuickJSHandle) {
      if (ctx.typeof(handle) !== "string") throw invalid();
      const value = ctx.getString(handle);
      if (Buffer.byteLength(value) > maxWire) throw invalid();
      return value;
    }
    function read(handle: QuickJSHandle) {
      return handle.consume(h => JSON.parse(string(h)) as unknown);
    }
    const dispose = () => { try { ctx.dispose(); } finally { active--; } };
    try {
      ctx.newFunction("base64Bytes", h => {
        const base64 = string(h);
        return ctx.newArrayBuffer(Uint8Array.from(Buffer.from(base64, "base64")).buffer);
      }).consume(fn => ctx.setProp(ctx.global, "base64Bytes", fn));
      ctx.newFunction("decodeBytes", (label, buffer) => {
        const encoding = string(label);
        if (encoding.length > 100) throw invalid();
        let decoder: TextDecoder;
        try { decoder = new TextDecoder(encoding as ConstructorParameters<typeof TextDecoder>[0]); } catch { decoder = new TextDecoder(); }
        return ctx.getArrayBuffer(buffer).consume(bytes => {
          if (bytes.value.length > maxWire) throw invalid();
          return ctx.newString(decoder.decode(bytes.value));
        });
      }).consume(fn => ctx.setProp(ctx.global, "decodeBytes", fn));
      evaluate(guest).dispose();
      evaluate(source, true).consume(exports => ctx.getProp(exports, "default").consume(plugin => ctx.setProp(ctx.global, "plugin", plugin)));
    } catch (error) { dispose(); throw error; }
    async function run(expression: string, host?: Host, update?: (result: KernelToolResult) => void) {
      const end = new AbortController();
      const lifetime = signal ? AbortSignal.any([signal, end.signal]) : end.signal;
      const subscriptions = new Map<number, AsyncIterator<unknown>>();
      let nextKey = 0;
      const inflight = new Set<Promise<void>>();
      const results: { id: number; ok: boolean; value: unknown }[] = [];
      let frames = 0;
      let wake = Promise.withResolvers<void>();
      lifetime.addEventListener("abort", () => wake.resolve(), { once: true });
      async function dispatch(frame: { kind: string; input: unknown; deadline?: number }) {
        if (!host) throw new Error("載入或列舉工具時不可呼叫宿主");
        let current = lifetime;
        if (frame.deadline !== undefined) {
          const remaining = frame.deadline - Date.now();
          if (!Number.isSafeInteger(frame.deadline) || remaining <= 0) throw new Error("Timeout");
          current = AbortSignal.any([lifetime, AbortSignal.timeout(Math.min(120000, remaining))]);
        }
        if (frame.kind === "call") {
          const call = hostCallSchema.parse({ ...(frame.input as object), version: 1, id: "guest" });
          return host.call(call.method as HostMethod, call.input as HostInput<HostMethod>, current);
        }
        if (frame.kind === "subscribe" && subscriptions.size < 4) {
          subscriptions.set(++nextKey, host.events(current)[Symbol.asyncIterator]()); return nextKey;
        }
        const sub = subscriptions.get(Number(frame.input));
        if (sub && frame.kind === "next") return sub.next();
        if (sub && frame.kind === "unsubscribe") { subscriptions.delete(Number(frame.input)); await sub.return?.(); return null; }
        throw invalid();
      }
      const promise = evaluate(`(async()=>{try{return JSON.stringify({value:await (${expression})})}catch(e){return JSON.stringify({error:String(e.message || e).slice(0,512)})}})()`);
      try {
        for (;;) {
          lifetime.throwIfAborted();
          while (results.length) {
            const item = results.shift()!;
            evaluate(`reply(${item.id},${item.ok},${literal(item.value)})`).dispose();
          }
          const jobs = cpu(() => rt.executePendingJobs(32));
          if (jobs.error) { jobs.error.dispose(); throw invalid(); }
          const outgoing = read(evaluate("JSON.stringify(jobs.splice(0,5))")) as { id: number; kind: string; input: unknown }[];
          if (!Array.isArray(outgoing) || outgoing.length + inflight.size > 4 || (frames += outgoing.length) > 256) throw invalid();
          for (const frame of outgoing) {
            if (!Number.isSafeInteger(frame?.id)) throw invalid();
            if (frame.kind === "update") {
              if (!host || !update) throw invalid();
              update(parseKernelInput(kernelToolResultSchema, frame.input));
            }
          }
          const state = ctx.getPromiseState(promise);
          if (state.type === "rejected") { state.error.dispose(); throw invalid(); }
          if (state.type === "fulfilled") {
            const result = read(state.value) as { value?: unknown; error?: string };
            if (result.error !== undefined) throw new Error(String(result.error).slice(0, 512));
            return result.value;
          }
          for (const frame of outgoing) {
            if (frame.kind === "update") continue;
            const task = dispatch(frame).then(
              value => { results.push({ id: frame.id, ok: true, value }); },
              err => { results.push({ id: frame.id, ok: false, value: {
                message: err instanceof Error ? err.message.slice(0, 512) : "Host call failed",
                ...(typeof err?.code === "string" && { code: err.code.slice(0, 64) }),
                ...(Number.isInteger(err?.status) && { status: err.status }),
              } }); },
            ).finally(() => { inflight.delete(task); wake.resolve(); });
            inflight.add(task);
          }
          if (!rt.hasPendingJob()) {
            if (!inflight.size) throw invalid();
            await wake.promise;
            wake = Promise.withResolvers<void>();
          }
        }
      } finally { end.abort(); promise.dispose(); }
    }
    return { run, read, evaluate, dispose };
  }
  return {
    validate(config: Record<string, unknown>) {
      const vm = machine();
      try {
        const value = vm.read(vm.evaluate(`JSON.stringify(plugin.validateConfig ? plugin.validateConfig(${literal(config)}) : ${literal(config)})`));
        if (!value || typeof value !== "object" || Array.isArray(value)) throw invalid();
        return value as Record<string, unknown>;
      } finally { vm.dispose(); }
    },
    async describe(config: Record<string, unknown>) {
      const vm = machine();
      try {
        const value = await vm.run(`(await plugin.createTools({config:${literal(config)}})).map(({name,description,parameters})=>({name,description,parameters}))`);
        if (!Array.isArray(value) || value.length > 64) throw invalid();
        return value.map(tool => parseKernelInput(kernelCommands.toolDescriptor, tool));
      } finally { vm.dispose(); }
    },
    async execute(host: Host, config: Record<string, unknown>, name: string, args: Record<string, unknown>, signal: AbortSignal, callId: string, update: (result: KernelToolResult) => void) {
      const vm = machine(AbortSignal.any([signal, AbortSignal.timeout(120000)]));
      try {
        const value = await vm.run(`(await plugin.createTools({config:${literal(config)}})).find(t=>t.name===${literal(name)}).execute(${literal(args)},signal,{callId:${literal(callId)},update})`, host, update);
        return parseKernelInput(kernelToolResultSchema, value);
      } finally { vm.dispose(); }
    },
  };
}
