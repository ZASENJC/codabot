import { readFile } from "@coda/file";
import { readHistoryRows } from "@/agent/kernel/historyRows";
import { memoryHistory } from "@/agent/kernel/history";
import { stripThinkingChain } from "@coda/bot";
import type { CanvasContext } from "@coda/tools-scaffold/runtime";
import type { AgentEvent } from "@coda/contracts/agent/types";
import { run } from "@/agent/runtime";
import { createAgentConversation, getToolResultText, trackAgentEvent, updateSubAgent } from "@/agent/runtime/sessions";
import { addUsage, emptyUsage, type SubAgentResult } from "@/agent/runtime/subAgent";
import { createCanvasContext } from "@/agent/bridge/canvas";
import { createQuestionContext } from "@/agent/bridge/question";
import { resolveWorkspacePath } from "@/utils/workspace/files";
import { translateError, translateMessage } from "@/lib/i18n";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";

// 外部调用方（MCP、bot）等待一轮完成，取回会话文件与最终回复正文（不含已被后续工具步骤取代的中间过渡文本）；事件另行转给 onEvent。
export async function runAgentForReply(options: Parameters<typeof run>[0], onEvent?: (event: AgentEvent) => void) {
  const ordered: ({ kind: "text"; blockId: string; text: string } | { kind: "tool"; id: string })[] = [];
  const emittedStepPrefixes = new Set<string>();
  const emittedStatuses = new Set<string>();
  let sessionFile = options.sessionFile;
  await run(options, event => {
    if (event.type === "session") sessionFile = event.file;
    if (event.type === "statusReply") {
      emittedStatuses.add(event.content.trim());
      if (event.stepBlockPrefix) emittedStepPrefixes.add(event.stepBlockPrefix);
    }
    if (event.type === "text") {
      const existing = ordered.find((item): item is { kind: "text"; blockId: string; text: string } => item.kind === "text" && item.blockId === event.blockId);
      const nextText = event.content ?? (existing?.text ?? "") + (event.delta ?? "");
      if (existing) existing.text = nextText;
      else ordered.push({ kind: "text", blockId: event.blockId, text: nextText });
    } else if (event.type === "tool") {
      if (!ordered.some(item => item.kind === "tool" && item.id === event.blockId)) {
        ordered.push({ kind: "tool", id: event.blockId });
      }
    }
    onEvent?.(event);
  });
  const isEmittedStep = (blockId: string) => [...emittedStepPrefixes].some(prefix => blockId.startsWith(prefix));
  const lastToolIdx = ordered.findLastIndex(item => item.kind === "tool");
  const afterLastTool = ordered
    .slice(lastToolIdx + 1)
    .flatMap(item => {
      if (item.kind !== "text") return [];
      const cleaned = stripThinkingChain(item.text);
      return cleaned ? [{ ...item, text: cleaned }] : [];
    });
  if (afterLastTool.length > 0) {
    return { sessionFile, text: afterLastTool.map(item => item.text).join("\n") };
  }
  for (let i = ordered.length - 1; i >= 0; i--) {
    const item = ordered[i]!;
    if (item.kind !== "text" || isEmittedStep(item.blockId)) continue;
    const cleaned = stripThinkingChain(item.text);
    if (cleaned && !emittedStatuses.has(cleaned)) {
      return { sessionFile, text: cleaned };
    }
  }
  return { sessionFile, text: "" };
}

export async function runDelegatedAgent(options: {
  cwd: string; parentFile: string; name: string; task: string;
  providerId: string; modelId: string; thinkingLevel?: ThinkingLevel; localClient: boolean; restricted?: boolean;
  canvas?: CanvasContext; signal?: AbortSignal; send: (event: AgentEvent) => void; onProgress?: (text: string) => void;
}) {
  const { cwd, parentFile, name, task, providerId, modelId, thinkingLevel, canvas, localClient, restricted = false, signal, onProgress } = options;
  const child = await createAgentConversation(cwd, { parentFile, name, task, providerId, modelId, thinkingLevel });
  const agent = { file: child.file, parentFile, name, task, providerId, modelId, thinkingLevel, status: "running" as const };
  await updateSubAgent(cwd, parentFile, agent);
  const send = (event: AgentEvent) => {
    trackAgentEvent(cwd, child.file, event);
    options.send({ type: "subAgentEvent", file: child.file, event });
    if (event.type === "tool" && event.tool.status === "running") onProgress?.(`正在调用 ${event.tool.name}`);
  };
  const controller = new AbortController();
  const childSignal = signal ? AbortSignal.any([signal, controller.signal]) : controller.signal;
  const bridge = canvas ? createCanvasContext(cwd, canvas, send) : undefined;
  const questions = createQuestionContext(cwd, send, () => controller.abort(), restricted);
  const result: SubAgentResult = { name, status: "running", result: "准备执行" };
  try {
    await run({ prompt: task, cwd, sessionFile: child.file, providerId, modelId, thinkingLevel, localClient, restricted, canvas: bridge?.context, question: questions.context, signal: childSignal, onCancel: () => controller.abort() }, send);
    result.status = childSignal.aborted ? "cancelled" : "completed";
  } catch (error) {
    result.status = childSignal.aborted ? "cancelled" : (error as { code?: string })?.code === "AGENT_LENGTH" ? "limited" : "error";
    result.result = error instanceof Error ? translateError(error) : translateMessage("子任务执行失败");
    if (result.status !== "limited") await updateSubAgent(cwd, parentFile, { ...agent, status: result.status, result: result.result });
    send({ type: "error", message: result.result });
  } finally {
    bridge?.dispose();
    questions.dispose();
    send({ type: "done" });
  }
  const { path } = await resolveWorkspacePath(cwd, `.agent/sessions/${child.file}`);
  const entries = memoryHistory(cwd, readHistoryRows(await readFile(path))).getBranch();
  const usage = emptyUsage();
  for (const entry of entries) {
    if (entry.type === "message" && (entry.message.role === "assistant" || entry.message.role === "toolResult") && entry.message.usage) addUsage(usage, entry.message.usage);
  }
  if (result.status === "completed" || result.status === "limited") {
    const reply = entries.findLast(entry => entry.type === "message" && entry.message.role === "assistant");
    result.result = reply?.type === "message" && reply.message.role === "assistant" ? getToolResultText(reply.message.content.filter(part => part.type === "text")) : "";
    if (reply?.type === "message" && reply.message.role === "assistant" && reply.message.stopReason === "length") result.status = "limited";
  }
  return { result, usage };
}
