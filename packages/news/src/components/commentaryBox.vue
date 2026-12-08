<template>
  <section class="commentaryBox" :class="{ isStreaming }">
    <div class="glowWrap">
      <component :is="glowField" v-if="glowField" :on="isStreaming" :live="isStreaming" :radius="16" />
      <div class="commentarySurface">
        <div class="commentaryHead">
          <div class="tonePills" role="tablist" aria-label="AI 锐评口吻">
            <button
              v-for="tone in toneOptions"
              :key="tone.id"
              type="button"
              role="tab"
              class="tonePill"
              :class="{ active: activeTone === tone.id, cached: isToneCached(tone.id) }"
              :aria-selected="activeTone === tone.id"
              @click="selectTone(tone.id)">
              <span>{{ tone.label }}</span>
              <span v-if="isToneCached(tone.id)" class="cachedDot" aria-hidden="true" />
            </button>
          </div>

          <div class="headControls">
            <component
              :is="selectBox"
              v-if="modelOptions.length > 0"
              v-model="selectedModel"
              size="small"
              ariaLabel="选择伴读模型"
              class="modelSelect">
              <component
                :is="selectOption"
                v-for="model in modelOptions"
                :key="model.id"
                :value="model.id"
                :label="model.label" />
            </component>
            <span v-else class="offlineModelBadge">离线模式</span>

            <component
              :is="actionButton"
              variant="ghost"
              size="compact"
              iconOnly
              :loading="isStreaming"
              :aria-label="currentEntry?.content ? '重新生成锐评' : '生成锐评'"
              title="生成 / 刷新锐评"
              @click="generate(true)">
              <icon-refresh :size="15" aria-hidden="true" />
            </component>
          </div>
        </div>

        <div v-if="isStreaming" class="streamingMeta">
          <component :is="thinkingOrb" v-if="thinkingOrb" />
          <component :is="spinnerIcon" v-else :size="14" />
          <span>{{ activeToneMeta.streamingHint }}</span>
        </div>

        <div v-if="currentEntry?.error" class="errorState" role="alert">
          <span>{{ currentEntry.error }}</span>
          <component :is="actionButton" variant="secondary" size="compact" @click="generate(true)">重试</component>
        </div>

        <div v-else-if="currentEntry?.content" class="commentaryBody">
          <component
            :is="messageMarkdown"
            :content="currentEntry.content"
            :streaming="isStreaming"
            :remoteImages="false"
            :localFiles="false" />
          <div class="commentaryFoot">
            <span>{{ currentEntry.cached ? "已从本地缓存读取" : (currentEntry.modelId ? "实时伴读生成" : "离线结构化速览") }}</span>
          </div>
        </div>

        <div v-else class="idlePrompt">
          <span>{{ activeToneMeta.idleHint }}</span>
          <component :is="actionButton" variant="ink" size="small" @click="generate(false)">
            <icon-sparkles :size="14" aria-hidden="true" />
            <span>生成{{ activeToneMeta.label }}</span>
          </component>
        </div>
      </div>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, watch } from "vue";
import { IconRefresh, IconSparkles } from "@tabler/icons-vue";
import type { NewsItem, NewsTone } from "@coda/contracts/news";
import { useNewsHost } from "../host";
import { commentaryKey, useNewsStore } from "../store";

const props = defineProps<{ item: NewsItem }>();

const host = useNewsHost();
const store = useNewsStore();

const actionButton = host.components.actionButton;
const glowField = host.components.glowField;
const messageMarkdown = host.components.messageMarkdown;
const selectBox = host.components.selectBox;
const selectOption = host.components.selectOption;
const spinnerIcon = host.components.spinnerIcon;
const thinkingOrb = host.components.thinkingOrb;

const toneOptions: Array<{ id: NewsTone; label: string; idleHint: string; streamingHint: string }> = [
  { id: "gossip", label: "一句话吃瓜", idleHint: "用大白话提炼这件事的核心看点与影响", streamingHint: "正在提炼吃瓜要点…" },
  { id: "roast", label: "极客毒舌", idleHint: "从工程师视角犀利吐槽炒作点与真实门槛", streamingHint: "正在组织毒舌锐评…" },
  { id: "deep", label: "技术深挖", idleHint: "拆解架构细节、竞品对比与工程可落地性", streamingHint: "正在深挖技术细节…" },
];

const activeTone = computed(() => store.state.selectedTone);
const activeToneMeta = computed(() => toneOptions.find(t => t.id === activeTone.value) ?? toneOptions[0]);
const modelOptions = computed(() => host.availableModels.value);

const selectedModel = computed({
  get: () => store.state.selectedModelId || host.defaultModelId.value || "",
  set: value => { store.state.selectedModelId = value; },
});

const currentEntry = computed(() =>
  store.state.commentaryByKey[commentaryKey(props.item.id, "commentary", activeTone.value)],
);
const isStreaming = computed(() => currentEntry.value?.status === "streaming");

function isToneCached(tone: NewsTone): boolean {
  if (props.item.cachedTones?.includes(tone)) return true;
  const entry = store.state.commentaryByKey[commentaryKey(props.item.id, "commentary", tone)];
  return Boolean(entry?.status === "done" && entry.content);
}

function selectTone(tone: NewsTone) {
  store.state.selectedTone = tone;
  if (isToneCached(tone) && !currentEntry.value) {
    void generate(false);
  }
}

function generate(forceRefresh: boolean) {
  void store.requestCommentary(props.item.id, {
    kind: "commentary",
    tone: activeTone.value,
    modelId: selectedModel.value || undefined,
    forceRefresh,
  });
}

watch(
  () => [props.item.id, activeTone.value] as const,
  ([itemId, tone]) => {
    const key = commentaryKey(itemId, "commentary", tone);
    if (!store.state.commentaryByKey[key] && props.item.cachedTones?.includes(tone)) {
      void store.requestCommentary(itemId, {
        kind: "commentary",
        tone,
        modelId: selectedModel.value || undefined,
      });
    }
  },
  { immediate: true },
);
</script>

<style scoped lang="scss">
.commentaryBox {
  position: relative;
  min-width: 0;

  .glowWrap {
    position: relative;
    border-radius: var(--uiRadiusMd);
  }

  .commentarySurface {
    position: relative;
    z-index: 1;
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace10);
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);
  }

  &.isStreaming .commentarySurface {
    background: var(--uiBgElevated);
    box-shadow: none;
  }

  .commentaryHead {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }

  .tonePills {
    display: inline-flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace4);
  }

  .tonePill {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    height: var(--uiControlDense);
    padding: 0 var(--uiSpace10);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    font-weight: 500;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover:not(.active) {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &.active {
      background: var(--uiFillStrong);
      color: var(--uiTextPrimary);
      font-weight: 600;
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
    }
  }

  .cachedDot {
    width: 5px;
    height: 5px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrand);
  }

  .headControls {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace6);
  }

  .modelSelect {
    width: 150px;
  }

  .offlineModelBadge {
    padding: 2px var(--uiSpace8);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .streamingMeta {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    color: var(--uiBrandText);
    font-size: var(--uiFontCaption);
    font-weight: 500;
  }

  .errorState {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    padding: var(--uiSpace8) var(--uiSpace10);
    border-radius: var(--uiRadiusControl);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontCaption);
  }

  .commentaryBody {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
  }

  .commentaryFoot {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .idlePrompt {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: var(--uiSpace10);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
  }
}

@media (prefers-reduced-motion: reduce) {
  .commentaryBox .commentarySurface,
  .commentaryBox .tonePill {
    transition: none;
  }
}
</style>
