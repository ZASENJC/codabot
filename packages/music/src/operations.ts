export const musicCategories = [
  { id: "create", label: "音乐与音频创作", shortLabel: "音频创作", description: "从零创作歌曲、音效采样或自然语音", requiresSource: false },
  { id: "text", label: "词曲辅助", shortLabel: "词曲辅助", description: "AI 自动写歌词与润色音乐风格", requiresSource: false },
  { id: "remix", label: "改编与续写", shortLabel: "改编续写", description: "基于已有音频翻唱、续写、配唱、配伴奏、混搭或参考风格创作", requiresSource: true },
  { id: "stem", label: "人声与分轨", shortLabel: "人声分轨", description: "分离人声伴奏或提取指定乐器音轨", requiresSource: true },
] as const;

export type MusicCategory = typeof musicCategories[number]["id"];

export const musicOperations = [
  { op: "generate", label: "歌曲创作", category: "create", required: [], optional: ["mode", "title", "style", "lyrics", "prompt", "instrumental", "negativeTags", "vocalGender", "styleWeight", "weirdnessConstraint", "audioWeight", "duration", "variety", "soundTempo"] },
  { op: "sounds", label: "音效采样", category: "create", required: ["prompt"], optional: ["soundLoop", "soundTempo", "soundKey", "grabLyrics"] },
  { op: "speech", label: "自然语音", category: "create", required: ["prompt"], optional: ["mode", "backgroundMusic", "style", "vocalGender", "variety", "title"] },
  { op: "lyrics", label: "自动写歌词", category: "text", required: ["prompt"], optional: [] },
  { op: "boost_style", label: "优化风格", category: "text", required: ["style"], optional: [] },
  { op: "cover", label: "翻唱改编", category: "remix", required: ["instrumental"], optional: ["title", "style", "lyrics", "negativeTags", "vocalGender", "styleWeight", "weirdnessConstraint", "audioWeight", "duration", "variety"] },
  { op: "extend", label: "音乐续写", category: "remix", required: [], optional: ["instrumental", "continueAt", "title", "style", "lyrics", "negativeTags", "duration", "styleWeight", "weirdnessConstraint", "audioWeight", "vocalGender", "variety"] },
  { op: "add_vocals", label: "添加人声", category: "remix", required: ["title", "style", "negativeTags"], optional: ["lyrics", "duration", "styleWeight", "weirdnessConstraint", "audioWeight", "vocalGender", "variety"] },
  { op: "add_instrumental", label: "添加伴奏", category: "remix", required: ["title", "style", "negativeTags"], optional: ["lyrics", "duration", "styleWeight", "weirdnessConstraint", "audioWeight", "vocalGender", "variety"] },
  { op: "mashup", label: "双曲混搭", category: "remix", required: [], optional: ["title", "style", "instrumental", "lyrics", "negativeTags", "duration", "styleWeight", "weirdnessConstraint", "audioWeight", "vocalGender", "variety"] },
  { op: "replace_section", label: "片段替换", category: "remix", required: ["prompt", "style", "title", "infillStartS", "infillEndS", "fullLyrics"], optional: ["negativeTags", "vocalGender", "styleWeight", "weirdnessConstraint", "audioWeight", "variety"] },
  { op: "inspire", label: "参考创作", category: "remix", required: [], optional: ["title", "style", "lyrics", "instrumental", "negativeTags", "styleWeight", "weirdnessConstraint", "audioWeight", "vocalGender", "variety"] },
  { op: "vocal_separation", label: "人声分离", category: "stem", required: [], optional: [] },
  { op: "stem_separation", label: "全部分轨", category: "stem", required: [], optional: [] },
  { op: "stem_extract", label: "提取指定乐器", category: "stem", required: ["stemName"], optional: [] }
] as const;

export const musicOperationDescriptions: Record<typeof musicOperations[number]["op"], string> = {
  generate: "根据歌词、风格或灵感创作完整歌曲，支持纯音乐。",
  sounds: "生成独立音效、乐器采样或可循环乐段。",
  speech: "将文稿或场景描述转化为自然朗读/演唱语音，可选背景音乐。",
  lyrics: "按主题自动创作结构完整的歌词，可一键填入创作表单。",
  boost_style: "润色并扩充曲风、情绪与乐器描述，可一键填入音乐风格。",
  cover: "保留原曲旋律结构，重塑曲风与人声演绎。",
  extend: "从指定时间点向后自然延展音乐段落。",
  add_vocals: "为纯音乐伴奏配唱人声旋律与歌词。",
  add_instrumental: "为干声或清唱音频生成匹配的器乐伴奏。",
  mashup: "将两首音频的旋律与风格融合为一首新作品。",
  replace_section: "重新生成并替换原曲指定时间区间内的片段。",
  inspire: "参考已有音频的曲风与氛围创作全新作品（不保留原旋律）。",
  vocal_separation: "分离音频中的主唱人声与伴奏两轨。",
  stem_separation: "将作品拆分为人声、鼓、贝斯等独立乐器分轨。",
  stem_extract: "按指定乐器或声部名称单独提取单轨。"
};

export const musicVersionTiers = {
  V6: { version: "V6", label: "V6 标准版", shortLabel: "标准版", description: "综合质量均衡，适合大多数创作与改编" },
  V6_MINI: { version: "V6_MINI", label: "V6 Mini 轻量快速", shortLabel: "轻量快速", description: "生成更快，适合快速试听与灵感验证" },
  V6_WILD: { version: "V6_WILD", label: "V6 Wild 创意实验", shortLabel: "创意实验", description: "风格更大胆多变，适合探索独特编曲" },
} as const;

export type MusicVersionTier = typeof musicVersionTiers[keyof typeof musicVersionTiers];

// 上游模型 ID：自定义供应商模型去掉 `custom:<供应商 ID>:`，关联账号模型去掉 `linked:<关联编号>:<版本>:`，账号模型去掉 `@<分组>`（与 @coda/contracts/customModel 的 splitModelId 同一格式，此处不依赖 contracts 以免循环依赖）。
export function upstreamModelIdOf(modelId: string) {
  const entry = /^linked:[^:\s]+:\d+:(.+)$/.exec(modelId)?.[1] ?? modelId;
  return /^custom:[^:\s]+:(.+)$/.exec(entry)?.[1] ?? entry.split("@")[0]!;
}

export function resolveMusicVersionTier(modelIdOrVersion?: string): MusicVersionTier | undefined {
  if (!modelIdOrVersion) return undefined;
  const raw = modelIdOrVersion.trim();
  if (raw === "V6" || raw === "V6_MINI" || raw === "V6_WILD") return musicVersionTiers[raw];
  const match = /^(?:music|suno)-v6(mini|-mini|wild|-wild)?(?:-|$)/i.exec(upstreamModelIdOf(raw));
  if (!match) return undefined;
  const variant = match[1]?.toLowerCase();
  if (variant === "mini" || variant === "-mini") return musicVersionTiers.V6_MINI;
  if (variant === "wild" || variant === "-wild") return musicVersionTiers.V6_WILD;
  return musicVersionTiers.V6;
}

export function getMusicOperationMeta(op?: string) {
  const spec = musicOperations.find(item => item.op === op);
  if (!spec) return undefined;
  const category = musicCategories.find(item => item.id === spec.category)!;
  return {
    op: spec.op,
    label: spec.label,
    category: spec.category,
    categoryLabel: category.label,
    requiresSource: category.requiresSource,
    description: musicOperationDescriptions[spec.op],
  };
}

export const stemNames = [
  "Lead Vocal", "Backing Vocals", "Drum Kit", "Kick", "Snare", "Hi-Hat", "Cymbals", "Risers", "Bass", "Electric Bass", "Bass Guitar", "Upright Bass", "Double Bass", "Synth Bass", "808", "Piano", "Electric Piano", "Digital Piano", "Rhodes", "Keyboards", "Organ", "Harpsichord", "Celesta", "Accordion", "Melodica", "Guitar", "Acoustic Guitar", "Rhythm Acoustic Guitar", "Electric Guitar", "Lead Electric Guitar", "Rhythm Electric Guitar", "Distorted Electric Guitar", "Lead Guitar", "Pedal Steel Guitar", "Lap Steel Guitar", "Ukulele", "Banjo", "Mandolin", "Sitar", "Koto", "Harp", "Synth", "Synth Pad", "Synth Lead", "Synth Keys", "Synth Strings", "Synth Brass", "Synth Voice", "Arpeggiator", "Drone", "Theremin", "String Section", "Violin", "Fiddle", "Viola", "Cello", "Orchestra", "Choir", "Brass Section", "Horns", "Trumpet", "Trombone", "French Horn", "Tuba", "Woodwinds", "Flute", "Piccolo", "Clarinet", "Oboe", "Bassoon", "Saxophone", "Alto Saxophone", "Tenor Saxophone", "Baritone Saxophone", "Harmonica", "Bagpipes", "Didgeridoo", "Whistle", "Percussion", "Electronic Drum Kit", "Timpani", "Congas", "Bongos", "Djembe", "Tabla", "Taiko", "Steel Drums", "Tambourine", "Shaker", "Cowbell", "Hand Clap", "Marimba", "Vibraphone", "Xylophone", "Glockenspiel", "Bells", "Music Box", "Sound Effects"
] as const;

export const stemLabels: Record<typeof stemNames[number], string> = Object.fromEntries(stemNames.map((name, index) => [name, [
  "主唱人声", "和声/伴唱", "架子鼓", "底鼓", "军鼓", "踩镲", "镲片", "上升音效", "贝斯", "电贝斯", "贝斯吉他", "立式贝斯", "低音提琴", "合成器贝斯", "808 低音", "钢琴", "电钢琴", "数码钢琴", "罗兹电钢", "键盘", "风琴", "羽管键琴", "钢片琴", "手风琴", "口风琴", "吉他", "木吉他", "节奏木吉他", "电吉他", "主音电吉他", "节奏电吉他", "失真电吉他", "主音吉他", "踏板钢棒吉他", "膝上钢棒吉他", "尤克里里", "班卓琴", "曼陀林", "西塔琴", "日本筝", "竖琴", "合成器", "合成器铺底", "合成器主音", "合成器键盘", "合成器弦乐", "合成器铜管", "合成器人声", "琶音器", "持续低音", "特雷门琴", "弦乐组", "小提琴", "民间小提琴", "中提琴", "大提琴", "管弦乐团", "合唱团", "铜管组", "圆号/号角组", "小号", "长号", "圆号", "大号", "木管组", "长笛", "短笛", "单簧管", "双簧管", "巴松管", "萨克斯", "中音萨克斯", "次中音萨克斯", "上低音萨克斯", "口琴", "风笛", "迪吉里杜管", "口哨/哨笛", "打击乐", "电子鼓组", "定音鼓", "康加鼓", "邦戈鼓", "非洲鼓", "塔布拉鼓", "太鼓", "钢鼓", "铃鼓", "沙锤", "牛铃", "拍手声", "马林巴", "颤音琴", "木琴", "钟琴", "钟铃", "八音盒", "音效"
][index] + ` (${name})`])) as Record<typeof stemNames[number], string>;
