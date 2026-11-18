import type { AssistantMessage, Context } from "@earendil-works/pi-ai";
import { modelThinkingLevels, type ThinkingLevel } from "@coda/contracts/modelReasoning";
import { desktopAiModel, findDesktopAiModel, readDesktopProject, streamDesktopAi } from "@/utils/desktop/ai";

// 开场白、意图复核、记忆整理等一次性辅助请求优先用的思考档位，按从低到高取模型支持的第一档。
const helperThinkingPreference: readonly ThinkingLevel[] = ["minimal", "low"];

// 不带档位时，部分思考型模型（如经 xpeach 的 Gemini 4）会按上游默认深度推理，短任务也可能把输出上限全部耗在推理上、正文为空；
// 实测同一开场白请求不带档位或 none 时推理 4093/4096 token 仍未完成，low 时 6 秒完成。只声明 ["off"] 的模型不带档位。
async function helperThinkingLevel(directory: string, modelId: string, signal?: AbortSignal) {
  try {
    const selected = await findDesktopAiModel(await readDesktopProject(directory), modelId, signal);
    if (!selected) return undefined;
    const levels = modelThinkingLevels(selected.reasoningLevels);
    return helperThinkingPreference.find(level => levels.includes(level));
  } catch {
    // ACT: 目录读取失败时不带档位照常请求，实际错误由 streamDesktopAi 内的目录校验报告。
    return undefined;
  }
}

// 只有上游明确拒绝（4xx）时才去掉档位重试一次，避免不接受推理参数的模型因此不可用；超时、中止和其他失败不重试。
function rejectedByUpstream(message: AssistantMessage) {
  return message.stopReason === "error" && Boolean(message.errorMessage?.startsWith("上游拒绝（HTTP 4"));
}

// 一次性调用所选模型并返回完整消息；onDelta 收到正文增量（重试时只会收到成功那一次的增量，失败的拒绝请求没有正文）。
export async function runDesktopHelperAi(
  directory: string,
  modelId: string,
  context: Context,
  options: { signal: AbortSignal; maxTokens: number },
  onDelta?: (delta: string) => void,
) {
  const model = desktopAiModel({ modelId, label: modelId, contextWindow: 0, maxOutputTokens: 0 });
  const attempt = async (reasoning: ThinkingLevel | undefined) => {
    const stream = streamDesktopAi(directory, model, context, options, reasoning);
    for await (const event of stream) if (event.type === "text_delta") onDelta?.(event.delta);
    return stream.result();
  };
  const reasoning = await helperThinkingLevel(directory, modelId, options.signal);
  const message = await attempt(reasoning);
  if (!reasoning || !rejectedByUpstream(message) || options.signal.aborted) return message;
  return attempt(undefined);
}
