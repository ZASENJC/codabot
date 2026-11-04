import { z } from "zod";
import { musicOperations, stemNames } from "./operations";
import type { MusicDraft, MusicInput, MusicModelCapabilities } from "./types";

const operationSchema = z.enum(musicOperations.map((item) => item.op) as [string, ...string[]]);
const sourceSchema = z.discriminatedUnion("kind", [
  z.object({ kind: z.literal("work"), taskId: z.string().trim().min(1), clip: z.number().int().nonnegative() }).strict(),
  z.object({ kind: z.literal("upload"), uploadId: z.string().trim().min(1) }).strict()
]);
const fields = {
  mode: z.enum(["simple", "custom"]).optional(),
  prompt: z.string().optional(), title: z.string().optional(), style: z.string().optional(),
  lyrics: z.string().optional(), fullLyrics: z.string().optional(), instrumental: z.boolean().optional(),
  negativeTags: z.string().optional(), vocalGender: z.enum(["m", "f"]).optional(),
  styleWeight: z.number().finite().min(0).max(1).optional(), weirdnessConstraint: z.number().finite().min(0).max(1).optional(),
  audioWeight: z.number().finite().min(0).max(1).optional(), duration: z.number().finite().min(1).max(360).optional(),
  variety: z.union([z.literal(0), z.literal(1), z.literal(2), z.literal(3), z.literal(4)]).optional(),
  continueAt: z.number().finite().nonnegative().optional(), infillStartS: z.number().finite().nonnegative().optional(),
  infillEndS: z.number().finite().nonnegative().optional(), stemName: z.string().optional(),
  soundLoop: z.boolean().optional(), soundTempo: z.number().int().min(1).max(300).optional(), soundKey: z.string().optional(),
  grabLyrics: z.boolean().optional(), backgroundMusic: z.boolean().optional()
};
const fieldNames = Object.keys(fields);
const variantStringSchema = z.string().min(1).refine((value) => value === value.trim() && !/[\u0000-\u001f\u007f]/.test(value), "无效档位字符串");
const baseSchema = z.object({ op: operationSchema, modelId: z.string().trim().min(1), variantId: variantStringSchema.optional(), ...fields, sources: z.array(sourceSchema).optional() }).strict();
export const musicDraftSchema = baseSchema;
export const musicModelCapabilitiesSchema = z.object({
  modelId: z.string().trim().min(1), modelFamily: z.string().trim().min(1),
  operations: z.array(operationSchema).min(1), supportedParams: z.array(z.enum(fieldNames as [string, ...string[]])),
  sources: z.object({ min: z.number().int().nonnegative(), max: z.number().int().nonnegative(), upload: z.boolean(), work: z.boolean() }).strict(),
  durationMax: z.number().finite().min(1).max(360).optional(), durationInteger: z.boolean().optional(),
  customOnly: z.boolean().optional(), instrumentalOnly: z.boolean().optional(),
  continueAt: z.object({ required: z.boolean(), min: z.number().finite().nonnegative(), minExclusive: z.boolean() }).strict().optional(),
  soundKeys: z.array(z.string()).optional(), grabLyrics: z.boolean().optional(),
  promptMax: z.number().int().positive().optional(), titleMax: z.number().int().positive().optional(),
  version: z.string().trim().min(1).optional(), routePreference: z.string().trim().min(1).optional(), simpleMode: z.boolean().optional(),
  variants: z.array(z.object({ id: variantStringSchema, label: variantStringSchema, version: variantStringSchema.optional() }).strict()).min(1).optional(),
  defaultVariantId: variantStringSchema.optional()
}).strict().refine((m) => m.sources.min <= m.sources.max, "无效模型能力")
  .refine((m) => !m.variants || new Set(m.variants.map((variant) => variant.id)).size === m.variants.length, "档位标识重复")
  .refine((m) => m.defaultVariantId === undefined || !!m.variants?.some((variant) => variant.id === m.defaultVariantId), "默认档位不存在");

export function resolveMusicVariant(model: MusicModelCapabilities, variantId?: string): MusicModelCapabilities {
  const m = musicModelCapabilitiesSchema.parse(model) as MusicModelCapabilities;
  if (variantId !== undefined) variantStringSchema.parse(variantId);
  if (!m.variants) {
    if (variantId !== undefined) throw new Error("模型未声明档位");
    return m;
  }
  const variant = m.variants.find((item) => item.id === (variantId ?? m.defaultVariantId ?? m.variants![0]!.id));
  if (!variant) throw new Error("模型不支持所选档位");
  return { ...m, version: variant.version };
}

const sourceBounds = (op: string): [number, number] => op === "mashup" ? [2, 2] : op === "inspire" ? [1, 4] : ["generate", "lyrics", "boost_style", "sounds", "speech"].includes(op) ? [0, 0] : [1, 1];

export const musicInputSchema = baseSchema.superRefine((input, ctx) => {
  const fail = (message: string) => ctx.addIssue({ code: "custom", message });
  const spec = musicOperations.find((item) => item.op === input.op)!;
  const allowed: readonly string[] = [...spec.required, ...spec.optional];
  const values = input as Record<string, unknown>;
  for (const key of fieldNames) {
    if (values[key] !== undefined && !allowed.includes(key)) fail(`操作不支持 ${key}`);
  }
  for (const key of spec.required) {
    const value = values[key];
    if (value === undefined || (typeof value === "string" && !value.trim())) fail(`缺少必填项 ${key}`);
  }
  const simple = input.op === "generate" && input.mode === "simple";
  if (input.op === "generate") {
    if (!input.mode) fail("缺少创作模式");
    if (simple) {
      if (!input.prompt?.trim()) fail("请填写创作灵感");
      for (const key of ["title", "style", "lyrics", "negativeTags", "styleWeight", "weirdnessConstraint", "audioWeight", "variety"]) if (values[key] !== undefined) fail(`简单模式不支持 ${key}`);
    } else {
      if (input.prompt !== undefined) fail("自定义模式不支持 prompt");
      if (!input.title?.trim() || (!input.style?.trim() && !input.lyrics?.trim() && !input.negativeTags?.trim()) || (!input.instrumental && !input.lyrics?.trim())) fail("自定义创作缺少标题、风格或歌词");
    }
  }
  if (input.instrumental) for (const key of ["lyrics", "vocalGender", "audioWeight"]) if (values[key] !== undefined) fail(`纯音乐不支持 ${key}`);
  if (input.op === "inspire" && !input.style?.trim() && !input.lyrics?.trim()) fail("请填写音乐风格或歌词");
  const sources = input.sources ?? [];
  const [min, max] = sourceBounds(input.op);
  if (sources.length < min || sources.length > max) fail("来源数量不符合操作要求");
  if (sources.some((s) => s.kind !== sources[0]?.kind || (input.op === "inspire" && s.kind === "work"))) fail("来源类型不符合操作要求");
  for (const [key, maxLength] of Object.entries({ title: 80, style: 1000, lyrics: 5000, fullLyrics: 5000, negativeTags: 1000, prompt: input.op === "sounds" ? 500 : input.op === "speech" ? 5000 : 3000, stemName: 64 })) {
    const value = values[key];
    if (typeof value === "string" && [...value.trim()].length > maxLength) fail(`${key} 超出长度限制`);
  }
  if (input.op === "replace_section" && input.infillStartS !== undefined && input.infillEndS !== undefined && (input.infillEndS - input.infillStartS < 10 || input.infillEndS - input.infillStartS > 60)) fail("替换片段需为 10–60 秒");
  if (input.op === "stem_extract" && !stemNames.includes(input.stemName as typeof stemNames[number])) fail("无效分轨名称");
});

export function musicInputForModelSchema(model: MusicModelCapabilities) {
  const m = musicModelCapabilitiesSchema.parse(model);
  return musicInputSchema.superRefine((input, ctx) => {
    const fail = (message: string) => ctx.addIssue({ code: "custom", message });
    if (input.modelId !== m.modelId || !m.operations.includes(input.op)) fail("模型不支持此操作");
    if (input.variantId !== undefined && !m.variants?.some((variant) => variant.id === input.variantId)) fail("模型不支持所选档位");
    for (const key of fieldNames) if ((input as Record<string, unknown>)[key] !== undefined && key !== "mode" && !m.supportedParams.includes(key)) fail(`模型不支持 ${key}`);
    if (m.simpleMode === false && input.op === "generate" && input.mode === "simple") fail("当前模型不支持简单模式，请切换到自定义模式");
    if (m.customOnly && (input.op !== "generate" || input.mode !== "custom" || !!input.sources?.length || !input.style?.trim())) fail("模型仅支持无来源的自定义创作且需要风格");
    if (m.customOnly) for (const key of ["negativeTags", "vocalGender", "styleWeight", "weirdnessConstraint", "audioWeight", "variety"]) if ((input as Record<string, unknown>)[key] !== undefined) fail(`模型不支持 ${key}`);
    if (m.instrumentalOnly && input.instrumental !== true) fail("模型仅支持纯音乐");
    const sources = input.sources ?? [];
    if (sources.length < m.sources.min || sources.length > m.sources.max || sources.some((s) => s.kind === "work" ? !m.sources.work : !m.sources.upload)) fail("来源不符合模型能力");
    if (input.duration !== undefined && (input.duration > (m.durationMax ?? 360) || ((m.durationInteger || m.customOnly) && !Number.isInteger(input.duration)))) fail("时长不符合模型限制");
    if (input.op === "extend") {
      const rule = m.continueAt ?? { required: false, min: 0, minExclusive: true };
      const n = input.continueAt;
      if ((n === undefined && rule.required) || (n !== undefined && (rule.minExclusive ? n <= rule.min : n < rule.min))) fail("续写起点不符合模型限制");
    }
    if (input.soundKey !== undefined && !m.soundKeys?.includes(input.soundKey)) fail("调性不符合模型限制");
    if (input.grabLyrics && !m.grabLyrics) fail("模型不支持提取歌词");
    if (input.op === "speech" && ((input.prompt && [...input.prompt].length > (m.promptMax ?? 5000)) || (input.title && [...input.title].length > (m.titleMax ?? 80)))) fail("语音文本超出模型限制");
  });
}

export function pairMusicModels(generate: MusicModelCapabilities, cover: MusicModelCapabilities): boolean {
  const a = musicModelCapabilitiesSchema.parse(generate);
  const b = musicModelCapabilitiesSchema.parse(cover);
  return a.modelFamily === b.modelFamily && a.operations.includes("generate") && b.operations.includes("cover") && !a.instrumentalOnly && !b.instrumentalOnly && !b.customOnly;
}

export function buildMusicInput(draft: MusicDraft, model: MusicModelCapabilities): MusicInput {
  const m = musicModelCapabilitiesSchema.parse(model);
  if (!draft || typeof draft !== "object") throw new Error("无效草稿");
  const raw = draft as unknown as Record<string, unknown>;
  if (Object.keys(raw).some((key) => ["audiourl", "audiourls"].includes(key.replace(/[-_]/g, "").toLowerCase()))) throw new Error("不支持手工音频地址");
  const op = operationSchema.parse(raw.op);
  const spec = musicOperations.find((item) => item.op === op)!;
  const allowed = new Set<string>([...spec.required, ...spec.optional].filter((key) => m.supportedParams.includes(key)));
  const simple = op === "generate" && raw.mode === "simple";
  if (simple && m.simpleMode === false) throw new Error("当前模型不支持简单模式，请切换到自定义模式");
  const instrumental = allowed.has("instrumental") && (raw.instrumental === true || m.instrumentalOnly === true);
  const output: Record<string, unknown> = { op, modelId: raw.modelId };
  if (raw.variantId !== undefined) output.variantId = raw.variantId;
  if (op === "generate") output.mode = raw.mode === undefined ? "custom" : raw.mode;
  for (const key of allowed) {
    if (key === "mode") continue;
    if (simple && !["prompt", "instrumental", "vocalGender", "soundTempo", "duration"].includes(key)) continue;
    if (!simple && op === "generate" && key === "prompt") continue;
    if (instrumental && ["lyrics", "vocalGender", "audioWeight"].includes(key)) continue;
    if (m.customOnly && ["negativeTags", "vocalGender", "styleWeight", "weirdnessConstraint", "audioWeight", "variety"].includes(key)) continue;
    let value = raw[key];
    if (key === "instrumental" && (value === undefined || m.instrumentalOnly)) value = instrumental;
    if (typeof value === "string") value = value.trim();
    if (key === "soundKey" && (value === "Any" || !m.soundKeys?.includes(value as string))) continue;
    if (key === "grabLyrics" && !m.grabLyrics) continue;
    if (value !== undefined && value !== "") output[key] = value;
  }
  if (raw.sources !== undefined) output.sources = raw.sources;
  return musicInputForModelSchema(model).parse(output) as MusicInput;
}
