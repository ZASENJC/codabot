<template>
  <div class="musicTemplates nodrag nopan nowheel">
    <section class="templateCard">
      <button type="button" class="templateIntroBar" :aria-expanded="expanded" :aria-controls="contentId" @click="expanded = !expanded">
        <span class="templateTitleGroup">
          <strong class="templateTitle">司凤化</strong>
          <span class="templateBadge">同音改词 / 电音重混</span>
        </span>
        <span class="templateDescription">将歌词进行同音处理，搭配电音曲风创作。</span>
        <icon-chevron-down class="templateChevron" :size="16" aria-hidden="true" />
      </button>
      <musicComposer
        v-if="expanded"
        :id="contentId"
        :draft="draft"
        :models="sifengModels"
        :loading="loading"
        :showSources="showSources"
        :disabled="disabled || !feature || !state.enabled"
        template
        @refreshModels="$emit('refreshModels')"
        @generate="$emit('generate')">
        <template #sources><slot name="sources" /></template>
        <template #sifeng>
          <musicSifengPanel
            ref="sifengPanel"
            :draft="draft"
            :state="state"
            :disabled="disabled"
            :feature="feature"
            :featureReady="featureReady"
            :netease="netease"
            assetBase="/api/ai/music/lyrics"
            @netease="$emit('netease')"
            @error="message => $emit('error', message)" />
        </template>
      </musicComposer>
    </section>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, ref, useId, watch } from "vue";
import { IconChevronDown } from "@tabler/icons-vue";
import { isV6MusicModel, type MusicDraft } from "@coda/music";
import type { SifengDraftState } from "@coda/music/sifengDraft";
import type { NodeMediaModel } from "@coda/nodes-scaffold/runtime";
import musicSifengPanel from "@coda/node-shared/musicSifengPanel";
import musicComposer from "./musicComposer.vue";

const props = defineProps<{ draft: MusicDraft; state: SifengDraftState; models: NodeMediaModel[]; loading?: boolean; showSources?: boolean; disabled: boolean; feature: boolean; featureReady: boolean; netease: boolean }>();
defineEmits<{ generate: []; refreshModels: []; netease: []; error: [message: string] }>();
const sifengPanel = ref<InstanceType<typeof musicSifengPanel>>();
const sifengModels = computed(() => props.models.filter(model => isV6MusicModel(model.modelId)));
// 模板默认折叠，点击标题栏展开内容。
const expanded = ref(false);
const contentId = useId();
watch(() => [expanded.value, props.featureReady, props.feature, props.disabled, props.state.enabled] as const, async ([open, ready, feature, disabled, enabled]) => {
  if (!open || !ready || !feature || disabled || enabled) return;
  await nextTick();
  if (!props.state.enabled) sifengPanel.value?.selectPreset(props.state.preset);
}, { immediate: true, flush: "post" });
</script>

<style scoped lang="scss">
.musicTemplates {
  min-width: 0;
  font-size: 12px;

  .templateCard {
    display: flex;
    flex-direction: column;
    gap: 12px;

    .templateIntroBar {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 8px 10px;
      width: 100%;
      padding: 0 0 10px;
      border: 0;
      border-bottom: 1px solid var(--uiBorderSubtle, var(--el-border-color-lighter));
      background: transparent;
      color: inherit;
      font: inherit;
      text-align: left;
      cursor: pointer;

      &:focus-visible {
        outline: 2px solid var(--uiBrandFill, var(--el-color-primary));
        outline-offset: 2px;
        border-radius: var(--uiRadiusSm, 8px);
      }

      .templateTitleGroup {
        display: inline-flex;
        align-items: center;
        gap: 6px;

        .templateTitle {
          color: var(--uiTextPrimary, var(--el-text-color-primary));
          font-size: 13px;
          font-weight: 600;
        }

        .templateBadge {
          padding: 1px 7px;
          border-radius: 6px;
          background: var(--uiBrandTint, var(--el-color-primary-light-9));
          color: var(--uiBrandText, var(--el-color-primary));
          font-size: 11px;
          font-weight: 500;
        }
      }

      .templateDescription {
        flex: 1;
        color: var(--uiTextSecondary, var(--el-text-color-secondary));
        font-size: 12px;
      }

      .templateChevron {
        flex-shrink: 0;
        color: var(--uiTextSecondary, var(--el-text-color-secondary));
        transition: transform 140ms ease;
      }

      &[aria-expanded="true"] .templateChevron {
        transform: rotate(180deg);
      }
    }
  }
}
</style>
