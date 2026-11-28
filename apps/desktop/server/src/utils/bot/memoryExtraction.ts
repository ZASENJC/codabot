import { buildMemoryExtraction, parseMemoryExtraction, stripThinkingChain, type MemoryScope } from "@coda/bot";
import { getToolResultText } from "@/agent";
import type { MemoryContext } from "@/agent/tools/memory";
import { runDesktopHelperAi } from "@/utils/desktop/helperAi";
import { addMemory, invalidateMemory, memoryGeneration, searchMemories, updateMemory } from "@/utils/memoryStore";
import { isMemoryEnabled } from "@/utils/personalization";
import { indexMemories } from "@/utils/memoryVector";

// 整理在回复之外的后台进行，最多等这么久。
const timeout = 60000;
const meanings: Record<MemoryScope, string> = {
  owner: "主人的偏好与事实，所有 Coda 都能看到",
  self: "这个 Coda 自己长期负责的事",
  room: "本群的决议与共同约定",
};

// 压缩后用本会话的模型从摘要里整理记忆：只写这一轮可写的作用域，只能改给模型看过的已有条目。
export async function extractMemories(home: string, modelId: string, summary: string, context: MemoryContext) {
  const writable = (Object.entries(context.write) as [MemoryScope, string | undefined][]).filter((item): item is [MemoryScope, string] => Boolean(item[1]));
  if (!writable.length) return;
  const keys = writable.map(([, key]) => key);
  const scopeOf = new Map(writable.map(([scope, key]) => [key, scope]));
  const startedAt = await memoryGeneration();
  const existing = new Map((await Promise.all([searchMemories(keys, summary), searchMemories(keys)])).flat().map(item => [item.id, { id: item.id, scope: scopeOf.get(item.scope)!, content: item.content }]));
  const { systemPrompt, prompt } = buildMemoryExtraction(summary, Object.fromEntries(writable.map(([scope]) => [scope, meanings[scope]])), [...existing.values()]);
  const message = await runDesktopHelperAi(home, modelId, {
    systemPrompt, messages: [{ role: "user", content: prompt, timestamp: Date.now() }],
  }, { signal: AbortSignal.timeout(timeout), maxTokens: 1200 });
  if (message.stopReason === "error" || message.stopReason === "aborted") throw new Error(message.errorMessage || "整理记忆的模型请求失败");
  // 等回复期间主人关了记忆、清空了记忆或删了这个 Coda：放弃这次整理。每次写入在数据库事务内再次核对代数。
  if (!isMemoryEnabled() || await memoryGeneration() !== startedAt) return;
  const write ={ writer: `${context.writer}（压缩时整理）`, speaker: context.speaker, source: context.source };
  for (const operation of parseMemoryExtraction(stripThinkingChain(getToolResultText(message.content.filter(part => part.type === "text"))))) {
    if (operation.op === "add") {
      const key = context.write[operation.scope as MemoryScope];
      if (key) await addMemory({ ...write, scope: key, content: operation.content }, startedAt);
    } else if (existing.has(operation.id)) {
      if (operation.op === "update") await updateMemory(operation.id, keys, { ...write, content: operation.content }, startedAt);
      else await invalidateMemory(operation.id, keys, operation.reason, startedAt);
    }
  }
  indexMemories();
}
