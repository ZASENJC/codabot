import type { HarnessRemoteInputOrigin } from "@coda/contracts/harnessRemote";
import { errorCode, sendInput } from "./remoteApi";

type Chunk = { origin: HarnessRemoteInputOrigin; encoding: "utf8" | "binary"; data: string };

const retryDelaysMs = [150, 400, 1000];
const fatalCodes = new Set(["TERMINAL_ENDED", "TERMINAL_NOT_FOUND", "NOT_CONNECTED"]);

// 按数据形态判定来源：焦点上报与鼠标上报不是真人击键；粘贴由调用方标记。
export function classifyOrigin(data: string, pasting: boolean): HarnessRemoteInputOrigin {
  if (pasting) return "paste";
  if (data === "\x1b[I" || data === "\x1b[O") return "focus";
  if (data.startsWith("\x1b[<") || data.startsWith("\x1b[M")) return "mouse";
  return "key";
}

// 单终端输入队列：任一时刻最多一个在途请求，排队期间的同类输入合并；`inputSeq` 单调递增，重试沿用同一序号由服务端去重。
export function createInputQueue(terminalId: string, onFailure: (message: string) => void) {
  const queue: Chunk[] = [];
  let inFlight = false;
  // 以毫秒时间戳 ×1000 起算：视图重挂或页面重载后仍单调递增，不会被服务端当作旧序号丢弃（仍在 2^53 内）。
  let inputSeq = Date.now() * 1000;
  let closed = false;

  function takeNext(): Chunk {
    const first = queue.shift() as Chunk;
    while (queue[0] && queue[0].origin === first.origin && queue[0].encoding === first.encoding) {
      first.data += (queue.shift() as Chunk).data;
    }
    return first;
  }

  async function deliver(chunk: Chunk, seq: number) {
    for (let attempt = 0; ; attempt += 1) {
      try {
        await sendInput(terminalId, { inputSeq: seq, origin: chunk.origin, encoding: chunk.encoding, data: chunk.data });
        return;
      } catch (error) {
        if (closed || fatalCodes.has(errorCode(error)) || attempt >= retryDelaysMs.length) throw error;
        await new Promise(resolve => setTimeout(resolve, retryDelaysMs[attempt]));
      }
    }
  }

  async function drain() {
    if (inFlight) return;
    inFlight = true;
    try {
      while (queue.length && !closed) {
        try {
          await deliver(takeNext(), ++inputSeq);
        } catch (error) {
          queue.length = 0;
          if (!closed) onFailure(error instanceof Error ? error.message : "输入发送失败");
        }
      }
    } finally {
      inFlight = false;
    }
  }

  return {
    push(origin: HarnessRemoteInputOrigin, encoding: "utf8" | "binary", data: string) {
      if (closed || !data) return;
      queue.push({ origin, encoding, data });
      void drain();
    },
    close() {
      closed = true;
      queue.length = 0;
    },
  };
}
