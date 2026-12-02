// pi-ai 1.5.0 十二张官方聊天模型表的精确 ID 与有效字段；来源与 MIT 许可见 productFamily.md §7.4。
import type { ThinkingLevel } from "./modelReasoning.ts";
import rawModelGroups from "../data/models.json";

export type OpenAiWireProtocol = "openai-completions" | "openai-responses";
type ModelGroup = [contextWindow: number, maxOutputTokens: number, levels: ThinkingLevel[], protocol: OpenAiWireProtocol | null, ids: string[]];
export const modelGroups: ModelGroup[] = rawModelGroups as ModelGroup[];
