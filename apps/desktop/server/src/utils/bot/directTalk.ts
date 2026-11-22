import { randomUUID } from "node:crypto";
import { dirname, join } from "node:path";
import { SessionManager } from "@earendil-works/pi-coding-agent";
import type { AgentEvent, AgentToolCall } from "@coda/contracts/agent/types";
import { botTools, stripThinkingChain } from "@coda/bot";
import { getActiveAgentSession, hasPendingAgentQuestion, registerAgentSession, type AgentRelay } from "@/agent";
import type { ActiveAgentSession } from "@/agent/runtime/sessions";
import type { BotSummary } from "@/utils/bot/bots";
import { deliverOwnerMessage } from "@/utils/bot/groupBus";
import { isCloudRelayActive } from "@/utils/mobileLink/cloudRelay";
import { withWorkspaceFileLock } from "@/utils/workspace/files";

const maxLength = 8000;
const noUsage = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } };

// append：页面在群聊回复进行中发的单独传话，只插进正在进行的协作；回复已结束时拒绝，不另起一轮。
export type DirectTalk = {
  home: string; group: BotSummary; member: BotSummary; content: string; modelId: string; signal: AbortSignal; append?: boolean;
  runMember(relay: AgentRelay, signal: AbortSignal, onEvent: (event: AgentEvent) => void): Promise<{ text: string }>;
};

// 群聊正在回复、这位成员正在协作时，主人的话直接插进它的回合（或唤醒它的等待），不另起一轮。
// 与回复中追加同样的边界：只接入本机主人发起、可追加的回合；接力与本机回合互不接入。
// 群里另记一条 codaGroupDirect 显示这句话（不进主持的模型上下文）。
async function interjectDirectTalk(active: ActiveAgentSession, group: BotSummary, member: BotSummary, content: string, send: (event: AgentEvent) => void) {
  const busy = () => Object.assign(new Error(`群聊正在回复，${member.name} 不在正在进行的协作里，请等这一轮结束后再单独传话`), { status: 409, code: "EBUSY" });
  if (active.restricted || !active.appendable || active.ending || (active.cloudRelay === true) !== isCloudRelayActive()) throw busy();
  if (hasPendingAgentQuestion(active)) throw Object.assign(new Error("请先回答提问或授权，再单独传话"), { status: 409 });
  if (!(await deliverOwnerMessage(group.file, content, member.file)).length) throw busy();
  active.history.appendCustomEntry("codaGroupDirect", { content, file: member.file, name: member.name, timestamp: new Date().toISOString() });
  send({ type: "accepted" });
}

// 主人在群聊里右键 @ 成员单独传话：不经主持模型，服务端直接交给这一位，保证只有它收到、原话不被改写。
// 记录写成主持调用 messageBot 的同样结构，页面显示、读群聊、删除和之后主持的上下文都不用另做一套。
// ACT: 这一步没有模型用量，记 0；上下文用量要等下一次模型回复才重新校准。
export async function runDirectTalk({ home, group, member, content, modelId, signal, append, runMember }: DirectTalk, send: (event: AgentEvent) => void) {
  if (!group.members?.includes(member.file)) throw Object.assign(new Error("只能单独传话给群里的成员"), { status: 400 });
  if (!content || content.length > maxLength) throw Object.assign(new Error(`单独传话需要 1–${maxLength} 个字`), { status: 400 });
  const path = join(home, ".agent", "sessions", group.file);
  let active = getActiveAgentSession(path);
  // 群聊正在收尾：等它彻底结束，之后按“已结束”返回（页面改为直接单独传话）或开一轮，不撞上收尾。
  if (active?.ending) {
    await active.settled;
    signal.throwIfAborted();
    active = getActiveAgentSession(path);
  }
  if (active) return interjectDirectTalk(active, group, member, content, send);
  if (append) throw Object.assign(new Error("当前回复已结束，请重新发送"), { status: 409, code: "ENDED" });
  const controller = new AbortController();
  const finished = Promise.withResolvers<void>();
  const tools = new Map<string, AgentToolCall>();
  let unregister = () => {};
  try {
    await withWorkspaceFileLock([path], async () => {
      const history = SessionManager.open(path, dirname(path), home);
      unregister = registerAgentSession(path, {
        history, send, tools, entryOffset: history.getEntries().length,
        abort: () => { controller.abort(); return finished.promise; },
        settled: finished.promise,
      });
      const messageId = history.appendMessage({ role: "user", content, timestamp: Date.now() });
      history.appendCustomEntry("codaDirectTalk", { messageId, file: member.file, name: member.name });
      send({ type: "session", file: group.file });
      send({ type: "userMessage", id: messageId, content });

      const id = `direct_${randomUUID().replaceAll("-", "").slice(0, 24)}`;
      const args = { bot: member.file, message: content };
      const details = { bot: member.name, file: member.file, group: true };
      history.appendMessage({
        role: "assistant", content: [{ type: "toolCall", id, name: botTools.message, arguments: args }],
        api: "openai-completions", provider: "newApi", model: modelId, usage: noUsage, stopReason: "toolUse", timestamp: Date.now(),
      });
      const publish = (tool: Omit<AgentToolCall, "id" | "name" | "args">) => {
        const call = { id, name: botTools.message, args, ...tool };
        tools.set(id, call);
        send({ type: "tool", blockId: id, tool: call });
      };
      publish({ status: "running", result: JSON.stringify(details) });

      const memberSignal = AbortSignal.any([signal, controller.signal]);
      let toolId = "";
      let result: string;
      let isError = false;
      try {
        const reply = await runMember({ kind: "group", name: group.name, file: group.file, content, direct: true }, memberSignal, event => {
          if (event.type === "statusReply") {
            const cleaned = stripThinkingChain(event.content).trim();
            if (!cleaned) return;
            const entryId = history.appendCustomEntry("codaStatusReply", {
              replyTo: messageId,
              content: cleaned,
              speaker: member.name,
              speakerFile: member.file,
              timestamp: event.at,
            });
            send({ type: "statusReply", id: entryId, content: cleaned, speaker: member.name, speakerFile: member.file, at: event.at });
            return;
          }
          if (event.type !== "tool" || event.tool.status !== "running" || !event.tool.name || event.tool.id === toolId) return;
          toolId = event.tool.id;
          publish({ status: "running", result: JSON.stringify({ ...details, status: event.tool.name }) });
        });
        if (memberSignal.aborted) throw new Error("已中断");
        result = JSON.stringify({ ...details, reply: reply.text });
      } catch (error) {
        // 成员忙或被停止时结果记成工具错误，显示在这位成员的消息上，会话结构保持完整。
        isError = true;
        result = memberSignal.aborted ? "已中断" : error instanceof Error && error.message ? error.message : "没能传给对方";
      }
      history.appendMessage({ role: "toolResult", toolCallId: id, toolName: botTools.message, content: [{ type: "text", text: result }], isError, timestamp: Date.now() });
      publish({ status: isError ? "error" : "success", result });
    });
  } finally {
    unregister();
    finished.resolve();
  }
}
