export const languageOptions = [
  { label: "中文", value: "zh-CN" },
  { label: "英文", value: "en" },
];
export const sampleRateOptions = [8000, 16000, 24000, 48000];
export const formatOptions = ["wav", "mp3", "pcm", "ogg_opus"];

export const musicFields: { key: string; label: string; kind: "text" | "boolean" | "number" | "gender" | "key" | "stem"; min?: number; max?: number; step?: number }[] = [
  { key: "prompt", label: "提示词", kind: "text" }, { key: "title", label: "标题", kind: "text" },
  { key: "style", label: "风格", kind: "text" }, { key: "lyrics", label: "歌词", kind: "text" },
  { key: "fullLyrics", label: "完整歌词", kind: "text" }, { key: "negativeTags", label: "排除风格", kind: "text" },
  { key: "instrumental", label: "纯音乐", kind: "boolean" }, { key: "backgroundMusic", label: "背景音乐", kind: "boolean" },
  { key: "soundLoop", label: "循环", kind: "boolean" }, { key: "grabLyrics", label: "提取歌词", kind: "boolean" },
  { key: "vocalGender", label: "人声", kind: "gender" }, { key: "soundKey", label: "调性", kind: "key" },
  { key: "stemName", label: "分轨", kind: "stem" }, { key: "soundTempo", label: "节奏", kind: "number", min: 1, max: 300 },
  { key: "styleWeight", label: "风格权重", kind: "number", min: 0, max: 1, step: 0.01 },
  { key: "weirdnessConstraint", label: "变化程度", kind: "number", min: 0, max: 1, step: 0.01 },
  { key: "audioWeight", label: "音频权重", kind: "number", min: 0, max: 1, step: 0.01 },
  { key: "duration", label: "时长（秒）", kind: "number", min: 1, max: 360 },
  { key: "variety", label: "多样性", kind: "number", min: 0, max: 4 },
  { key: "continueAt", label: "续写起点（秒）", kind: "number", min: 0, step: 0.1 },
  { key: "infillStartS", label: "片段起点（秒）", kind: "number", min: 0, step: 0.01 },
  { key: "infillEndS", label: "片段终点（秒）", kind: "number", min: 0, step: 0.01 },
];
