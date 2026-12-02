import rawDefaultSystemPrompt from "../data/workPrompt.json";

// Work 内置 Agent 的系统提示词：全英文、不含工具列表与日期等可变信息，整个会话保持不变以便命中提示词缓存。
export const defaultSystemPrompt: string = rawDefaultSystemPrompt;
