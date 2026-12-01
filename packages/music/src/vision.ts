import { z } from "zod";
import type { MusicDraft, MusicModelCapabilities } from "./types";

export type VisionMusicAnalysis = { title: string; style: string; prompt: string; lyrics?: string; soundTempo?: number };

export function isGeminiFamilyModel(modelId: string): boolean {
  return modelId.trim().toLowerCase().includes("gemini");
}

export const defaultVisionModelId = "gemini-3.8-flash-high";

// 视觉理解只使用 Gemini 家族模型；保留仍可用的原选择，否则优先默认模型。
export function selectVisionModelId(models: readonly { modelId: string }[], preferredModelId?: string): string {
  const gemini = models.filter(item => isGeminiFamilyModel(item.modelId));
  if (preferredModelId && gemini.some(item => item.modelId === preferredModelId)) return preferredModelId;
  return gemini.find(item => item.modelId === defaultVisionModelId)?.modelId ?? gemini[0]?.modelId ?? "";
}

export function clampMusicDuration(durationSeconds: number | undefined, model?: Pick<MusicModelCapabilities, "durationMax" | "durationInteger" | "customOnly" | "modelFamily">): number | undefined {
  if (durationSeconds === undefined || !Number.isFinite(durationSeconds) || durationSeconds <= 0) return undefined;
  const min = model?.modelFamily === "suno" ? 10 : 1;
  const max = Math.max(min, Math.floor(model?.durationMax ?? 360));
  return Math.max(min, Math.min(max, Math.round(durationSeconds)));
}

export function buildVisionMusicPrompt(options: { durationSeconds?: number; userHint?: string; instrumental?: boolean; mode?: "simple" | "custom"; modelFamily?: string }): { systemPrompt: string; prompt: string } {
  return {
    systemPrompt: "你是视频配乐创作助手。观察画面内容、场景氛围、情绪起伏、镜头运动和剪辑节奏，设计与画面相匹配的音乐。仅输出严格 JSON 对象，不要 Markdown 代码块或额外解释。",
    prompt: [
      "请分析提供的视频关键帧或参考图片，生成配乐方案。",
      options.durationSeconds !== undefined ? `视频时长：${options.durationSeconds} 秒。` : "",
      options.userHint?.trim() ? `用户要求：${options.userHint.trim()}` : "",
      options.instrumental ? "请创作纯音乐，歌词字段描述器乐段落推进。" : "可根据画面创作带结构标签的歌词。",
      options.mode ? `创作模式：${options.mode}。` : "",
      options.modelFamily ? `目标音乐模型：${options.modelFamily}。` : "",
      '输出格式：{"title":"配乐作品标题，30字内","style":"音乐流派、情绪氛围、配器编曲与节奏描述，200字内","prompt":"灵感模式配乐描述，概括画面情绪、曲风、乐器与段落推进，300字内","lyrics":"带 [Intro] [Verse] [Chorus] [Outro] 等结构标签的歌词（纯音乐时写器乐段落推进描述），1000字内","soundTempo":110}',
    ].filter(Boolean).join("\n"),
  };
}

export function parseVisionMusicResponse(text: string): VisionMusicAnalysis {
  const content = text.trim().replace(/^```(?:json)?\s*/i, "").replace(/\s*```$/, "");
  const start = content.indexOf("{");
  const end = content.lastIndexOf("}");
  const raw = JSON.parse(start >= 0 && end >= start ? content.slice(start, end + 1) : content);
  const parsed = z.object({ title: z.string().optional(), style: z.string().optional(), prompt: z.string().optional(), lyrics: z.string().optional(), soundTempo: z.unknown().optional() }).parse(raw);
  const title = parsed.title?.trim().slice(0, 80) || "视频配乐";
  const style = parsed.style?.trim().slice(0, 1000) ?? "";
  const prompt = parsed.prompt?.trim().slice(0, 3000) ?? "";
  if (!style && !prompt) throw new Error("视觉模型未返回有效的配乐风格或描述");
  const tempo = z.number().int().min(1).max(300).safeParse(parsed.soundTempo);
  return { title, style, prompt, ...(parsed.lyrics === undefined ? {} : { lyrics: parsed.lyrics.trim().slice(0, 5000) }), ...(tempo.success ? { soundTempo: tempo.data } : {}) };
}

export function applyVisionToMusicDraft(draft: MusicDraft, analysis: VisionMusicAnalysis, model: MusicModelCapabilities, durationSeconds?: number): MusicDraft {
  draft.op = "generate";
  draft.modelId = model.modelId;
  const custom = model.customOnly || model.simpleMode === false || draft.mode === "custom" || (model.sources.max > 0 && draft.mode !== "simple");
  draft.mode = custom ? "custom" : "simple";
  const instrumental = model.instrumentalOnly ? true : (draft.instrumental ?? false);
  if (model.supportedParams.includes("instrumental")) draft.instrumental = instrumental;
  // 草稿里已有的时长（用户在高级参数中填写，或已按视频时长预填）优先，视频时长只补空缺。
  const duration = clampMusicDuration(draft.duration ?? durationSeconds, model);
  if (duration !== undefined && model.supportedParams.includes("duration")) draft.duration = duration;
  if (analysis.soundTempo !== undefined && model.supportedParams.includes("soundTempo")) draft.soundTempo = analysis.soundTempo;
  if (custom) {
    delete draft.prompt;
    if (model.supportedParams.includes("title")) draft.title = (analysis.title || draft.title || "视频配乐").slice(0, model.titleMax ?? 80);
    if (model.supportedParams.includes("style")) draft.style = (analysis.style || analysis.prompt).slice(0, 1000);
    if (!instrumental && model.supportedParams.includes("lyrics")) draft.lyrics = (analysis.lyrics?.trim() || `[Verse]\n${analysis.prompt || analysis.style || analysis.title}`).slice(0, 5000);
    else delete draft.lyrics;
  } else if (model.sources.max > 0) {
    // SunoAPI 非自定义模式要求至少填写 style / lyrics / sources 之一，且不发 title 与 duration。
    draft.prompt = (analysis.prompt || analysis.title).slice(0, model.promptMax ?? 3000);
    draft.style = (analysis.style || analysis.prompt || analysis.title).slice(0, 1000);
    delete draft.title;
    delete draft.duration;
    if (!instrumental && analysis.lyrics?.trim()) draft.lyrics = analysis.lyrics.trim().slice(0, 5000);
    else delete draft.lyrics;
  } else {
    const combined = [analysis.prompt, analysis.style ? `风格：${analysis.style}` : ""].filter(Boolean).join("；").slice(0, model.promptMax ?? 3000);
    draft.prompt = combined || analysis.title;
    delete draft.title;
    delete draft.style;
    delete draft.lyrics;
  }
  return draft;
}
