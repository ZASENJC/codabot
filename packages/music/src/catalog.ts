import { musicOperations } from "./operations";
import { musicModelCapabilitiesSchema } from "./validation";
import type { MusicModelCapabilities, MusicOperation } from "./types";

export type MusicProfile = {
  family: string;
  op: MusicOperation;
  params: MusicModelCapabilities["supportedParams"];
  directSource?: boolean;
  maxSources?: number;
  durationMax?: number;
  customOnly?: boolean;
  instrumentalOnly?: boolean;
  simpleMode?: boolean;
  promptMax?: number;
  titleMax?: number;
  continueAt?: { required: boolean; min: number; minExclusive: boolean };
  soundKeys?: string[];
  grabLyrics?: boolean;
  modelBound?: boolean;
};

export const musicProfiles: Record<string, MusicProfile> = {
  "music-lyria3pro-generate": { family: "l3p", op: "generate", params: ["prompt", "title", "style", "lyrics", "instrumental", "duration", "soundTempo"], durationMax: 240 },
  "music-lyria35-generate": { family: "l35", op: "generate", params: ["prompt", "title", "style", "lyrics", "instrumental", "duration", "soundTempo"], durationMax: 240 },
  "music-qw-generate": { family: "qw", op: "generate", params: ["prompt", "title", "style", "lyrics", "instrumental"] },
  "music-qw-cover": { family: "qw", op: "cover", params: ["prompt", "title", "style", "lyrics", "instrumental"], directSource: true },
};
for (const id of ["music-music3", "music-music3-generate", "music-v3", "music-v3-generate", "music-music3-instrumental", "music-v3-instrumental", "music-minimax", "music-minimax-generate", "music-minimax-instrumental"]) {
  const instrumentalOnly = id.endsWith("-instrumental");
  musicProfiles[id] = { family: instrumentalOnly ? "m3i" : "m3", op: "generate", params: ["prompt", "title", "style", "lyrics", "instrumental", "duration"], durationMax: 300, customOnly: true, instrumentalOnly, modelBound: true };
}
export const musicBoundVersions: Record<string, string> = {};
const commonOps: MusicOperation[] = ["generate", "sounds", "extend", "cover", "add_vocals", "add_instrumental", "mashup", "replace_section"];
const ttapiOps: MusicOperation[] = ["generate", "sounds", "extend", "cover", "inspire"];
const independentOps: MusicOperation[] = ["lyrics", "boost_style", "vocal_separation", "stem_separation", "stem_extract"];
const soundKeys = ["Cm", "C#m", "Dm", "D#m", "Em", "Fm", "F#m", "Gm", "G#m", "Am", "A#m", "Bm", "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
const ttapiSoundKeys = ["C", "C#", "Cm", "C#m", "D", "D#", "Dm", "D#m", "F", "F#", "Fm", "F#m", "G", "G#", "Gm", "G#m", "A", "A#", "Am", "A#m", "B", "B#", "Bm", "B#m"];
const directSourceOps = new Set<MusicOperation>([
  "cover",
  "extend",
  "replace_section",
  "add_vocals",
  "add_instrumental",
  "mashup",
  "inspire",
  "vocal_separation",
  "stem_separation",
  "stem_extract",
]);

function addProfile(id: string, op: MusicOperation, plugin: "kie" | "ttapi" | "sunoapi") {
  const spec = musicOperations.find(item => item.op === op)!;
  const params = [...spec.required, ...spec.optional].filter(p =>
    p !== "mode"
    && !(p === "soundTempo" && op === "generate")
    && !(p === "grabLyrics" && plugin === "ttapi")
    && !(p === "duration" && ((plugin === "sunoapi" && ["extend", "add_vocals", "add_instrumental"].includes(op)) || (plugin === "kie" && ["add_vocals", "add_instrumental"].includes(op))))
    && !((p === "negativeTags" || p === "instrumental") && plugin === "sunoapi" && op === "mashup")
    && !(p === "lyrics" && plugin !== "sunoapi" && op === "add_instrumental")
    && !(["vocalGender", "styleWeight", "weirdnessConstraint", "audioWeight", "variety"].includes(p) && plugin !== "sunoapi" && op === "replace_section"),
  ) as MusicModelCapabilities["supportedParams"];
  const isSunoGenerate = plugin === "sunoapi" && op === "generate";
  musicProfiles[id] = {
    family: "suno",
    op,
    params,
    ...(directSourceOps.has(op) || isSunoGenerate ? { directSource: true } : {}),
    ...(isSunoGenerate ? { maxSources: 5 } : {}),
    ...(params.includes("duration") ? { durationMax: 360 } : {}),
    ...(plugin === "kie" && op === "generate" ? { simpleMode: false } : {}),
    ...(plugin === "ttapi" && op === "speech" ? { simpleMode: false } : {}),
    ...(plugin === "sunoapi" && op === "speech" ? { simpleMode: true } : {}),
    ...(plugin === "sunoapi" && op === "lyrics" ? { promptMax: 200 } : {}),
    ...(plugin === "sunoapi" && op === "extend" ? { titleMax: 100 } : {}),
    ...(plugin === "ttapi" && op === "extend" ? { continueAt: { required: true, min: 1, minExclusive: false } } : {}),
    ...(op === "sounds" ? { soundKeys: plugin === "ttapi" ? ttapiSoundKeys.filter(key => soundKeys.includes(key)) : soundKeys, grabLyrics: plugin !== "ttapi" } : {}),
  };
}
for (const prefix of ["music", "suno"] as const) {
  for (const [family, version] of [["v6", "V6"], ["v6mini", "V6_MINI"], ["v6-mini", "V6_MINI"], ["v6wild", "V6_WILD"], ["v6-wild", "V6_WILD"]] as const) {
    for (const [ops, suffixes] of [[commonOps, ["", "-1", "-01", "-3", "-03"]], [ttapiOps, ["-2", "-02"]]] as const) {
      for (const op of ops) for (const suffix of suffixes) {
        const id = `${prefix}-${family}-${op.replaceAll("_", "-")}${suffix}`;
        addProfile(id, op, suffix === "-2" || suffix === "-02" ? "ttapi" : suffix === "-3" || suffix === "-03" ? "sunoapi" : "kie");
        musicBoundVersions[id] = version;
      }
    }
  }
  for (const op of independentOps) for (const suffix of ["-1", "-01", "-3", "-03"]) addProfile(`${prefix}-${op.replaceAll("_", "-")}${suffix}`, op, suffix === "-1" || suffix === "-01" ? "kie" : "sunoapi");
  for (const suffix of ["-3", "-03"]) addProfile(`${prefix}-speech${suffix}`, "speech", "sunoapi");
  for (const op of ["lyrics", "boost_style", "speech"] as MusicOperation[]) for (const suffix of ["-2", "-02"]) addProfile(`${prefix}-${op.replaceAll("_", "-")}${suffix}`, op, "ttapi");
  for (const op of [...ttapiOps, "lyrics", "boost_style", "speech"] as MusicOperation[]) addProfile(`${prefix}-${op.replaceAll("_", "-")}`, op, "ttapi");
}
for (const id of ["music-lyria3pro-generate", "music-lyria35-generate", "music-qw-generate", "music-qw-cover"]) {
  musicProfiles[id] = { ...musicProfiles[id]!, modelBound: true };
  musicProfiles[`${id}-2`] = musicProfiles[id]!;
}

// AITREEZ 目录保留 -aitreez 后缀（含 -3 / -03 等渠道编号）；为已登记的带渠道后缀模型复用能力，实际请求仍使用完整模型 ID。
for (const [id, profile] of Object.entries(musicProfiles)) {
  if (!/-(?:0?[123])$/.test(id)) continue;
  const alias = `${id}-aitreez`;
  musicProfiles[alias] = { ...profile };
  const version = musicBoundVersions[id];
  if (version) musicBoundVersions[alias] = version;
}

// 司凤化只允许 V6 系列（V6、V6_MINI、V6_WILD）的固定版本模型；桌面自定义供应商模型按 custom:<供应商 ID>:<上游模型 ID> 取上游模型 ID（与 @coda/contracts/customModel 同一格式，此处不依赖 contracts 以免循环依赖）。
export function isV6MusicModel(modelId: string) {
  const upstream = /^custom:[^:\s]+:(.+)$/.exec(modelId)?.[1] ?? modelId;
  return musicBoundVersions[upstream]?.startsWith("V6") === true;
}

export function resolveDirectMusicUpload(
  modelId: string,
  declaration?: Pick<MusicModelCapabilities, "sources">,
  directSourceEnabled = false,
): boolean {
  if (!directSourceEnabled) return false;
  const profile = musicProfiles[modelId];
  if (profile) {
    const op = profile.op;
    const defaultMax = profile.maxSources ?? (op === "mashup" ? 2 : op === "inspire" ? 4 : ["generate", "lyrics", "boost_style", "sounds", "speech"].includes(op) ? 0 : 1);
    const max = declaration?.sources.max ?? defaultMax;
    return max > 0 && profile.directSource === true;
  }
  return Boolean(declaration && declaration.sources.max > 0 && declaration.sources.upload === true);
}

export function getDirectMusicCapabilities(
  modelId: string,
  declaration?: MusicModelCapabilities,
  options?: { directSourceEnabled?: boolean },
): MusicModelCapabilities | undefined {
  const profile = musicProfiles[modelId];
  if (!profile && !declaration) return undefined;
  const op = profile?.op;
  const bounds = profile?.maxSources !== undefined
    ? [0, profile.maxSources]
    : op === "mashup" ? [2, 2] : op === "inspire" ? [1, 4] : op && !["generate", "lyrics", "boost_style", "sounds", "speech"].includes(op) ? [1, 1] : [0, 0];
  const min = declaration?.sources.min ?? bounds[0];
  const max = declaration?.sources.max ?? bounds[1];
  // 伙伴作品引用 work 始终关闭；直连上传 upload 对已登记代码档案的模型按 profile.directSource 与网关开关决定，
  // 仅后台自定义声明的模型按声明的 sources.upload 与网关开关决定。
  const canUpload = resolveDirectMusicUpload(modelId, declaration, options?.directSourceEnabled === true);
  const capability = musicModelCapabilitiesSchema.safeParse({
    ...(declaration ?? {}),
    modelId,
    modelFamily: profile?.family ?? declaration!.modelFamily,
    operations: profile ? [profile.op] : declaration!.operations,
    supportedParams: profile ? profile.params.filter(param => !declaration || declaration.supportedParams.includes(param)) : declaration!.supportedParams,
    sources: { min, max, upload: canUpload, work: false },
    ...(profile?.durationMax ? { durationMax: profile.durationMax, durationInteger: true } : {}),
    ...(profile?.customOnly ? { customOnly: true } : {}),
    ...(profile?.instrumentalOnly ? { instrumentalOnly: true } : {}),
    ...(profile?.simpleMode !== undefined ? { simpleMode: profile.simpleMode } : {}),
    ...(profile?.promptMax ? { promptMax: profile.promptMax } : {}),
    ...(profile?.titleMax ? { titleMax: profile.titleMax } : {}),
    ...(profile?.continueAt ? { continueAt: profile.continueAt } : {}),
    ...(profile?.soundKeys ? { soundKeys: profile.soundKeys } : {}),
    ...(profile?.grabLyrics !== undefined ? { grabLyrics: profile.grabLyrics } : {}),
    ...(musicBoundVersions[modelId] ? { version: musicBoundVersions[modelId] } : {}),
    routePreference: undefined,
  });
  return capability.success ? (capability.data as MusicModelCapabilities) : undefined;
}
