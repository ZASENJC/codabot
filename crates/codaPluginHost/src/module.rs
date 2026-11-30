use rquickjs::{
    Ctx, Error, Module, Result,
    loader::{ImportAttributes, Loader, Resolver},
    module::Declared,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub const hostModule: &str = r#"
const hostExports = globalThis.__codaHostExports;
delete globalThis.__codaHostExports;
export const call = hostExports.call;
export const events = hostExports.events;
"#;

pub const bootstrapScript: &str = r#"
(() => {
  const enqueue = globalThis.__codaEnqueue;
  const base64Bytes = globalThis.__codaBase64Bytes;
  const decodeBytes = globalThis.__codaDecodeBytes;
  const isAborted = globalThis.__codaIsAborted;
  for (const key of ["__codaEnqueue", "__codaBase64Bytes", "__codaDecodeBytes", "__codaIsAborted"]) {
    delete globalThis[key];
  }

  const JSONStringify = JSON.stringify;
  const JSONParse = JSON.parse;
  const PromiseCtor = Promise;
  const ErrorCtor = Error;
  const RangeErrorCtor = RangeError;
  const DateNow = Date.now;
  const ObjectAssign = Object.assign;
  const ObjectCreate = Object.create;
  const ObjectProto = Object.prototype;
  const ObjectGetPrototypeOf = Object.getPrototypeOf;
  const ArrayIsArray = Array.isArray;
  const ArrayBufferCtor = ArrayBuffer;
  const ArrayBufferIsView = ArrayBuffer.isView;
  const Uint8ArrayCtor = Uint8Array;
  const StringCtor = String;
  const NumberIsSafeInteger = Number.isSafeInteger;
  const FunctionCall = Function.prototype.call;
  const SliceBuffer = ArrayBuffer.prototype.slice;

  const makeError = (message, status, code) => {
    const err = ErrorCtor(message);
    if (status !== undefined) err.status = status;
    if (code !== undefined) err.code = code;
    return err;
  };

  class AbortSignal {
    #deadline;
    #runToken;
    #forced;
    constructor(runToken) {
      this.#runToken = runToken;
      this.#forced = false;
    }
    get deadline() {
      return this.#deadline;
    }
    get aborted() {
      if (this.#forced) return true;
      if (this.#runToken !== undefined && (this.#runToken !== activeRun || isAborted())) {
        return true;
      }
      return this.#deadline !== undefined && DateNow() >= this.#deadline;
    }
    throwIfAborted() {
      if (this.aborted) {
        const isTimeout = !this.#forced
          && (this.#runToken === undefined || (this.#runToken === activeRun && !isAborted()))
          && this.#deadline !== undefined
          && DateNow() >= this.#deadline;
        throw makeError(
          isTimeout ? "Timeout" : "Cancelled",
          isTimeout ? 504 : 409,
          isTimeout ? "TIMEOUT" : "CANCELLED"
        );
      }
    }
    static timeout(ms) {
      if (!NumberIsSafeInteger(ms) || ms < 0) throw RangeErrorCtor("Invalid timeout");
      const s = new AbortSignal(undefined);
      s.#deadline = DateNow() + ms;
      return s;
    }
    static any(signals) {
      if (!ArrayIsArray(signals)) throw RangeErrorCtor("Invalid signals");
      let minDeadline;
      let runToken;
      let forced = false;
      for (let i = 0; i < signals.length; i++) {
        const item = signals[i];
        if (!item || typeof item !== "object") continue;
        if (item instanceof AbortSignal) {
          if (item.aborted) forced = true;
          if (item.#runToken !== undefined) runToken = item.#runToken;
          if (item.#deadline !== undefined && (minDeadline === undefined || item.#deadline < minDeadline)) {
            minDeadline = item.#deadline;
          }
        } else {
          if (item.aborted) forced = true;
          if (NumberIsSafeInteger(item.deadline) && (minDeadline === undefined || item.deadline < minDeadline)) {
            minDeadline = item.deadline;
          }
        }
      }
      const combined = new AbortSignal(runToken);
      combined.#deadline = minDeadline;
      combined.#forced = forced;
      return combined;
    }
  }

  class TextDecoder {
    #label;
    constructor(label = "utf-8") {
      this.#label = StringCtor(label);
    }
    get encoding() {
      return this.#label;
    }
    decode(input) {
      if (input === undefined) return "";
      let buffer;
      if (ArrayBufferIsView(input)) {
        buffer = FunctionCall.call(SliceBuffer, input.buffer, input.byteOffset, input.byteOffset + input.byteLength);
      } else if (input instanceof ArrayBufferCtor) {
        buffer = input;
      } else {
        throw makeError("TextDecoder input must be an ArrayBuffer or view", 400, "INVALID_INPUT");
      }
      return decodeBytes(this.#label, buffer);
    }
  }

  globalThis.AbortSignal = AbortSignal;
  globalThis.TextDecoder = TextDecoder;
  Uint8ArrayCtor.fromBase64 = text => new Uint8ArrayCtor(base64Bytes(StringCtor(text)));

  let waiting = ObjectCreate(null);
  let activeCalls = 0;
  let activeEvents = 0;
  let seq = 0;
  let activeRun = 0;
  let hostAllowed = false;
  let pluginRef = null;

  function rpc(kind, method, payloadJson, signal) {
    if (!hostAllowed) {
      return PromiseCtor.reject(makeError("Host capabilities are unavailable", 403, "HOST_UNAVAILABLE"));
    }
    if (signal !== undefined && signal !== null) {
      try {
        if (typeof signal.throwIfAborted === "function") signal.throwIfAborted();
      } catch (e) {
        return PromiseCtor.reject(e);
      }
    }
    const isEvent = kind === "subscribe" || kind === "next";
    const activeSameKind = isEvent ? activeEvents : activeCalls;
    if (activeSameKind >= 4 || seq >= 256) {
      return PromiseCtor.reject(makeError(
        isEvent ? "Too many host event subscriptions" : "Too many host calls",
        429,
        "BUSY"
      ));
    }
    const id = ++seq;
    const runId = activeRun;
    const deadline = signal !== undefined && signal !== null ? signal.deadline : undefined;
    return new PromiseCtor((resolve, reject) => {
      waiting[id] = { resolve, reject, runId, isEvent };
      if (isEvent) activeEvents++;
      else activeCalls++;
      try {
        enqueue(id, kind, method, payloadJson, deadline);
      } catch (e) {
        delete waiting[id];
        if (isEvent) activeEvents--;
        else activeCalls--;
        reject(e);
      }
    });
  }

  const call = (method, input, signal) => {
    if (typeof method !== "string" || method.length === 0) {
      return PromiseCtor.reject(makeError("Invalid host method", 400, "INVALID_INPUT"));
    }
    let payloadJson;
    try {
      payloadJson = JSONStringify(input);
    } catch {
      return PromiseCtor.reject(makeError("Invalid host input", 400, "INVALID_INPUT"));
    }
    if (payloadJson === undefined) {
      return PromiseCtor.reject(makeError("Invalid host input", 400, "INVALID_INPUT"));
    }
    return rpc("call", method, payloadJson, signal);
  };

  async function* events(signal) {
    if (signal === undefined || signal === null || typeof signal.throwIfAborted !== "function") {
      throw makeError("AbortSignal is required", 400, "INVALID_INPUT");
    }
    signal.throwIfAborted();
    const key = await rpc("subscribe", "", "null", signal);
    try {
      while (true) {
        signal.throwIfAborted();
        const item = await rpc("next", "", JSONStringify(key), signal);
        if (item && item.done) return;
        yield item.value;
      }
    } finally {
      try {
        enqueue(0, "unsubscribe", "", JSONStringify(key), undefined);
      } catch {}
    }
  }

  const hostExports = ObjectCreate(null);
  hostExports.call = call;
  hostExports.events = events;
  globalThis.__codaHostExports = hostExports;

  const isPlainObject = value => {
    if (typeof value !== "object" || value === null || ArrayIsArray(value)) return false;
    const proto = ObjectGetPrototypeOf(value);
    return proto === ObjectProto || proto === null;
  };

  const formatError = err => {
    const out = ObjectCreate(null);
    out.ok = false;
    if (err && typeof err === "object") {
      out.error = StringCtor(err.message !== undefined ? err.message : err).slice(0, 512);
      if (NumberIsSafeInteger(err.status)) out.status = err.status;
      if (typeof err.code === "string" && err.code.length > 0) out.code = err.code.slice(0, 64);
    } else {
      out.error = StringCtor(err).slice(0, 512);
    }
    return JSONStringify(out);
  };

  const driver = ObjectCreate(null);

  driver.setPlugin = (plugin, kind = "tool") => {
    if (typeof plugin !== "object" || plugin === null) {
      throw makeError("Plugin default export must be an object", 400, "INVALID_PLUGIN");
    }
    if (kind === "module") {
      if (typeof plugin.dispatch !== "function" || (typeof plugin.view !== "string" && typeof plugin.view !== "function")) {
        throw makeError("Module default export must provide view and dispatch", 400, "INVALID_PLUGIN");
      }
    } else if (typeof plugin.createTools !== "function") {
      throw makeError("Plugin default export must provide createTools", 400, "INVALID_PLUGIN");
    }
    pluginRef = plugin;
  };

  driver.validate = configJson => {
    const config = JSONParse(configJson);
    const out = typeof pluginRef.validateConfig === "function"
      ? pluginRef.validateConfig(config)
      : config;
    if (!isPlainObject(out)) {
      throw makeError("validateConfig must return a plain object", 400, "INVALID_INPUT");
    }
    const text = JSONStringify(out);
    if (text === undefined) {
      throw makeError("validateConfig returned non-JSON value", 400, "INVALID_INPUT");
    }
    return text;
  };

  driver.describe = configJson => {
    activeRun++;
    hostAllowed = false;
    seq = 0;
    activeCalls = 0;
    activeEvents = 0;
    waiting = ObjectCreate(null);
    return (async () => {
      try {
        const config = JSONParse(configJson);
        const tools = await pluginRef.createTools({ config });
        if (!ArrayIsArray(tools)) {
          return JSONStringify({ ok: false, status: 400, code: "INVALID_INPUT", error: "createTools must return an array" });
        }
        if (tools.length > 64) {
          return JSONStringify({ ok: false, status: 400, code: "INVALID_INPUT", error: "Too many tools" });
        }
        const list = [];
        for (let i = 0; i < tools.length; i++) {
          const t = tools[i];
          if (!t || typeof t !== "object") {
            return JSONStringify({ ok: false, status: 400, code: "INVALID_INPUT", error: "Invalid tool entry" });
          }
          list.push({ name: t.name, description: t.description, parameters: t.parameters });
        }
        const payload = JSONStringify({ ok: true, value: list });
        if (payload === undefined) {
          return JSONStringify({ ok: false, status: 400, code: "INVALID_INPUT", error: "Tool descriptors are not JSON" });
        }
        return payload;
      } catch (e) {
        return formatError(e);
      }
    })();
  };

  driver.execute = (configJson, toolName, argsJson, callId) => {
    const runToken = ++activeRun;
    hostAllowed = true;
    seq = 0;
    activeCalls = 0;
    activeEvents = 0;
    waiting = ObjectCreate(null);
    const execSignal = new AbortSignal(runToken);
    const update = value => {
      if (runToken !== activeRun || !hostAllowed) {
        throw makeError("Stale tool update callback", 409, "CANCELLED");
      }
      if (seq >= 256) {
        throw makeError("Too many host calls", 429, "BUSY");
      }
      const data = JSONStringify(value);
      if (data === undefined) {
        throw makeError("Invalid tool update", 400, "INVALID_INPUT");
      }
      enqueue(++seq, "update", "", data, undefined);
    };
    return (async () => {
      try {
        const config = JSONParse(configJson);
        const args = JSONParse(argsJson);
        const tools = await pluginRef.createTools({ config });
        if (!ArrayIsArray(tools)) {
          return JSONStringify({ ok: false, status: 400, code: "INVALID_INPUT", error: "createTools must return an array" });
        }
        let found = null;
        for (let i = 0; i < tools.length; i++) {
          const item = tools[i];
          if (item && typeof item === "object" && item.name === toolName) {
            found = item;
            break;
          }
        }
        if (!found || typeof found.execute !== "function") {
          return JSONStringify({ ok: false, status: 404, code: "TOOL_NOT_FOUND", error: "Tool not found" });
        }
        const value = await found.execute(args, execSignal, { callId, update });
        const payload = JSONStringify({ ok: true, value });
        if (payload === undefined) {
          return JSONStringify({ ok: false, status: 400, code: "INVALID_INPUT", error: "Tool result is not JSON" });
        }
        return payload;
      } catch (e) {
        return formatError(e);
      }
    })();
  };

  driver.manage = (configJson, configRevision, action, inputJson, callId) => {
    const runToken = ++activeRun;
    hostAllowed = true;
    seq = 0;
    activeCalls = 0;
    activeEvents = 0;
    waiting = ObjectCreate(null);
    const execSignal = new AbortSignal(runToken);
    return (async () => {
      try {
        if (typeof pluginRef.manage !== "function") {
          return JSONStringify({ ok: false, status: 400, code: "MANAGE_UNSUPPORTED", error: "工具不支持管理操作" });
        }
        const config = JSONParse(configJson);
        const input = JSONParse(inputJson);
        const value = await pluginRef.manage(action, input, execSignal, { config, configRevision, callId });
        const normalized = value === undefined ? null : value;
        const payload = JSONStringify({ ok: true, value: normalized });
        if (payload === undefined) {
          return JSONStringify({ ok: false, status: 400, code: "INVALID_INPUT", error: "Manage result is not JSON" });
        }
        return payload;
      } catch (e) {
        return formatError(e);
      }
    })();
  };

  driver.moduleView = () => {
    const runToken = ++activeRun;
    hostAllowed = true;
    seq = 0;
    activeCalls = 0;
    activeEvents = 0;
    waiting = ObjectCreate(null);
    const execSignal = new AbortSignal(runToken);
    return (async () => {
      try {
        const html = typeof pluginRef.view === "function"
          ? await pluginRef.view(execSignal)
          : pluginRef.view;
        if (typeof html !== "string") {
          return JSONStringify({ ok: false, status: 500, code: "INVALID_MODULE", error: "模块视图必须返回字符串" });
        }
        return JSONStringify({ ok: true, value: html });
      } catch (e) {
        return formatError(e);
      }
    })();
  };

  driver.moduleDispatch = (action, inputJson) => {
    const runToken = ++activeRun;
    hostAllowed = true;
    seq = 0;
    activeCalls = 0;
    activeEvents = 0;
    waiting = ObjectCreate(null);
    const execSignal = new AbortSignal(runToken);
    return (async () => {
      try {
        if (typeof pluginRef.dispatch !== "function") {
          return JSONStringify({ ok: false, status: 400, code: "INVALID_MODULE", error: "模块未提供 dispatch 入口" });
        }
        const input = inputJson === "undefined" ? undefined : JSONParse(inputJson);
        const raw = await pluginRef.dispatch(action, input, execSignal);
        const value = raw === undefined ? null : raw;
        const payload = JSONStringify({ ok: true, value });
        if (payload === undefined) {
          return JSONStringify({ ok: false, status: 400, code: "INVALID_INPUT", error: "Module result is not JSON" });
        }
        return payload;
      } catch (e) {
        return formatError(e);
      }
    })();
  };

  driver.deliver = (id, ok, payloadJson) => {
    const task = waiting[id];
    if (!task) return;
    delete waiting[id];
    if (task.isEvent) activeEvents--;
    else activeCalls--;
    if (task.runId !== activeRun) return;
    const parsed = JSONParse(payloadJson);
    if (ok) {
      task.resolve(parsed);
    } else {
      const err = ObjectAssign(ErrorCtor(parsed.message || "Host call failed"), parsed);
      task.reject(err);
    }
  };

  driver.resetRun = () => {
    activeRun++;
    hostAllowed = false;
    seq = 0;
    activeCalls = 0;
    activeEvents = 0;
    // Clear waiting table without triggering rejection microtasks from an ended run.
    waiting = ObjectCreate(null);
  };

  return driver;
})();
"#;

pub struct HostResolver {
    locked: Arc<AtomicBool>,
}

pub struct HostLoader {
    locked: Arc<AtomicBool>,
}

impl HostResolver {
    pub fn new(locked: Arc<AtomicBool>) -> Self {
        Self { locked }
    }
}

impl HostLoader {
    pub fn new(locked: Arc<AtomicBool>) -> Self {
        Self { locked }
    }
}

impl Resolver for HostResolver {
    fn resolve<'js>(
        &mut self,
        _ctx: &Ctx<'js>,
        base: &str,
        name: &str,
        attributes: Option<ImportAttributes<'js>>,
    ) -> Result<String> {
        if !self.locked.load(Ordering::Acquire) && name == "@coda/host" && attributes.is_none() {
            Ok(name.into())
        } else {
            Err(Error::new_resolving_message(
                base,
                name,
                "Only static @coda/host may be imported",
            ))
        }
    }
}

impl Loader for HostLoader {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        attributes: Option<ImportAttributes<'js>>,
    ) -> Result<Module<'js, Declared>> {
        if self.locked.load(Ordering::Acquire) || name != "@coda/host" || attributes.is_some() {
            return Err(Error::new_loading_message(name, "Module is not allowed"));
        }
        Module::declare(ctx.clone(), name, hostModule)
    }
}
