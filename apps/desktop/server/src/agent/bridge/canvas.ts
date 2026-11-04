import { z } from "zod";
import { canvasOperations } from "@coda/tool-canvas/runtime";
import type { CanvasInfo, CanvasContext } from "@coda/tools-scaffold/runtime";
import { asrRequestSchema } from "@coda/tools-scaffold/runtime";
import type { AgentEvent } from "@coda/contracts/agent/types";

type CanvasResult = { result?: unknown; error?: string };
type PendingCall = { cwd: string; finish(response: CanvasResult): void };

// 页面随对话请求提交的当前工作台及其节点函数。
export const canvasInfoSchema = z.strictObject({
  id: z.string().min(1).max(256),
  tools: z.array(z.strictObject({
    nodeId: z.string().min(1).max(256),
    name: z.string().max(101).regex(/^node:[a-z][a-zA-Z0-9]*$/),
    nodeLabel: z.string().max(200).optional(),
    description: z.string().max(4000),
    parameters: z.record(z.string(), z.json()).refine(value => value.type === "object", "函数参数必须是 object JSON Schema"),
  })).max(1000),
});

// ACT: 回传仅在当前 Server 进程存活期间有效；多进程部署需共享请求通道。
const pendingCalls = new Map<string, PendingCall>();

export function createCanvasContext(cwd: string, canvas: CanvasInfo, send: (event: Extract<AgentEvent, { type: "canvasCall" }>) => void) {
  const activeCalls = new Set<string>();
  let queue = Promise.resolve();
  let disposed = false;
  const context: CanvasContext = {
    ...canvas,
    async call(request, signal) {
      // 前端顺序执行工作台变更；轮到当前调用再发送和计时，避免排队消耗执行超时。
      const pending = queue.then(() => {
        if (disposed) throw new Error("工作台调用所属对话已结束");
        signal?.throwIfAborted();
        const schema = request.name === "transcribeAudio" ? asrRequestSchema : canvasOperations.find(item => item.name === request.name)?.parameters;
        if (!schema) throw new Error("工作台操作不存在");
        const args = schema.parse(request.args);
        const callId = crypto.randomUUID();
        return new Promise((resolve, reject) => {
          const finish = ({ result, error }: CanvasResult) => {
            if (!pendingCalls.delete(callId)) return;
            activeCalls.delete(callId);
            clearTimeout(timer);
            signal?.removeEventListener("abort", abort);
            if (error !== undefined) reject(new Error(error || "工作台调用失败"));
            else resolve(result);
          };
          const abort = () => finish({ error: "工作台调用已取消" });
          // ACT: 音频按实际时长播放，转写由浏览器检测停滞与收尾超时，仍接受本轮取消。
          const timer = request.name === "transcribeAudio" ? undefined : setTimeout(() => finish({ error: "工作台调用超时，请确认工作台仍然打开" }), 120000);
          pendingCalls.set(callId, { cwd, finish });
          activeCalls.add(callId);
          signal?.addEventListener("abort", abort, { once: true });
          try { send({ type: "canvasCall", callId, name: request.name, args }); }
          catch (error) { finish({ error: (error instanceof Error ? error.message : "") || "发送工作台调用失败" }); }
        });
      });
      queue = pending.then(() => {}, () => {});
      return pending;
    },
  };
  return {
    context,
    dispose() {
      disposed = true;
      for (const callId of activeCalls) pendingCalls.get(callId)?.finish({ error: "工作台调用所属对话已结束" });
    },
  };
}

export function finishCanvasCall(cwd: string, callId: string, response: CanvasResult) {
  const pending = pendingCalls.get(callId);
  // 超时、取消或完成后仍可能收到回传，幂等忽略，避免中断整轮对话。
  if (!pending) return;
  if (pending.cwd !== cwd) throw Object.assign(new Error("工作台调用不存在或已结束"), { status: 404 });
  pending.finish(response);
}
