import type { MediaModel } from "@coda/media/types";
import { resolveModelVendor, type MediaVendorFamily } from "@coda/providers/compat";
import type { QuestionField } from "@coda/tools-scaffold/runtime";

// 模型选择卡上的生成参数：按所选模型目录声明列出可选值，默认值取 Agent 原参数中该模型支持的那个，不支持时换成最接近的声明值或“默认”。
// 主人在卡上选定后，宿主把参数换成该模型支持的组合再执行，换模型时不再因上一个模型的参数失败。
// ACT: 只覆盖目录里有枚举声明的参数（时长分辨率、比例、声音、尺寸、画质、格式、音色、采样率、音乐档位）；数值区间类参数仍由 Agent 填写。

type Params = Record<string, unknown>;
type Choice = { label: string; value: Params };
type Spec = { field: string; title: string; choices: Choice[]; current: string };

const unset = "默认";
const same = (left: unknown, right: unknown) => JSON.stringify(left) === JSON.stringify(right);

// 单个参数：主人选“默认”即不传，交给上游默认值。原值不在声明内时回到默认。
function listSpec(field: string, title: string, params: Params, values: readonly unknown[] | undefined, label = (value: unknown) => String(value)): Spec | undefined {
  if (!values?.length) return;
  const choices = [{ label: unset, value: { [field]: undefined } }, ...values.map(value => ({ label: label(value), value: { [field]: value } }))];
  return { field, title, choices, current: choices.find(choice => choice.value[field] === params[field])?.label ?? unset };
}

// 视频生成方式：与服务端校验同样按首尾帧推断；参考素材生成返回 undefined。
function videoMode(params: Params) {
  if (typeof params.mode === "string") return params.mode;
  if (params.mode !== undefined) return;
  return params.lastFrame ? "endFrameOptional" : params.firstFrame ? "singleImage" : params.images || params.videos || params.audios ? undefined : "text";
}

// 模型是否声明了这次请求的生成方式（如只支持参考图的模型不能做纯文生视频）；未声明生成方式的模型不排除。
export function videoModeSupported(model: MediaModel, params: Params) {
  if (!Array.isArray(model.mode)) return true;
  const mode = videoMode(params);
  return mode === undefined ? model.mode.some(Array.isArray) : model.mode.includes(mode);
}

// 视频时长与分辨率按目录条目成对声明，合成一个选项，避免选出未声明的组合。
function videoSpecs(model: MediaModel, params: Params): Spec[] {
  const mode = videoMode(params);
  const entries = (model.durationResolutionMap ?? []).filter(entry => !entry.modes || (mode !== undefined && entry.modes.includes(mode)));
  // 渠道适配器要求必填时长（声明了分辨率时也要分辨率），所以这里没有“默认”项。
  const pairs: Choice[] = [];
  for (const entry of entries) {
    for (const duration of entry.duration.length ? entry.duration : [undefined]) {
      for (const resolution of entry.resolution.length ? entry.resolution : [undefined]) {
        const label = [duration === undefined ? "" : `${duration} 秒`, resolution ?? ""].filter(Boolean).join(" · ");
        if (!label) continue;
        if (!pairs.some(pair => pair.label === label)) pairs.push({ label, value: { duration, resolution } });
      }
    }
  }
  const specs: Spec[] = [];
  if (pairs.length) {
    const wanted = { duration: params.duration, resolution: params.resolution };
    const current = pairs.find(pair => same(pair.value, wanted))
      ?? pairs.find(pair => pair.value.duration !== undefined && pair.value.duration === wanted.duration)
      ?? pairs.find(pair => pair.value.resolution !== undefined && pair.value.resolution === wanted.resolution)
      ?? pairs[0]!;
    specs.push({ field: "durationResolution", title: "时长与分辨率", choices: pairs, current: current.label });
  }
  const ratios = (model as MediaModel & { ratio?: string[] }).ratio ?? model.imageRatios;
  const ratio = listSpec("ratio", "比例", params, ratios);
  if (ratio) specs.push(ratio);
  if (model.audio === "optional") {
    const choices = [{ label: unset, value: { generateAudio: undefined } }, { label: "生成", value: { generateAudio: true } }, { label: "不生成", value: { generateAudio: false } }];
    specs.push({ field: "generateAudio", title: "声音", choices, current: choices.find(choice => choice.value.generateAudio === params.generateAudio)?.label ?? unset });
  }
  return specs;
}

function supportsAdvancedAudio(model: MediaModel) {
  return resolveModelVendor(model.upstreamModelId ?? model.modelId, "audio", model.protocol, model.vendor as MediaVendorFamily | undefined) === "seedAudio";
}

function specsFor(tool: string, model: MediaModel, params: Params): Spec[] {
  if (tool === "generateVideo") return videoSpecs(model, params);
  if (tool === "generateImage") {
    return [listSpec("size", "尺寸", params, model.imageSizes), listSpec("ratio", "比例", params, model.imageRatios),
      listSpec("quality", "画质", params, model.qualities), listSpec("outputFormat", "格式", params, model.outputFormats)].filter(spec => !!spec);
  }
  if (tool === "generateAudio") {
    const voices = model.voices ?? [];
    return [listSpec("voice", "音色", params, voices.map(voice => voice.voice), value => voices.find(voice => voice.voice === value)?.title || String(value)),
      listSpec("format", "格式", params, model.formats), listSpec("sampleRate", "采样率", params, supportsAdvancedAudio(model) ? model.sampleRates : undefined, value => `${value} Hz`)].filter(spec => !!spec);
  }
  if (tool === "generateMusic") {
    const input = (params.input && typeof params.input === "object" ? params.input : {}) as Params;
    const music = model.music;
    const variants = music?.variants ?? [];
    const specs: Spec[] = [];
    const variantSpec = listSpec("variantId", "档位", input, variants.map(variant => variant.id), value => variants.find(variant => variant.id === value)?.label ?? String(value));
    if (variantSpec) specs.push(variantSpec);
    const supported = new Set<string>((music?.supportedParams ?? []) as readonly string[]);
    const op = typeof input.op === "string" ? input.op : "";
    const mode = typeof input.mode === "string" ? input.mode : undefined;
    const sourcesMax = music?.sources?.max ?? 0;
    const customOnly = music?.customOnly === true;
    const instrumentalOnly = music?.instrumentalOnly === true;
    const currentInstrumental = typeof input.instrumental === "boolean" ? input.instrumental : undefined;
    const hasLyrics = typeof input.lyrics === "string" && input.lyrics.trim().length > 0;

    if (supported.has("instrumental") && !instrumentalOnly && ["generate", "cover", "extend", "mashup", "inspire"].includes(op)) {
      const canVocal = op !== "generate" || mode === "simple" || sourcesMax > 0 || hasLyrics || currentInstrumental !== true;
      if (canVocal) {
        const choices: Choice[] = op === "cover"
          ? [{ label: "带人声", value: { instrumental: false } }, { label: "纯音乐", value: { instrumental: true } }]
          : [{ label: unset, value: { instrumental: undefined } }, { label: "带人声", value: { instrumental: false } }, { label: "纯音乐", value: { instrumental: true } }];
        const current = currentInstrumental === true ? "纯音乐" : currentInstrumental === false ? "带人声" : op === "cover" ? "带人声" : unset;
        specs.push({ field: "instrumental", title: "人声", choices, current });
      }
    }
    if (supported.has("vocalGender") && !customOnly && !instrumentalOnly && currentInstrumental !== true
      && !(op === "generate" && mode === "simple" && sourcesMax > 0) && !(op === "speech" && mode === "simple")) {
      const choices: Choice[] = [
        { label: unset, value: { vocalGender: undefined } },
        { label: "女声", value: { vocalGender: "f" } },
        { label: "男声", value: { vocalGender: "m" } },
      ];
      const current = input.vocalGender === "f" ? "女声" : input.vocalGender === "m" ? "男声" : unset;
      specs.push({ field: "vocalGender", title: "人声性别", choices, current });
    }
    if (op === "speech" && mode !== "simple" && supported.has("backgroundMusic")) {
      const choices: Choice[] = [
        { label: unset, value: { backgroundMusic: undefined } },
        { label: "带背景音乐", value: { backgroundMusic: true } },
        { label: "纯人声", value: { backgroundMusic: false } },
      ];
      const current = input.backgroundMusic === true ? "带背景音乐" : input.backgroundMusic === false ? "纯人声" : unset;
      specs.push({ field: "backgroundMusic", title: "背景音乐", choices, current });
    }
    if (op === "sounds" && supported.has("soundLoop")) {
      const choices: Choice[] = [
        { label: unset, value: { soundLoop: undefined } },
        { label: "单次音效", value: { soundLoop: false } },
        { label: "循环乐段", value: { soundLoop: true } },
      ];
      const current = input.soundLoop === false ? "单次音效" : input.soundLoop === true ? "循环乐段" : unset;
      specs.push({ field: "soundLoop", title: "循环方式", choices, current });
    }
    return specs;
  }
  return [];
}

// 卡上展示的参数字段；label 唯一，回答按 label 对回取值。
export function mediaParamFields(tool: string, model: MediaModel, params: Params): QuestionField[] {
  return specsFor(tool, model, params).map(spec => ({
    field: spec.field, title: spec.title, type: "select", options: spec.choices.map(choice => choice.label), defaultValue: spec.current,
  }));
}

// 按主人在卡上的选择（缺省用卡上默认值）改写参数，并去掉所选模型目录明确不支持的参数；返回新参数与选择摘要。
export function applyMediaParams(tool: string, model: MediaModel, params: Params, values?: Record<string, unknown>) {
  const music = tool === "generateMusic";
  const target = { ...(music ? (params.input && typeof params.input === "object" ? params.input : {}) as Params : params) };
  const summary: string[] = [];
  for (const spec of specsFor(tool, model, params)) {
    const label = typeof values?.[spec.field] === "string" ? values[spec.field] as string : spec.current;
    const choice = spec.choices.find(item => item.label === label) ?? spec.choices.find(item => item.label === spec.current)!;
    Object.assign(target, choice.value);
    summary.push(`${spec.title}：${choice.label}`);
  }
  const dropped: string[] = [];
  const drop = (key: string) => { if (target[key] !== undefined) dropped.push(key); target[key] = undefined; };
  if (tool === "generateVideo") {
    if (!model.durationResolutionMap?.length) { drop("duration"); drop("resolution"); }
    if (model.audio !== "optional" && !(model.audio === true && target.generateAudio === true)) drop("generateAudio");
  }
  if (tool === "generateAudio" && !supportsAdvancedAudio(model)) {
    for (const key of ["sampleRate", "pitch", "volume", "language"]) drop(key);
  }
  if (music && model.music) {
    const supported = model.music.supportedParams as readonly string[];
    for (const key of Object.keys(target)) if (!["op", "modelId", "variantId", "mode", "sources"].includes(key) && !supported.includes(key)) drop(key);
    const op = typeof target.op === "string" ? target.op : "";
    if (target.instrumental === true) {
      drop("lyrics");
      drop("vocalGender");
      if (op === "generate") drop("audioWeight");
    }
    if (op === "generate" && target.mode === "simple" && (model.music.sources?.max ?? 0) > 0) {
      for (const key of ["vocalGender", "duration", "soundTempo"]) drop(key);
    }
  }
  if (dropped.length) summary.push(`去掉该模型不支持的 ${dropped.join("、")}`);
  // 未定义的键不进入请求，避免严格校验把 undefined 当成已传参数。
  const cleaned = Object.fromEntries(Object.entries(target).filter(([, value]) => value !== undefined));
  return { params: music ? { ...params, input: cleaned } : cleaned, summary: summary.join("；") };
}
