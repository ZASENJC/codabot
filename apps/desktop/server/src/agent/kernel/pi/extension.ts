import type { HostPromptContext } from "@coda/agent-kernel";
import { convertToLlm, serializeConversation, type ExtensionFactory } from "@earendil-works/pi-coding-agent";
import { compactionPrompt, compactionSystemPrompt, formatRuntimeContext, lastSnapshot, runtimeContextType, type ContextMessage } from "@/agent/runtime/codaExtension";

const isSnapshot = (message: ContextMessage) => message.role === "custom" && message.customType === runtimeContextType;

export function createCodaExtension(options: HostPromptContext): ExtensionFactory {
  return pi => {
    function currentSections() {
      try { return options.runtimeContext().map(text => text.trim()).filter(Boolean); }
      catch (error) {
        console.error("生成会话信息失败，已清空本次请求的快照", error);
        return [];
      }
    }
    pi.on("before_agent_start", async (_event, ctx) => {
      const systemPrompt = options.systemPrompt();
      const sections = currentSections();
      const body = sections.join("\n\n");
      const previous = lastSnapshot(ctx.sessionManager.buildSessionProjection().messages as ContextMessage[]);
      if (previous ? previous.body === body : !body) return { systemPrompt };
      return {
        systemPrompt,
        message: { customType: runtimeContextType, content: formatRuntimeContext(sections, Boolean(previous)), display: false, details: { body } },
      };
    });
    // 运行中的工具可切换工作区、群成员或插件。下一次请求投影最新快照，下一轮开始时再写入会话。
    pi.on("context", async event => {
      const messages = event.messages;
      const sections = currentSections();
      const body = sections.join("\n\n");
      const last = messages.findLastIndex(isSnapshot);
      const previous = lastSnapshot(messages);
      const changed = previous ? previous.body !== body : Boolean(body);
      if (!changed && messages.findIndex(isSnapshot) === last) return;
      const snapshot = {
        role: "custom" as const, customType: runtimeContextType, display: false, timestamp: Date.now(),
        content: formatRuntimeContext(sections, Boolean(previous)), details: { body },
      };
      if (last < 0) return { messages: [...messages, snapshot] };
      return { messages: messages.flatMap((item, index) =>
        index === last ? [changed ? snapshot : item] : isSnapshot(item) ? [] : [item]) };
    });
    const summarize = options.summarize;
    if (!summarize) return;
    pi.on("session_before_compact", async event => {
      try {
        const preparation = event.preparation;
        const messages = [...preparation.messagesToSummarize, ...(preparation.isSplitTurn ? preparation.turnPrefixMessages : [])].filter(message => !isSnapshot(message));
        const { text, usage } = await summarize({
          systemPrompt: compactionSystemPrompt,
          prompt: compactionPrompt(serializeConversation(convertToLlm(messages)), {
            previousSummary: preparation.previousSummary, hasTurnPrefix: preparation.isSplitTurn && preparation.turnPrefixMessages.length > 0,
          }, event.customInstructions),
          signal: event.signal,
        });
        const summary = text.trim();
        if (!summary) throw new Error("压缩摘要为空");
        return { compaction: {
          summary, firstKeptEntryId: preparation.firstKeptEntryId, tokensBefore: preparation.tokensBefore,
          ...(usage ? { usage } : {}),
        } };
      } catch (error) {
        // SDK 会吞掉钩子的异常并用未经脱敏的原历史重试。显式取消才能保留原历史且不派发第二次。
        console.warn("会话摘要未完成，保留原历史", error instanceof Error ? error.name : "error");
        return { cancel: true };
      }
    });
  };
}
