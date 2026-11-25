// Tauri 外壳经父子私有控制通道代读写系统剪贴板（Rust `clipboard.rs`），Electrobun 仍用原生 Utils。
type Frame = { type?: string; id?: string; ok?: boolean; value?: unknown; message?: string };

// 控制通道单行上限约 3 MB（coda_host::control::controlChannelMaxLineBytes），超长帧会被外壳丢弃，发送前先拦下。
const maxTextBytes = 3 * 1024 * 1024;
const timeoutMs = 5000;

function failure(message: string, status = 503, cause?: unknown) {
  return Object.assign(new Error(message, cause === undefined ? undefined : { cause }), { status });
}

export function clipboardPipe(send: (message: object) => unknown) {
  const pending = new Map<string, ReturnType<typeof Promise.withResolvers<unknown>>>();
  function invoke(op: "readText" | "writeText", payload: object = {}) {
    const id = crypto.randomUUID();
    const call = Promise.withResolvers<unknown>();
    const timer = setTimeout(() => {
      pending.delete(id);
      call.reject(failure("系统剪贴板响应超时"));
    }, timeoutMs);
    pending.set(id, call);
    try { send({ ...payload, type: "clipboard", op, id }); }
    catch (error) { pending.delete(id); call.reject(failure("系统剪贴板通道写入失败", 503, error)); }
    return call.promise.finally(() => clearTimeout(timer));
  }
  return {
    receive(frame: Frame) {
      const call = frame.id ? pending.get(frame.id) : undefined;
      if (!call) return;
      pending.delete(frame.id!);
      if (frame.ok) call.resolve(frame.value);
      else call.reject(failure("系统剪贴板操作失败", 503, frame.message));
    },
    close() {
      for (const call of pending.values()) call.reject(failure("系统剪贴板通道已关闭"));
      pending.clear();
    },
    async readText(): Promise<string | null> {
      const value = await invoke("readText");
      return typeof value === "string" ? value : null;
    },
    async writeText(text: string): Promise<void> {
      if (Buffer.byteLength(JSON.stringify(text)) > maxTextBytes) throw failure("复制内容过大", 413);
      await invoke("writeText", { text });
    },
  };
}
