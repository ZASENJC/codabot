import { z } from "zod";
import type { ToolDefinition } from "@earendil-works/pi-coding-agent";
import { harnessTools } from "@coda/bot";
import { canvasOperations, canvasSchemas, type CanvasOperationName } from "@coda/tool-canvas/runtime";
import type { AgentEvent } from "@coda/contracts/agent/types";
import { getKnownProjects } from "@/utils/workspace/projects";

type WorkbenchResult = { result?: unknown; error?: string };
export type WorkbenchBridge = { call(directory: string, name: string, args: Record<string, unknown>, signal?: AbortSignal): Promise<unknown> };

// ACT: 回传只在当前 Server 进程内有效，与 Work 的工作台回传一致；多进程部署需共享请求通道。
const pendingCalls = new Map<string, (response: WorkbenchResult) => void>();
const callTimeout = 120000;

// Coda 本轮对话的工作台通道：调用随对话流发给发起这轮对话的页面，由页面在后台的 Work 工作台执行后回传。
// 页面顺序执行工作台变更，这里也逐条发送，轮到时才开始计时。
export function createWorkbenchBridge(send: (event: Extract<AgentEvent, { type: "workbenchCall" }>) => void) {
  const activeCalls = new Set<string>();
  let queue = Promise.resolve();
  let disposed = false;
  const bridge: WorkbenchBridge = {
    call(directory, name, args, signal) {
      const pending = queue.then(() => new Promise<unknown>((resolve, reject) => {
        if (disposed) throw new Error("这轮对话已结束，工作台调用已停止");
        signal?.throwIfAborted();
        const callId = crypto.randomUUID();
        const finish = ({ result, error }: WorkbenchResult) => {
          if (!pendingCalls.delete(callId)) return;
          activeCalls.delete(callId);
          clearTimeout(timer);
          signal?.removeEventListener("abort", abort);
          if (error !== undefined) reject(new Error(error || "工作台调用失败"));
          else resolve(result);
        };
        const abort = () => finish({ error: "工作台调用已取消" });
        const timer = setTimeout(() => finish({ error: "工作台调用超时，请确认 Coda Bot 仍然打开" }), callTimeout);
        pendingCalls.set(callId, finish);
        activeCalls.add(callId);
        signal?.addEventListener("abort", abort, { once: true });
        try { send({ type: "workbenchCall", callId, directory, name, args }); }
        catch (error) { finish({ error: (error instanceof Error ? error.message : "") || "发送工作台调用失败" }); }
      }));
      queue = pending.then(() => {}, () => {});
      return pending;
    },
  };
  return {
    bridge,
    dispose() {
      disposed = true;
      for (const callId of activeCalls) pendingCalls.get(callId)?.({ error: "这轮对话已结束，工作台调用已停止" });
    },
  };
}

// 超时、取消或完成后仍可能收到回传，幂等忽略，不中断整轮对话。
export function finishWorkbenchCall(callId: string, response: WorkbenchResult) {
  pendingCalls.get(callId)?.(response);
}

const operationNames = canvasOperations.map(item => item.name) as [CanvasOperationName, ...CanvasOperationName[]];
const workbenchSchema = z.strictObject({
  directory: z.string().min(1).max(4096).describe("Absolute path of the target project, from listProjects directory"),
  operation: z.enum(operationNames).describe("Workbench operation name"),
  args: z.record(z.string(), z.unknown()).default({}).describe("Arguments for the operation, per the schemas below"),
});

type WorkbenchOptions = { resolveDirectory(directory: string): Promise<string>; bridge: WorkbenchBridge };

// 工作台与文档共用请求授权和最近工程边界，执行目标始终是发起本轮对话的页面。
export async function callWorkbench(options: WorkbenchOptions, requested: string, name: string, args: Record<string, unknown>, signal?: AbortSignal) {
  const directory = await options.resolveDirectory(requested);
  if (!getKnownProjects().some(project => project.directory === directory)) throw new Error("只能操作最近打开过的工程，请先用 listProjects 确认目录");
  return options.bridge.call(directory, name, args, signal);
}

// 在后台的 Work 工作台里操作最近工程；参数按工作台操作的 schema 校验。
export function createWorkbenchTool(options: WorkbenchOptions): ToolDefinition {
  const operations = canvasOperations.map(item => `- ${item.name} (${item.label}): ${item.description}\n  args schema: ${JSON.stringify(z.toJSONSchema(item.parameters, { io: "input", target: "draft-07" }))}`).join("\n");
  return {
    name: harnessTools.workbench,
    label: "Work 工作台",
    description: `Open a recent Work project in the background and operate its active workbench. Operations:\n${operations}`,
    promptSnippet: "Create in a Work project's workbench.",
    parameters: z.toJSONSchema(workbenchSchema, { io: "input", target: "draft-07" }),
    async execute(_id, params, signal) {
      const { directory, operation, args } = workbenchSchema.parse(params);
      const parsed = canvasSchemas[operation].parse(args) as Record<string, unknown>;
      const result = await callWorkbench(options, directory, operation, parsed, signal);
      return { content: [{ type: "text" as const, text: JSON.stringify(result ?? null) }], details: result ?? null };
    },
  };
}
