import { buildIntentReview, parseIntentReview, type IntentCall } from "@coda/bot";
import { getToolResultText } from "@/agent";
import { desktopAiModel, streamDesktopAi } from "@/utils/desktop/ai";

// 意图复核最多等这么久，超时按需要授权处理。
const timeout = 20000;

// 用本轮对话的模型复核一次：主人的原话是否已经明确要求了这次调用。任何失败都返回 false（照常弹授权卡或拒绝），不吞掉执行本身的错误。
export async function judgeOwnerIntent(home: string, modelId: string, owner: readonly string[], call: IntentCall, signal?: AbortSignal) {
  const limit = AbortSignal.any([AbortSignal.timeout(timeout), ...(signal ? [signal] : [])]);
  try {
    // 模型是否存在、能否流式由 fetchDesktopAi 统一校验，校验失败按 error 结束，同样退回授权卡；这里不先查一遍目录。
    const { systemPrompt, prompt } = buildIntentReview(owner, call);
    const message = await streamDesktopAi(home, desktopAiModel({ modelId, label: modelId, contextWindow: 0, maxOutputTokens: 0 }), {
      systemPrompt, messages: [{ role: "user", content: prompt, timestamp: Date.now() }],
    }, { signal: limit, maxTokens: 200 }).result();
    if (message.stopReason === "error" || message.stopReason === "aborted") return false;
    return parseIntentReview(getToolResultText(message.content.filter(part => part.type === "text")));
  } catch {
    // ACT: 复核只是少弹卡的捷径，失败时退回授权卡，由主人决定；本轮被取消时后续的 question.ask 会照常抛出。
    return false;
  }
}
