import type { QueuedInput } from "@coda/agent-kernel";
import { parseKernelInput } from "@coda/contracts/kernelEvent";
import { inputResult, inputSchema, kernelCommand, kernelRequest, readReply, type SteeringMessage } from "./control";

type Target = { handle: string; sessionId: string; runId: string };
function encode(input: QueuedInput): SteeringMessage {
  const content = [{ Text: { text: "text" in input ? input.text : input.content } }];
  return parseKernelInput(inputSchema, "text" in input ? { User: { content } } : { Custom: {
    custom_type: input.customType, content, display: input.display, ...(input.details !== undefined ? { details: input.details } : {}),
  } });
}
export function decodeInput(message: SteeringMessage): QueuedInput {
  if ("User" in message) return { text: message.User.content[0].Text.text };
  const { custom_type, display, details, content } = message.Custom;
  return { customType: custom_type, display, content: content[0].Text.text, ...(details !== undefined ? { details } : {}) };
}

export function steeringQueue() {
  let target: Target | undefined;
  let local: SteeringMessage[] = [];
  let tail = Promise.resolve();
  function serial<T>(work: () => Promise<T>): Promise<T> {
    const done = tail.then(work);
    tail = done.then(() => {}, () => {});
    return done;
  }
  function clear(finished: boolean) {
    return serial(async () => {
      const remote = target ? (await readReply(await kernelRequest("clearQueue", { target, finished }), inputResult)).messages : [];
      if (finished) target = undefined;
      const messages = [...remote, ...local];
      local = finished ? messages : [];
      return messages.map(decodeInput);
    });
  }
  return {
    bind(next: Target) {
      return serial(async () => {
        target = next;
        while (local.length) {
          try { await kernelCommand("enqueue", { target, message: local[0] }); }
          catch (cause) {
            // 首次预检可能已经结束本次 run，未确认接收的插话留给恢复后的 run 或最终清队列。
            if (cause instanceof Error && "code" in cause && cause.code === "STEERING_CLOSED") break;
            throw cause;
          }
          local.shift();
        }
      });
    },
    enqueue(input: QueuedInput) {
      const message = encode(input);
      return serial(async () => {
        if (target) await kernelCommand("enqueue", { target, message });
        else {
          if (local.length >= 1024) throw Object.assign(new Error("本轮插话队列已满"), { status: 429 });
          local.push(message);
        }
      });
    },
    pending() {
      return serial(async () => {
        const remote = target ? (await readReply(await kernelRequest("pending", target), inputResult)).messages : [];
        return [...remote, ...local].map(decodeInput);
      });
    },
    clear,
    updateTools(tools: ReturnType<typeof import("./tools").toolDescriptors>) {
      return serial(async () => { if (target) await kernelCommand("setTools", { target, tools }); });
    },
  };
}
