<template>
  <div class="musicComposer nodrag nopan nowheel">
    <slot name="visual" />
    <div v-if="!template" class="topControls">
      <div class="categoryBar">
        <div class="segmentedControl" role="group" aria-label="功能分类">
          <button
            v-for="category in musicCategories"
            :key="category.id"
            type="button"
            :class="{ selected: activeCategory === category.id }"
            :aria-pressed="activeCategory === category.id"
            :title="category.description"
            :disabled="disabled"
            @click="selectCategory(category.id)">
            {{ category.label }}
          </button>
        </div>
      </div>
      <div class="opRow">
        <span class="rowLabel">具体功能</span>
        <div class="pillGroup" role="group" aria-label="具体功能">
          <button
            v-for="item in categoryOperations"
            :key="item.op"
            type="button"
            :aria-pressed="draft.op === item.op"
            :disabled="disabled"
            @click="selectOperation(item.op)">
            {{ item.label }}
          </button>
        </div>
      </div>
      <div class="opGuide" aria-label="当前模式说明">
        <p class="opDescription">{{ modeDescription }}</p>
        <div class="opSpecList">
          <span v-for="spec in modeSpecs" :key="spec" class="opSpecChip">{{ spec }}</span>
        </div>
      </div>
    </div>

    <div class="modelControlRow">
      <div class="field modelField">
        <div class="fieldHeader">
          <span class="fieldLabel">音乐模型</span>
          <span v-if="versionTier" class="tierBadge" :title="versionTier.description">{{ versionTier.label }}</span>
        </div>
        <modelSelect
          v-model="draft.modelId"
          :models="available"
          :loading="loading"
          :disabled="disabled"
          placeholder="选择模型"
          ariaLabel="音乐模型"
          noDataText="当前没有可用的音乐模型"
          placement="top-start"
          iconModel="quanyin"
          @visibleChange="visible => visible && $emit('refreshModels')" />
      </div>
      <div v-if="selected?.music?.variants?.length" class="field compactField">
        <span class="fieldLabel">模型版本</span>
        <div class="segmentedControl" role="group" aria-label="模型版本">
          <button
            v-for="variant in selected.music.variants"
            :key="variant.id"
            type="button"
            :aria-pressed="draft.variantId === variant.id"
            :disabled="disabled"
            @click="draft.variantId = variant.id">
            {{ variant.label }}
          </button>
        </div>
      </div>
      <div v-if="!template && draft.op === 'generate'" class="field compactField">
        <span class="fieldLabel">创作模式</span>
        <div class="modeInline">
          <div class="segmentedControl" role="group" aria-label="创作模式">
            <button
              type="button"
              :class="{ selected: draft.mode === 'simple' }"
              :aria-pressed="draft.mode === 'simple'"
              :disabled="disabled || selected?.music?.customOnly || selected?.music?.simpleMode === false"
              @click="draft.mode = 'simple'">
              {{ (selected?.music?.sources.max ?? 0) > 0 ? "灵感 / 参考" : "灵感模式" }}
            </button>
            <button
              type="button"
              :class="{ selected: draft.mode === 'custom' }"
              :aria-pressed="draft.mode === 'custom'"
              :disabled="disabled"
              @click="draft.mode = 'custom'">
              自定义模式
            </button>
          </div>
          <label v-if="show('instrumental')" class="toggleChip" :class="{ checked: draft.instrumental, disabled: disabled || selected?.music?.instrumentalOnly }">
            <input v-model="draft.instrumental" type="checkbox" :disabled="disabled || selected?.music?.instrumentalOnly" />
            <span>纯音乐</span>
          </label>
        </div>
      </div>
      <div v-if="!template && draft.op === 'speech' && selected?.music?.simpleMode === true" class="field compactField">
        <span class="fieldLabel">语音模式</span>
        <div class="segmentedControl" role="group" aria-label="语音模式">
          <button
            type="button"
            :class="{ selected: draft.mode !== 'simple' }"
            :aria-pressed="draft.mode !== 'simple'"
            :disabled="disabled"
            @click="draft.mode = 'custom'">
            文稿模式
          </button>
          <button
            type="button"
            :class="{ selected: draft.mode === 'simple' }"
            :aria-pressed="draft.mode === 'simple'"
            :disabled="disabled"
            @click="draft.mode = 'simple'">
            灵感模式
          </button>
        </div>
      </div>
      <div v-if="show('vocalGender')" class="field compactField">
        <span class="fieldLabel">人声</span>
        <div class="segmentedControl" role="group" aria-label="人声">
          <button type="button" :aria-pressed="draft.vocalGender === undefined" :disabled="disabled" @click="draft.vocalGender = undefined">自动</button>
          <button type="button" :aria-pressed="draft.vocalGender === 'f'" :disabled="disabled" @click="draft.vocalGender = 'f'">女声</button>
          <button type="button" :aria-pressed="draft.vocalGender === 'm'" :disabled="disabled" @click="draft.vocalGender = 'm'">男声</button>
        </div>
      </div>
    </div>

    <div v-if="draft.op !== 'generate' && toggleFields.length" class="checkRow">
      <label v-for="field in toggleFields" :key="field.key" class="toggleChip" :class="{ checked: values[field.key], disabled }">
        <input v-model="values[field.key]" type="checkbox" :disabled="disabled" />
        <span>{{ field.label }}</span>
      </label>
    </div>

    <p v-if="!loading && !available.length" class="notice" role="status">当前没有支持此功能的音乐模型。</p>

    <slot name="sifeng" />

    <div v-if="sourceOp || (showSources && (template || !(draft.op === 'generate' && draft.mode === 'custom')))" class="flatBlock">
      <div class="blockHeader">
        <span class="fieldLabel">来源音频</span>
      </div>
      <p v-if="sourceOp" class="notice" role="status">{{ sourceAudio ? (draft.op === 'mashup' ? `已连线第 1 份音频「${sourceAudio}」，请在下方上传并选择第 2 份音频` : draft.op === 'inspire' ? `已连线第 1 份音频「${sourceAudio}」，可在下方继续上传最多 3 份参考音频（共 1–4 份）` : `使用已连线音频「${sourceAudio}」`) : sourceHintText(activeCategory) }}</p>
      <p v-else-if="draft.op === 'generate' && draft.mode === 'simple' && (selected?.music?.sources.max ?? 0) > 0" class="notice" role="status">可选上传最多 {{ selected?.music?.sources.max }} 份参考音频；灵感模式需至少填写风格、歌词或上传参考音频之一。</p>
      <slot v-if="showSources && (!sourceOp || draft.op === 'mashup' || draft.op === 'inspire')" name="sources" />
    </div>

    <div v-if="workFields.length" class="workGrid">
      <label
        v-for="field in workFields"
        :key="field.key"
        class="field"
        :class="{ fullSpan: field.kind === 'text' && field.key !== 'title' && field.key !== 'negativeTags' }">
        <span class="fieldLabel">{{ fieldLabel(field.key, field.label) }}</span>
        <textarea v-if="field.kind === 'text' && field.key !== 'title' && field.key !== 'negativeTags'" v-model="values[field.key]" :disabled="disabled" rows="2" :placeholder="fieldPlaceholder(field.key)" />
        <input v-else-if="field.kind === 'text'" v-model="values[field.key]" :disabled="disabled" :placeholder="`输入${fieldLabel(field.key, field.label)}…`" />
        <select v-else-if="field.kind === 'key'" v-model="values[field.key]" :disabled="disabled">
          <option value="">默认</option>
          <option v-for="key in selected?.music?.soundKeys" :key="key" :value="key">{{ key }}</option>
        </select>
        <select v-else-if="field.kind === 'stem'" v-model="values[field.key]" :disabled="disabled">
          <option value="">请选择</option>
          <option v-for="name in stemNames" :key="name" :value="name">{{ stemLabels[name] }}</option>
        </select>
        <input v-else v-model.number="values[field.key]" type="number" :min="field.min" :max="field.max" :step="field.step ?? 1" :disabled="disabled" />
      </label>
    </div>

    <label v-if="show('prompt') && draft.op === 'generate'" class="field">
      <span class="fieldLabel">创作灵感</span>
      <textarea v-model="draft.prompt" :disabled="disabled" rows="4" placeholder="描述歌曲主题、曲风氛围、配器或情绪走向…" />
    </label>

    <div v-if="show('lyrics')" class="field">
      <div class="fieldHeader">
        <label :for="lyricsId" class="fieldLabel">歌词</label>
        <div class="lyricTags" aria-label="插入段落标记">
          <button v-for="tag in lyricTags" :key="tag" type="button" :disabled="disabled" @click="appendTag(tag)">+ {{ tag }}</button>
        </div>
      </div>
      <textarea :id="lyricsId" v-model="draft.lyrics" :disabled="disabled" rows="6" placeholder="输入歌词内容，点击右上角标签可快速插入段落结构…" />
    </div>

    <label v-if="show('fullLyrics')" class="field">
      <span class="fieldLabel">替换后的完整歌词</span>
      <textarea v-model="draft.fullLyrics" :disabled="disabled" rows="5" placeholder="输入替换片段后的完整歌词…" />
    </label>

    <details v-if="advancedFields.length" class="advanced">
      <summary>高级参数</summary>
      <div class="advancedGrid">
        <label v-for="field in advancedFields" :key="field.key" class="field">
          <span class="fieldLabel">{{ field.label }}</span>
          <input
            v-model.number="values[field.key]"
            type="number"
            :min="field.key === 'duration' && selected?.music?.modelFamily === 'suno' ? 10 : field.min"
            :max="field.key === 'duration' ? selected?.music?.durationMax ?? 360 : field.max"
            :step="field.step ?? 1"
            :disabled="disabled" />
        </label>
      </div>
    </details>

    <p v-if="sourceError" class="notice errorNotice" role="status">{{ sourceError }}</p>

    <div class="composerSubmit">
      <p class="priceHint" :title="price?.tips">{{ price ? `预计 ${price.price}` : "提交后按站点实际费用结算" }}</p>
      <button
        type="button"
        class="submitButton"
        :disabled="disabled || !!sourceError || (sourceOp && !sourceAudio) || !selected || (draft.op === 'generate' && draft.mode === 'simple' && selected.music?.simpleMode === false)"
        @click="$emit('generate')">
        {{ submitLabel }}
      </button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, useId, watch } from "vue";
import { musicCategories, musicOperations, musicOperationDescriptions, resolveMusicVersionTier, stemNames, stemLabels, type MusicCategory, type MusicDraft, type MusicOperation } from "@coda/music";
import { estimateMediaPrice } from "@coda/media/types";
import type { NodeMediaModel } from "@coda/nodes-scaffold/runtime";
import modelSelect from "@coda/node-shared/modelSelect";
import { musicFields } from "../audioSettings";

const props = defineProps<{ draft: MusicDraft; models: NodeMediaModel[]; disabled: boolean; loading?: boolean; showSources?: boolean; template?: boolean; sourceAudio?: string }>();
defineEmits<{ generate: []; refreshModels: [] }>();
const draft = computed(() => props.draft);
const values = computed(() => props.draft as unknown as Record<string, any>);
const lyricTags = ["Verse", "Chorus", "Bridge", "Outro"];
const lyricsId = useId();
const currentOperation = computed(() => musicOperations.find(item => item.op === draft.value.op) ?? musicOperations[0]);
const activeCategory = computed<MusicCategory>(() => currentOperation.value.category);
// 改编与续写、人声与分轨只使用连线到卡片的音频作为来源；模板页不显示功能分类。
const sourceOp = computed(() => !props.template && (musicCategories.find(item => item.id === activeCategory.value)?.requiresSource ?? false));
function sourceHintText(category: MusicCategory) {
  const label = musicCategories.find(item => item.id === category)?.label ?? "此功能";
  return `请先将音频上传到工作区并连线到此卡片，即可使用「${label}」。`;
}
const categoryOperations = computed(() => {
  const all = musicOperations.filter(item => item.category === activeCategory.value);
  if (props.loading || !props.models.length) return all;
  const supported = all.filter(item => item.op === draft.value.op || props.models.some(model => model.music?.operations.includes(item.op)));
  return supported.length ? supported : all;
});
const available = computed(() => props.models.filter(model => model.music?.operations.includes(draft.value.op)));
const selected = computed(() => available.value.find(model => model.modelId === draft.value.modelId));
const versionTier = computed(() => resolveMusicVersionTier(selected.value?.modelId));
const price = computed(() => estimateMediaPrice(selected.value?.pricing));
const modeDescription = computed(() => {
  if (draft.value.op === "generate") {
    if (draft.value.mode === "simple") {
      return (selected.value?.music?.sources.max ?? 0) > 0
        ? "灵感 / 参考模式：填写风格、歌词或上传参考音频（三者至少填一项）快速创作完整歌曲。"
        : "灵感模式：输入一句话主题或情绪描述，由模型自动编排词曲并生成歌曲。";
    }
    return "自定义模式：自由指定作品名称、音乐风格、歌词与人声参数，精准控制编曲结构。";
  }
  if (draft.value.op === "speech") {
    return draft.value.mode === "simple"
      ? "灵感模式：输入语音场景描述，由模型自动撰写文稿并生成自然语音。"
      : "文稿模式：按你输入的完整文本生成自然朗读或演唱语音，可选背景音乐与语气风格。";
  }
  return musicOperationDescriptions[draft.value.op];
});
const modeSpecs = computed(() => {
  const op = draft.value.op;
  const music = selected.value?.music;
  const specs: string[] = [];
  const acceptFormats = "输入格式：MP3 / WAV / FLAC / M4A / AAC / OGG / OPUS（≤ 20 MB）";

  if (op === "generate") {
    if (draft.value.mode === "simple" && (music?.sources.max ?? 0) > 0) {
      specs.push(`音频输入：可选 0–${music!.sources.max} 段参考音频（≤ 10 分钟）`);
      specs.push(acceptFormats);
    } else {
      specs.push("音频输入：无需音频");
    }
    if (music?.durationMax && show("duration")) {
      specs.push(`可设时长：${music.modelFamily === "suno" ? 10 : 1}–${music.durationMax} 秒`);
    }
    specs.push("输出：MP3（音频编辑可转 WAV）");
  } else if (op === "sounds") {
    specs.push("音频输入：无需音频（描述 ≤ 500 字）");
    specs.push("支持单次音效 / 循环乐段");
    specs.push("输出：MP3（音频编辑可转 WAV）");
  } else if (op === "speech") {
    const maxChars = draft.value.mode === "simple" ? Math.min(3000, music?.promptMax ?? 3000) : (music?.promptMax ?? 5000);
    specs.push(`音频输入：无需音频（${draft.value.mode === "simple" ? "描述" : "文稿"} ≤ ${maxChars} 字）`);
    specs.push("输出：MP3（音频编辑可转 WAV）");
  } else if (op === "lyrics") {
    specs.push(`音频输入：无需音频（主题 ≤ ${music?.promptMax ?? 3000} 字）`);
    specs.push("输出：纯文本歌词");
  } else if (op === "boost_style") {
    specs.push("音频输入：无需音频");
    specs.push("输出：优化后风格文本");
  } else if (op === "cover" || op === "extend") {
    specs.push("音频输入：需 1 段连线音频（≤ 8 分钟）");
    specs.push(acceptFormats);
    specs.push("输出：MP3（音频编辑可转 WAV）");
  } else if (op === "add_vocals") {
    specs.push("音频输入：需 1 段连线伴奏/纯音乐（≤ 10 分钟）");
    specs.push(acceptFormats);
    specs.push("输出：MP3（音频编辑可转 WAV）");
  } else if (op === "add_instrumental") {
    specs.push("音频输入：需 1 段连线干声/清唱（≤ 10 分钟）");
    specs.push(acceptFormats);
    specs.push("输出：MP3（音频编辑可转 WAV）");
  } else if (op === "mashup") {
    specs.push("音频输入：需 2 段音频（连线 1 段 + 上传 1 段，≤ 10 分钟）");
    specs.push(acceptFormats);
    specs.push("输出：MP3（音频编辑可转 WAV）");
  } else if (op === "replace_section") {
    specs.push("音频输入：需 1 段连线音频（≤ 10 分钟，替换区间 ≥ 10 秒）");
    specs.push(acceptFormats);
    specs.push("输出：MP3（音频编辑可转 WAV）");
  } else if (op === "inspire") {
    specs.push("音频输入：需 1–4 段参考音频（连线 1 段 + 可补传 3 段，≤ 10 分钟）");
    specs.push(acceptFormats);
    specs.push("输出：MP3（音频编辑可转 WAV）");
  } else if (op === "vocal_separation") {
    specs.push("音频输入：需 1 段连线音频（≤ 10 分钟）");
    specs.push(acceptFormats);
    specs.push("输出：人声 + 伴奏 2 轨 MP3");
  } else if (op === "stem_separation") {
    specs.push("音频输入：需 1 段连线音频（≤ 10 分钟）");
    specs.push(acceptFormats);
    specs.push("输出：多轨独立乐器 MP3");
  } else if (op === "stem_extract") {
    specs.push("音频输入：需 1 段连线音频（≤ 10 分钟）");
    specs.push(acceptFormats);
    specs.push("输出：指定乐器单轨 MP3");
  }
  return specs;
});
const submitLabel = computed(() => {
  switch (draft.value.op) {
    case "generate": return "开始创作歌曲";
    case "sounds": return "生成音效";
    case "speech": return "生成语音";
    case "lyrics": return "生成歌词";
    case "boost_style": return "优化风格";
    default: return `开始${currentOperation.value.label}`;
  }
});
const sourceError = computed(() => {
  const cap = selected.value?.music?.sources;
  if (!cap || (sourceOp.value && !props.sourceAudio)) return "";
  if (draft.value.op === "generate" && draft.value.mode === "custom") return "";
  const [opMin, opMax] = draft.value.op === "mashup"
    ? [2, 2]
    : draft.value.op === "inspire"
      ? [1, 4]
      : draft.value.op === "generate"
        ? (draft.value.mode === "simple" ? [0, 5] : [0, 0])
        : ["lyrics", "boost_style", "sounds", "speech"].includes(draft.value.op) ? [0, 0] : [1, 1];
  const min = Math.max(opMin, cap.min);
  const max = Math.min(opMax, cap.max);
  if (min > 0 && !cap.upload && !cap.work) {
    return "当前模型或账号服务暂未开放来源音频上传，请确认已登录在线账号并选择支持直连来源的模型";
  }
  const manual = (draft.value.sources ?? []).map(source => source.kind);
  const kinds = sourceOp.value ? ["upload", ...(draft.value.op === "mashup" || draft.value.op === "inspire" ? manual : [])] : manual;
  if (kinds.some(kind => kind === "work")) {
    return "当前直连通道暂不支持历史作品引用，请改用上传音频作为来源";
  }
  if (kinds.some(kind => kind !== "upload") || (kinds.length > 0 && !cap.upload)) {
    return "当前模型暂不支持上传音频作为来源";
  }
  if (draft.value.op === "mashup") {
    if (kinds.length < 2) return sourceOp.value ? "双曲混搭需要 2 份来源音频：已连线 1 份，请在下方再上传并选择 1 份" : "双曲混搭需要 2 份来源音频，请在下方上传并选择 2 份";
    if (kinds.length > 2) return "双曲混搭最多只能选择 2 份来源音频，请移除多余来源";
  }
  if (draft.value.op === "inspire") {
    if (kinds.length < 1) return "参考创作需要 1–4 份来源音频，请在下方上传并选择音频";
    if (kinds.length > 4) return sourceOp.value ? "参考创作最多支持 4 份来源音频（含已连线音频），请移除多余来源" : "参考创作最多只能选择 4 份来源音频，请移除多余来源";
  }
  if (kinds.length < min) return `当前操作至少需要 ${min} 份来源音频`;
  if (kinds.length > max) return max === 0 ? "当前操作不需要来源音频，请移除已选来源" : `当前操作最多支持 ${max} 份来源音频`;
  return "";
});
const visibleFields = computed(() => {
  const spec = musicOperations.find(item => item.op === draft.value.op)!;
  const allowed: readonly string[] = [...spec.required, ...spec.optional];
  const richSimpleGenerate = draft.value.op === "generate" && draft.value.mode === "simple" && (selected.value?.music?.sources.max ?? 0) > 0;
  const simpleSpeech = draft.value.op === "speech" && draft.value.mode === "simple";
  return musicFields.filter(field => allowed.includes(field.key) && selected.value?.music?.supportedParams.includes(field.key)
    && !(richSimpleGenerate && !["prompt", "style", "lyrics", "instrumental"].includes(field.key))
    && !(draft.value.op === "generate" && !richSimpleGenerate && (draft.value.mode === "simple" ? !["prompt", "instrumental", "vocalGender", "soundTempo", "duration"].includes(field.key) : field.key === "prompt"))
    && !(simpleSpeech && ["style", "lyrics", "variety", "vocalGender", "backgroundMusic"].includes(field.key))
    && !(draft.value.instrumental && (draft.value.op === "generate" ? ["lyrics", "vocalGender", "audioWeight"] : ["lyrics", "vocalGender"]).includes(field.key))
    && !(selected.value?.music?.customOnly && ["negativeTags", "vocalGender", "styleWeight", "weirdnessConstraint", "audioWeight", "variety"].includes(field.key))
    && !(field.key === "grabLyrics" && !selected.value?.music?.grabLyrics));
});
const advancedKeys = ["styleWeight", "weirdnessConstraint", "audioWeight", "duration", "variety"];
const workFields = computed(() => visibleFields.value.filter(field => field.kind !== "boolean" && !advancedKeys.includes(field.key) && !["lyrics", "fullLyrics", "vocalGender"].includes(field.key) && !(field.key === "prompt" && draft.value.op === "generate")));
const advancedFields = computed(() => visibleFields.value.filter(field => advancedKeys.includes(field.key) && !(props.template && ["styleWeight", "audioWeight", "variety"].includes(field.key))));
const toggleFields = computed(() => visibleFields.value.filter(field => field.kind === "boolean"));
function show(key: string) { return visibleFields.value.some(field => field.key === key); }
function fieldLabel(key: string, label: string) {
  if (key === "title") return "作品名称";
  if (key === "style") return draft.value.op === "speech" ? "语气 / 音色描述" : "音乐风格";
  if (key === "prompt") return draft.value.op === "speech" ? (draft.value.mode === "simple" ? "场景描述" : "朗读文稿") : draft.value.op === "replace_section" ? "替换片段歌词" : "描述";
  return label;
}
function fieldPlaceholder(key: string) {
  if (key === "prompt") {
    if (draft.value.op === "speech") return draft.value.mode === "simple" ? "描述语音场景，模型将自动撰写朗读文稿…" : "输入待朗读或演唱的文本内容…";
    if (draft.value.op === "replace_section") return "输入要替换该片段的新歌词…";
    if (draft.value.op === "lyrics") return selected.value?.music?.promptMax ? `输入歌词主题或故事梗概（最多 ${selected.value.music.promptMax} 字）…` : "输入歌词主题或故事梗概…";
    if (draft.value.op === "sounds") return "描述想要的音效或采样特征（最多 500 字）…";
  }
  if (key === "style" && draft.value.op === "speech") return "输入语气、音色、情绪或场景风格…";
  return "输入风格、乐器或情绪描述…";
}
function appendTag(tag: string) { draft.value.lyrics = `${draft.value.lyrics?.trimEnd() ?? ""}${draft.value.lyrics?.trim() ? "\n" : ""}[${tag}]\n`; }
function selectOperation(value: string) {
  const spec = musicOperations.find(item => item.op === value);
  const op = spec?.op as MusicOperation | undefined;
  if (!op || op === draft.value.op) return;
  const currentModel = draft.value.modelId;
  draft.value.op = op;
  if (op === "speech") draft.value.mode = "custom";
  if (!props.models.some(model => model.modelId === currentModel && model.music?.operations.includes(op))) {
    draft.value.modelId = props.models.find(model => model.music?.operations.includes(op))?.modelId ?? "";
  }
}
function selectCategory(category: MusicCategory) {
  const next = musicOperations.find(item => item.category === category && props.models.some(model => model.music?.operations.includes(item.op))) ?? musicOperations.find(item => item.category === category);
  if (next) selectOperation(next.op);
}
// 当前模型存在但不支持此功能时改选支持的模型；模型暂未出现在目录中时保留原选择。
watch(available, models => {
  const current = draft.value.modelId;
  if (models.length && (!current || (props.models.some(model => model.modelId === current) && !models.some(model => model.modelId === current)))) draft.value.modelId = models[0]!.modelId;
}, { immediate: true });
watch(() => [draft.value.modelId, selected.value?.music] as const, ([, capabilities]) => {
  if (!capabilities) return;
  const variants = capabilities.variants;
  if (!variants?.length) delete draft.value.variantId;
  else if (!variants.some(variant => variant.id === draft.value.variantId)) draft.value.variantId = capabilities.defaultVariantId ?? variants[0]!.id;
  if (draft.value.op === "generate" && (capabilities.customOnly || capabilities.simpleMode === false)) draft.value.mode = "custom";
  if (draft.value.op === "speech") {
    if (capabilities.simpleMode !== true && draft.value.mode === "simple") draft.value.mode = "custom";
    else if (capabilities.simpleMode === true && !draft.value.mode) draft.value.mode = "custom";
  }
  if (capabilities.instrumentalOnly) draft.value.instrumental = true;
}, { immediate: true, flush: "sync" });
</script>

<style scoped lang="scss">
.musicComposer {
  display: flex;
  flex-direction: column;
  gap: 12px;
  max-height: 62vh;
  overflow-x: hidden;
  overflow-y: auto;
  color: var(--uiTextPrimary, var(--el-text-color-primary));
  font-size: 12px;
  line-height: 1.5;

  button,
  input,
  select,
  textarea {
    font: inherit;
  }

  button {
    cursor: pointer;
    border: 0;
    transition: background-color 140ms ease, color 140ms ease;

    &:focus-visible {
      outline: 2px solid var(--uiBrandFill, var(--el-color-primary));
      outline-offset: 1px;
    }

    &:disabled {
      cursor: not-allowed;
      opacity: 0.45;
    }
  }

  .tierBadge {
    padding: 1px 7px;
    border-radius: 6px;
    background: var(--uiBrandTint, var(--el-color-primary-light-9));
    color: var(--uiBrandText, var(--el-color-primary));
    font-size: 11px;
    font-weight: 500;
    line-height: 16px;
    white-space: nowrap;
  }

  .fieldLabel,
  .rowLabel {
    color: var(--uiTextSecondary, var(--el-text-color-secondary));
    font-size: 12px;
    line-height: 16px;
    font-weight: 500;
    white-space: nowrap;
  }

  .segmentedControl {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 3px;
    border-radius: var(--uiRadiusSm, 8px);
    background: var(--uiFillDefault, var(--el-fill-color));

    button {
      padding: 5px 11px;
      border-radius: 6px;
      color: var(--uiTextSecondary, var(--el-text-color-regular));
      background: transparent;
      white-space: nowrap;
      font-weight: 500;

      &:hover:not(:disabled) {
        color: var(--uiTextPrimary, var(--el-text-color-primary));
      }

      &.selected,
      &[aria-pressed="true"] {
        color: var(--uiTextPrimary, var(--el-text-color-primary));
        background: var(--uiBgElevated, var(--el-bg-color));
        box-shadow: 0 1px 2px rgba(0, 0, 0, 0.08);
      }
    }
  }

  .pillGroup {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    min-width: 0;

    button {
      padding: 5px 12px;
      border-radius: var(--uiRadiusSm, 8px);
      color: var(--uiTextSecondary, var(--el-text-color-regular));
      background: var(--uiFillDefault, var(--el-fill-color));
      white-space: nowrap;
      font-weight: 500;

      &:hover:not(:disabled) {
        color: var(--uiTextPrimary, var(--el-text-color-primary));
        background: var(--uiFillStrong, var(--el-fill-color-dark));
      }

      &[aria-pressed="true"] {
        color: var(--uiBrandText, var(--el-color-primary));
        background: var(--uiBrandTint, var(--el-color-primary-light-9));
      }
    }
  }

  .topControls {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding-bottom: 10px;
    border-bottom: 1px solid var(--uiBorderSubtle, var(--el-border-color-lighter));

    .categoryBar {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 8px 12px;
    }

    .opRow {
      display: flex;
      align-items: center;
      gap: 10px;
    }

    .opGuide {
      display: flex;
      flex-direction: column;
      gap: 6px;
      padding: 8px 10px;
      border-radius: var(--uiRadiusSm, 8px);
      background: var(--uiFillSubtle, var(--el-fill-color-light));

      .opDescription {
        margin: 0;
        color: var(--uiTextPrimary, var(--el-text-color-primary));
        font-size: 12px;
        line-height: 1.5;
      }

      .opSpecList {
        display: flex;
        flex-wrap: wrap;
        gap: 6px;
      }

      .opSpecChip {
        padding: 2px 7px;
        border-radius: 6px;
        background: var(--uiBgElevated, var(--el-bg-color));
        color: var(--uiTextSecondary, var(--el-text-color-secondary));
        font-size: 11px;
        line-height: 16px;
        font-variant-numeric: tabular-nums;
      }
    }
  }

  .modelControlRow {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 10px 14px;

    .modelField {
      flex: 1 1 200px;
      min-width: 180px;
    }

    .compactField {
      flex: 0 0 auto;
      width: auto;
    }

    .modeInline {
      display: flex;
      align-items: center;
      gap: 6px;
    }
  }

  .toggleChip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    padding: 0 11px;
    border-radius: var(--uiRadiusSm, 8px);
    background: var(--uiFillDefault, var(--el-fill-color));
    color: var(--uiTextSecondary, var(--el-text-color-regular));
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    user-select: none;
    transition: background-color 140ms ease, color 140ms ease;

    input {
      width: 13px;
      height: 13px;
      margin: 0;
      accent-color: var(--uiBrandFill, var(--el-color-primary));
      cursor: inherit;
    }

    &:hover:not(.disabled) {
      color: var(--uiTextPrimary, var(--el-text-color-primary));
      background: var(--uiFillStrong, var(--el-fill-color-dark));
    }

    &.checked {
      color: var(--uiBrandText, var(--el-color-primary));
      background: var(--uiBrandTint, var(--el-color-primary-light-9));
    }

    &.disabled {
      opacity: 0.45;
      cursor: not-allowed;
    }
  }

  .checkRow {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .flatBlock {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-top: 10px;
    border-top: 1px solid var(--uiBorderSubtle, var(--el-border-color-lighter));

    .blockHeader {
      display: flex;
      align-items: center;
      justify-content: space-between;
    }
  }

  .workGrid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 10px 12px;

    .fullSpan {
      grid-column: 1 / -1;
    }
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
    width: 100%;
    min-width: 0;
    box-sizing: border-box;

    .fieldHeader {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: 6px;
    }

    > input,
    > select,
    > textarea {
      box-sizing: border-box;
      width: 100%;
      min-width: 0;
      padding: 7px 10px;
      border: 0;
      border-radius: var(--uiRadiusSm, 8px);
      color: var(--uiTextPrimary, var(--el-text-color-primary));
      background: var(--uiFillDefault, var(--el-fill-color));
      transition: background-color 140ms ease;

      &::placeholder {
        color: var(--uiTextTertiary, var(--el-text-color-placeholder));
      }

      &:hover:not(:disabled),
      &:focus,
      &:focus-visible {
        outline: none;
        background: var(--uiFillStrong, var(--el-fill-color-dark));
      }
    }

    > input,
    > select {
      height: 30px;
    }

    > textarea {
      resize: vertical;
      line-height: 1.55;
    }

    :deep(.modelSelect),
    :deep(.el-select__wrapper),
    :deep(.el-select__selection) {
      width: 100%;
      max-width: 100%;
      min-width: 0;
      box-sizing: border-box;
      overflow: hidden;
    }

    :deep(.el-select__wrapper) {
      min-height: 30px;
      height: 30px;
    }
  }

  .lyricTags {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;

    button {
      padding: 3px 8px;
      border-radius: 6px;
      color: var(--uiTextSecondary, var(--el-text-color-regular));
      background: var(--uiFillDefault, var(--el-fill-color));
      font-size: 11px;

      &:hover:not(:disabled) {
        color: var(--uiTextPrimary, var(--el-text-color-primary));
        background: var(--uiFillStrong, var(--el-fill-color-dark));
      }
    }
  }

  .advanced {
    padding-top: 8px;
    border-top: 1px solid var(--uiBorderSubtle, var(--el-border-color-lighter));

    summary {
      cursor: pointer;
      color: var(--uiTextSecondary, var(--el-text-color-regular));
      font-weight: 500;
      user-select: none;

      &:hover {
        color: var(--uiTextPrimary, var(--el-text-color-primary));
      }
    }

    .advancedGrid {
      display: grid;
      grid-template-columns: repeat(auto-fit, minmax(110px, 1fr));
      gap: 10px;
      margin-top: 10px;
    }
  }

  .notice {
    margin: 0;
    color: var(--uiTextSecondary, var(--el-text-color-secondary));
    line-height: 1.5;

    &.errorNotice {
      padding: 6px 10px;
      border-radius: var(--uiRadiusSm, 8px);
      color: var(--uiDangerText, var(--el-color-danger));
      background: var(--uiDangerTint, var(--el-color-danger-light-9));
    }
  }

  .composerSubmit {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding-top: 10px;
    border-top: 1px solid var(--uiBorderSubtle, var(--el-border-color-lighter));

    .priceHint {
      margin: 0;
      color: var(--uiTextSecondary, var(--el-text-color-secondary));
      font-variant-numeric: tabular-nums;
    }

    .submitButton {
      flex-shrink: 0;
      height: 32px;
      padding: 0 18px;
      border-radius: var(--uiRadiusSm, 8px);
      color: #ffffff;
      background: var(--uiBrandFill, var(--el-color-primary));
      font-weight: 500;

      &:hover:not(:disabled),
      &:focus-visible:not(:disabled) {
        outline: none;
        background: var(--uiBrandFillHover, var(--el-color-primary-light-3));
      }

      &:active:not(:disabled) {
        background: var(--uiBrandFillPressed, var(--el-color-primary-dark-2));
      }
    }
  }

  @media (max-width: 560px) {
    .workGrid {
      grid-template-columns: minmax(0, 1fr);
    }
  }
}
</style>
