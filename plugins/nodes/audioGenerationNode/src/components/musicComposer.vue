<template>
  <composerPanel>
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

    <musicEditor v-model:mode="draft.mode" :draft="draft" :fields="visibleFields" :music="selected?.music"
      :operation="draft.op" :disabled="disabled" :template="template">
      <template #model>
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
            noDataText="当前操作未找到可用的音乐模型，请重新展开列表刷新，或在「设置 → 模型供应商」添加离线模型"
            placement="top-start"
            iconModel="quanyin"
            @visibleChange="visible => visible && $emit('refreshModels')" />
        </div>
      </template>
      <p v-if="!loading && !available.length" class="notice" role="status">当前操作未找到可用的音乐模型，请重新展开列表刷新，或在「设置 → 模型供应商」添加离线模型。</p>

      <slot name="sifeng" />

      <div v-if="sourceOp || (showSources && (template || !(draft.op === 'generate' && draft.mode === 'custom')))" class="flatBlock">
        <div class="blockHeader">
          <span class="fieldLabel">来源音频</span>
        </div>
        <p v-if="sourceOp" class="notice" role="status">{{ sourceAudio ? (draft.op === 'mashup' ? `已连线第 1 份音频「${sourceAudio}」，请在下方上传并选择第 2 份音频` : draft.op === 'inspire' ? `已连线第 1 份音频「${sourceAudio}」，可在下方继续上传最多 3 份参考音频（共 1–4 份）` : `使用已连线音频「${sourceAudio}」`) : sourceHintText(activeCategory) }}</p>
        <p v-else-if="draft.op === 'generate' && draft.mode === 'simple' && (selected?.music?.sources.max ?? 0) > 0" class="notice" role="status">可选上传最多 {{ selected?.music?.sources.max }} 份参考音频；灵感模式需至少填写风格、歌词或上传参考音频之一。</p>
        <slot v-if="showSources && (!sourceOp || draft.op === 'mashup' || draft.op === 'inspire')" name="sources" />
      </div>
    </musicEditor>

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
  </composerPanel>
</template>

<script setup lang="ts">
import { computed, watch } from "vue";
import { musicCategories, musicOperations, musicOperationDescriptions, resolveMusicVersionTier, type MusicCategory, type MusicDraft, type MusicOperation } from "@coda/music";
import { estimateMediaPrice } from "@coda/media/types";
import { peerModels, resolveModelChoice, type NodeMediaModel } from "@coda/nodes-scaffold/runtime";
import modelSelect from "@coda/node-shared/modelSelect";
import composerPanel from "@coda/canvas/musicComposer";
import musicEditor from "@coda/canvas/musicEditor";
import { visibleMusicFields } from "@coda/canvas/music";

const props = defineProps<{ draft: MusicDraft; models: NodeMediaModel[]; disabled: boolean; loading?: boolean; showSources?: boolean; template?: boolean; sourceAudio?: string }>();
defineEmits<{ generate: []; refreshModels: [] }>();
const draft = computed(() => props.draft);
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
const selected = computed(() => resolveModelChoice(draft.value.modelId, available.value));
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
const visibleFields = computed(() => visibleMusicFields(selected.value?.music, draft.value.op, draft.value.mode, draft.value.instrumental));
function show(key: string) { return visibleFields.value.some(field => field.key === key); }
function selectOperation(value: string) {
  const spec = musicOperations.find(item => item.op === value);
  const op = spec?.op as MusicOperation | undefined;
  if (!op || op === draft.value.op) return;
  draft.value.op = op;
  if (op === "speech") draft.value.mode = "custom";
  if (!resolveModelChoice(draft.value.modelId, props.models)?.music?.operations.includes(op)) useSupported(props.models.filter(model => model.music?.operations.includes(op)));
}
function selectCategory(category: MusicCategory) {
  const next = musicOperations.find(item => item.category === category && props.models.some(model => model.music?.operations.includes(item.op))) ?? musicOperations.find(item => item.category === category);
  if (next) selectOperation(next.op);
}
// 原来选的是关联账号的模型时只在那个账号里改选，没有就保留原选择等主人重选，不换成别的付费账号。
function useSupported(models: NodeMediaModel[]) {
  const next = peerModels(draft.value.modelId, models)[0];
  if (next) draft.value.modelId = next.modelId;
}
// 当前模型存在但不支持此功能时改选支持的模型；模型暂未出现在目录中时保留原选择。
watch(available, models => {
  const current = draft.value.modelId;
  if (!current || (resolveModelChoice(current, props.models) && !resolveModelChoice(current, models))) useSupported(models);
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
  .tierBadge {
    padding: 1px var(--uiSpace8);
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrandTint);
    color: var(--uiBrandText);
    font-size: var(--uiFontCaption);
    font-weight: 500;
    line-height: var(--uiLineCaption);
    white-space: nowrap;
  }

  .pillGroup {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace6);
    min-width: 0;

    button {
      padding: 5px 12px;
      border-radius: var(--uiRadiusFull);
      color: var(--uiTextSecondary);
      background: var(--uiFillDefault);
      white-space: nowrap;
      font-weight: 500;

      &:hover:not(:disabled) {
        color: var(--uiTextPrimary);
        background: var(--uiFillStrong);
      }

      &[aria-pressed="true"] {
        color: var(--uiTextPrimary);
        background: var(--uiFillStrong);
      }
    }
  }

  .topControls {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace10);

    .categoryBar {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace8) var(--uiSpace12);
    }

    .opRow {
      display: flex;
      align-items: center;
      gap: var(--uiSpace10);
    }

    .opGuide {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace6);
      padding: var(--uiSpace8) var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);

      .opDescription {
        margin: 0;
        color: var(--uiTextPrimary);
        font-size: var(--uiFontLabel);
        line-height: 1.5;
      }

      .opSpecList {
        display: flex;
        flex-wrap: wrap;
        gap: var(--uiSpace6);
      }

      .opSpecChip {
        padding: 2px var(--uiSpace8);
        border-radius: var(--uiRadiusSm);
        background: var(--uiBgElevated);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-variant-numeric: tabular-nums;
      }
    }
  }

  .flatBlock {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    padding-top: var(--uiSpace4);

    .blockHeader {
      display: flex;
      align-items: center;
      justify-content: space-between;
    }
  }

  .notice {
    margin: 0;
    color: var(--uiTextSecondary);
    line-height: 1.5;

    &.errorNotice {
      padding: 6px 10px;
      border-radius: var(--uiRadiusSm);
      color: var(--uiDangerText);
      background: var(--uiDangerTint);
    }
  }

}
</style>
