import { readFile } from "@coda/file";
import { z } from "zod";
import type { HostHistoryRow } from "@coda/agent-kernel";
import { memoryHistory, recoverHistoryBeforeWrite } from "@/agent/kernel/history";
import { codaHistoryVersion, oldPiHistory, readHistoryRows } from "@/agent/kernel/historyRows";
import { replaceHistoryRows } from "@/agent/kernel/historyStorage";
import { thinkingLevels } from "@coda/contracts/modelReasoning";
import { getActiveAgentSession } from "@/agent/runtime/sessions";
import { resolveWorkspacePath, withWorkspaceFileLock } from "@/utils/workspace/files";
import { botFileSchema } from "./registry";
import { callNativeBot, isNativeBotManaged } from "./botAuthority";

export const botModelConfigSchema = z.object({
  modelId: z.string().trim().min(1).max(1024),
  thinkingLevel: z.enum(thinkingLevels).optional(),
  contextWindow: z.number().int().positive().max(10485760).optional(),
  maxOutputTokens: z.number().int().positive().max(1048576).optional(),
});
export type MemberModelConfig = z.infer<typeof botModelConfigSchema>;

const sessionReasoningSchema = z.object({
  thinkingLevel: z.enum(thinkingLevels).nullable(),
  contextWindow: z.number().int().positive().nullish(),
  maxOutputTokens: z.number().int().positive().nullish(),
});
const sessionEntryMetaSchema = z.object({
  type: z.string().min(1), id: z.string().min(1),
  parentId: z.string().nullable(), timestamp: z.string().min(1),
});
const sessionModelChangeSchema = z.object({
  type: z.literal("model_change"), provider: z.literal("newApi"), modelId: z.string().trim().min(1),
});

async function readStrictSessionEntries(path: string) {
  const raw = await readFile(path).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") throw Object.assign(new Error("这位成员已不在了，请刷新后重试"), { status: 404 });
    throw error;
  });
  let entries: HostHistoryRow[];
  try {
    entries = codaHistoryVersion(raw) === undefined && !oldPiHistory(raw)
      ? raw.toString("utf8").split("\n").filter(line => line.trim()).map(line => JSON.parse(line) as HostHistoryRow)
      : readHistoryRows(raw);
  } catch (error) {
    if (error instanceof SyntaxError) throw Object.assign(new Error("成员会话文件损坏，请检查后重试"), { status: 400 });
    throw error;
  }
  if (entries[0]?.type !== "session") throw Object.assign(new Error("成员会话文件无效，请检查后重试"), { status: 400 });
  const knownIds = new Set<string>();
  for (const entry of entries.slice(1)) {
    const parsed = sessionEntryMetaSchema.safeParse(entry);
    if (!parsed.success || knownIds.has(parsed.data.id) || (parsed.data.parentId !== null && !knownIds.has(parsed.data.parentId))) {
      throw Object.assign(new Error("成员会话记录结构损坏，请检查后重试"), { status: 400 });
    }
    knownIds.add(parsed.data.id);
  }
  return { raw, entries };
}

// 主会话当前分支是单聊与群聊交接共用的模型选择来源。
export async function readMemberSessionModel(home: string, file: string): Promise<Partial<MemberModelConfig>> {
  botFileSchema.parse(file);
  const { path } = await resolveWorkspacePath(home, `.agent/sessions/${file}`);
  const active = getActiveAgentSession(path);
  const entries = active
    ? active.history.snapshot()
    : (await readStrictSessionEntries(path)).entries;
  if (entries[0]?.type !== "session") throw Object.assign(new Error("成员会话文件无效，请检查后重试"), { status: 400 });
  const history = memoryHistory(home, entries);
  const branch = history.getBranch();
  const selection = branch.findLast(entry => entry.type === "model_change");
  let modelId: string | undefined;
  if (selection !== undefined) {
    const parsedSelection = sessionModelChangeSchema.safeParse(selection);
    if (!parsedSelection.success) throw Object.assign(new Error("成员会话模型记录损坏，请检查后重试"), { status: 400 });
    modelId = parsedSelection.data.modelId;
  }
  const reasoning = branch.findLast(entry => entry.type === "custom" && entry.customType === "codaReasoning");
  if (reasoning !== undefined) {
    const parsedReasoning = sessionReasoningSchema.safeParse(reasoning.type === "custom" ? reasoning.data : undefined);
    if (!parsedReasoning.success) throw Object.assign(new Error("成员会话推理参数记录损坏，请检查后重试"), { status: 400 });
    return {
      modelId,
      thinkingLevel: parsedReasoning.data.thinkingLevel ?? undefined,
      contextWindow: parsedReasoning.data.contextWindow ?? undefined,
      maxOutputTokens: parsedReasoning.data.maxOutputTokens ?? undefined,
    };
  }
  return { modelId, thinkingLevel: z.enum(thinkingLevels).safeParse(history.selection().thinkingLevel).data };
}

export async function readBotSessionModel(home: string, file: string): Promise<Partial<MemberModelConfig>> {
  return readMemberSessionModel(home, file).catch(() => ({}));
}

export async function saveBotSessionModel(home: string, file: string, input: MemberModelConfig): Promise<MemberModelConfig> {
  botFileSchema.parse(file);
  const config = botModelConfigSchema.parse(input);
  if (isNativeBotManaged()) {
    return callNativeBot<MemberModelConfig>("saveSessionModel", { file, ...config });
  }
  const { path } = await resolveWorkspacePath(home, `.agent/sessions/${file}`);
  if (getActiveAgentSession(path)) throw Object.assign(new Error("请等当前回复结束后再切换模型"), { status: 409 });
  return await withWorkspaceFileLock([path], async () => {
    recoverHistoryBeforeWrite(home, path);
    const { raw, entries } = await readStrictSessionEntries(path);
    const history = memoryHistory(home, structuredClone(entries));
    history.appendModelChange("newApi", config.modelId);
    history.appendCustomEntry("codaReasoning", {
      thinkingLevel: config.thinkingLevel ?? null,
      contextWindow: config.contextWindow ?? null,
      maxOutputTokens: config.maxOutputTokens ?? null,
    });
    // ACT: SDK 在空会话中只保留内存条目；原子保存完整快照，也保留非当前分支的全部历史。
    const added = history.getEntries().slice(entries.length - 1);
    replaceHistoryRows(path, raw, entries, [...entries, ...added], home);
    return config;
  });
}
