<template>
  <section class="sifengPanel" :aria-busy="loading">
    <button
      v-if="feature && !state.enabled"
      type="button"
      class="actionButton"
      :disabled="disabled || loading"
      @click="run(() => enableSifeng(draft, state, dictionary))">
      司凤化
    </button>
    <template v-if="state.enabled">
      <div class="sifengPresetBlock">
        <div class="presetHeaderRow">
          <div class="sifengField">
            <span class="fieldLabel">曲风</span>
            <div class="choiceRow" role="group" aria-label="司凤化曲风">
              <button
                v-for="item in sifengStylePresets"
                :key="item.id"
                type="button"
                :aria-pressed="preset === item.id"
                :disabled="disabled"
                @click="preset = item.id">
                {{ item.label }}
              </button>
            </div>
          </div>
          <div class="sifengActions">
            <button type="button" class="actionButton" :disabled="disabled" @click="run(() => loadSifengSample(draft, state, dictionary))">填入示例歌词</button>
            <button v-if="netease" type="button" class="actionButton" :disabled="disabled" @click="$emit('netease')">网易云取词</button>
          </div>
        </div>
        <p v-if="currentPreset?.hint" class="presetHint">{{ currentPreset.hint }}</p>
      </div>

      <div class="sifengControlRow">
        <div class="sifengField">
          <span class="fieldLabel">歌词处理</span>
          <div class="choiceRow" role="group" aria-label="歌词处理">
            <button type="button" :aria-pressed="mode === 'homophone'" :disabled="disabled" @click="mode = 'homophone'">同音替换</button>
            <button type="button" :aria-pressed="mode === 'pinyin'" :disabled="disabled" @click="mode = 'pinyin'">替换拼音 / 罗马音</button>
            <button type="button" :aria-pressed="mode === 'structure'" :disabled="disabled" @click="mode = 'structure'">整理歌词</button>
          </div>
        </div>
        <div class="sifengField">
          <span class="fieldLabel">变化程度</span>
          <div class="choiceRow" role="group" aria-label="变化程度">
            <button v-for="item in varietyOptions" :key="item.value" type="button" :aria-pressed="variety === item.value" :disabled="disabled" @click="variety = item.value">{{ item.label }}</button>
          </div>
        </div>
      </div>

      <div class="sifengTuningGrid">
        <label class="sifengField">
          <span class="fieldLabel">风格影响度（%）</span>
          <input v-model.number="stylePercent" type="number" min="0" max="100" :disabled="disabled" />
        </label>
        <label class="sifengField">
          <span class="fieldLabel">原曲影响度（%）</span>
          <input v-model.number="audioPercent" type="number" min="0" max="100" :disabled="disabled" />
        </label>
      </div>

      <p v-if="loading" class="statusNote" role="status">正在加载日文读音资源，完成前不能提交。</p>
      <template v-else-if="state.previous?.japanesePending">
        <p v-if="dictionaryError" class="sifengError" role="alert">{{ dictionaryError }}，完成前不能提交。</p>
        <p v-else class="statusNote" role="status">日文读音资源尚未就绪，完成前不能提交。</p>
        <button v-if="dictionaryError" type="button" class="actionButton" :disabled="!featureReady || !feature" @click="loadDictionary">重试加载日文读音资源</button>
      </template>
      <p v-if="error" class="sifengError" role="alert">{{ error }}</p>
    </template>
  </section>
</template>

<script lang="ts">
import type { LyricsDictionaries } from "@coda/music/lyrics";

let cachedJapanese: LyricsDictionaries["japanese"] | undefined;
</script>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import type { MusicDraft } from "@coda/music";
import { containsJapanese, ensureJapaneseDictionary, sifengStylePresets } from "@coda/music/lyrics";
import { createSifengDraftState, disableSifeng, editSifengLyrics, enableSifeng, loadSifengSample, refreshSifeng, setSifengMode, setSifengPreset } from "@coda/music/sifengDraft";
import type { SifengDraftState } from "@coda/music/sifengDraft";

const props = withDefaults(defineProps<{ draft: MusicDraft; state?: SifengDraftState; disabled?: boolean; feature?: boolean; featureReady?: boolean; netease?: boolean; assetBase: string }>(), { disabled: false, feature: false, featureReady: true, netease: false, state: createSifengDraftState });
const emit = defineEmits<{ netease: []; error: [message: string] }>();
const draft = computed(() => props.draft);
const state = computed(() => props.state);
const loading = ref(false);
const error = ref("");
const dictionaryError = ref("");
const dictionary = ref<LyricsDictionaries>(cachedJapanese ? { japanese: cachedJapanese } : {});
let loadRevision = 0;
const currentPreset = computed(() => sifengStylePresets.find(item => item.id === state.value.preset));
const preset = computed({ get: () => state.value.preset, set: value => run(() => setSifengPreset(value, draft.value, state.value, dictionary.value)) });
const mode = computed({ get: () => state.value.mode ?? "homophone", set: value => run(() => setSifengMode(value, draft.value, state.value, dictionary.value)) });
const stylePercent = computed({ get: () => Math.round((draft.value.styleWeight ?? 0) * 100), set: value => { draft.value.styleWeight = Math.min(100, Math.max(0, value)) / 100; } });
const audioPercent = computed({ get: () => Math.round((draft.value.audioWeight ?? 0) * 100), set: value => { draft.value.audioWeight = Math.min(100, Math.max(0, value)) / 100; } });
const variety = computed({ get: () => draft.value.variety ?? 0, set: value => { draft.value.variety = value; } });
const varietyOptions = [{ value: 0, label: "关闭" }, { value: 1, label: "标准" }, { value: 2, label: "高" }, { value: 3, label: "更高" }, { value: 4, label: "最高" }] as const;

function run(action: () => unknown) {
  try {
    error.value = "";
    action();
  } catch (cause) {
    error.value = cause instanceof Error ? cause.message : String(cause);
    emit("error", error.value);
  }
}

function selectPreset(id: SifengDraftState["preset"]) {
  run(() => {
    if (!state.value.enabled) enableSifeng(draft.value, state.value, dictionary.value);
    setSifengPreset(id, draft.value, state.value, dictionary.value);
  });
}

function loadSample() {
  run(() => {
    if (!state.value.enabled) enableSifeng(draft.value, state.value, dictionary.value);
    loadSifengSample(draft.value, state.value, dictionary.value);
  });
}

function editLyrics(text: string) {
  run(() => editSifengLyrics(text, draft.value, state.value, dictionary.value));
}

defineExpose({ selectPreset, loadSample, editLyrics });

async function loadDictionary() {
  if (loading.value || !props.featureReady || !props.feature || !state.value.enabled) return;
  const currentDraft = draft.value;
  const currentState = state.value;
  const pending = currentState.previous;
  const source = currentState.source;
  const mode = currentState.mode;
  const lyrics = currentDraft.lyrics;
  const revision = ++loadRevision;
  dictionaryError.value = "";
  loading.value = true;
  try {
    const loaded = dictionary.value.japanese ?? await ensureJapaneseDictionary(async asset => {
      const response = await fetch(`${props.assetBase}/${asset}`, { credentials: "same-origin" });
      if (!response.ok) throw new Error("日文读音资源加载失败，请稍后重试");
      return response.arrayBuffer();
    });
    cachedJapanese = loaded;
    if (revision !== loadRevision) return;
    dictionary.value = { ...dictionary.value, japanese: loaded };
    if (pending?.japanesePending && draft.value === currentDraft && state.value === currentState && currentState.enabled && currentState.previous === pending && currentState.source === source && currentState.mode === mode && currentDraft.lyrics === lyrics && lyrics === pending.result) {
      refreshSifeng(currentDraft, currentState, dictionary.value, true);
    }
  } catch (cause) {
    if (revision === loadRevision) {
      dictionaryError.value = cause instanceof Error ? cause.message : String(cause);
      emit("error", dictionaryError.value);
    }
  } finally {
    if (revision === loadRevision) {
      loading.value = false;
      if (!dictionaryError.value && dictionary.value.japanese && state.value.enabled && state.value.previous?.japanesePending && draft.value.lyrics === state.value.previous.result && state.value.previous !== pending) void loadDictionary();
    }
  }
}

watch(() => [draft.value, state.value, props.featureReady, props.feature] as const, ([currentDraft, currentState, ready, enabled]) => {
  loadRevision++;
  loading.value = false;
  dictionaryError.value = "";
  if (ready && !enabled && currentState.enabled) disableSifeng(currentDraft, currentState);
}, { immediate: true, flush: "sync" });
watch(() => [draft.value, state.value, props.featureReady, props.feature, state.value.enabled, state.value.previous?.japanesePending] as const, ([, , ready, enabled, active, pending]) => {
  if (ready && enabled && active && pending && !dictionaryError.value) void loadDictionary();
}, { immediate: true });
watch([() => props.featureReady, () => props.feature, () => state.value.enabled, () => state.value.source], ([ready, feature, enabled, source]) => {
  if (ready && feature && enabled && containsJapanese(source) && !dictionary.value.japanese && !loading.value) void loadDictionary();
}, { immediate: true });
watch(() => draft.value.lyrics, (value, previous) => {
  if (!state.value.enabled || value === previous || value === state.value.previous?.result) return;
  run(() => editSifengLyrics(value ?? "", draft.value, state.value, dictionary.value));
});
onBeforeUnmount(() => { loadRevision++; loading.value = false; });
</script>

<style scoped lang="scss">
.sifengPanel {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace10);
  padding-top: var(--uiSpace10);
  font-size: var(--uiFontLabel);

  button,
  input {
    font: inherit;
  }

  .fieldLabel {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    font-weight: 500;
    white-space: nowrap;
  }

  .sifengPresetBlock {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);

    .presetHeaderRow {
      display: flex;
      flex-wrap: wrap;
      align-items: flex-end;
      justify-content: space-between;
      gap: var(--uiSpace8) var(--uiSpace12);
    }

    .presetHint {
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
    }
  }

  .sifengActions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace6);
  }

  .actionButton {
    height: 30px;
    padding: 0 12px;
    border: 0;
    border-radius: var(--uiRadiusFull);
    color: var(--uiTextPrimary);
    background: var(--uiFillDefault);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover:not(:disabled) {
      background: var(--uiFillStrong);
    }

    &:focus-visible:not(:disabled) {
      outline: none;
      background: var(--uiBrandTintStrong);
    }

    &:disabled {
      cursor: not-allowed;
      opacity: 0.4;
    }
  }

  .sifengControlRow {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: var(--uiSpace10) 14px;
  }

  .sifengTuningGrid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: var(--uiSpace10) var(--uiSpace12);
  }

  .sifengField {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    min-width: 0;

    > input {
      box-sizing: border-box;
      width: 100%;
      height: 30px;
      padding: 0 12px;
      border: 0;
      border-radius: var(--uiRadiusControl);
      color: var(--uiTextPrimary);
      background: var(--uiFillDefault);
      caret-color: var(--uiBrand);
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

      &:hover:not(:disabled) {
        background: var(--uiFillStrong);
      }

      &:focus,
      &:focus-visible {
        outline: none;
        background: var(--uiBgElevated);
        box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
      }
    }
  }

  .choiceRow {
    box-sizing: border-box;
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace2);
    width: fit-content;
    max-width: 100%;
    padding: var(--uiSpace2);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);

    button {
      flex: 0 0 auto;
      padding: 5px 12px;
      border: 0;
      border-radius: var(--uiRadiusFull);
      white-space: nowrap;
      color: var(--uiTextSecondary);
      background: transparent;
      font-weight: 500;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover:not(:disabled) {
        color: var(--uiTextPrimary);
      }

      &:focus-visible:not(:disabled) {
        outline: none;
        background: var(--uiBrandTintStrong);
        color: var(--uiTextPrimary);
      }

      &[aria-pressed="true"] {
        color: var(--uiTextPrimary);
        background: var(--uiBgElevated);
        box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
      }

      &:disabled {
        cursor: not-allowed;
        opacity: 0.4;
      }
    }
  }

  .statusNote {
    margin: 0;
    color: var(--uiTextSecondary);
  }

  .sifengError {
    margin: 0;
    padding: 6px 10px;
    border-radius: var(--uiRadiusSm);
    color: var(--uiDangerText);
    background: var(--uiDangerTint);
  }
}
</style>
