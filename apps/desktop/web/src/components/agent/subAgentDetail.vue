<template>
  <div class="subAgentDetail">
    <div class="detailBar" data-quote-skip="1">
      <div v-if="tabs.length > 1 || current?.key === 'prompt'" class="detailTabs" role="tablist" aria-label="子代理详情">
        <button
          v-for="tab in tabs"
          :key="tab.key"
          type="button"
          role="tab"
          class="detailTab"
          :class="{ active: tab.key === current?.key }"
          :aria-selected="tab.key === current?.key"
          @click="picked = tab.key">
          {{ tab.label }}
        </button>
      </div>
      <span class="detailMeta" :title="meta">{{ meta }}</span>
      <button v-if="current" type="button" class="detailIconBtn" aria-label="复制" title="复制" @click="emit('copy', current.text)">
        <icon-copy :size="14" aria-hidden="true" />
      </button>
      <button v-if="agent" type="button" class="detailIconBtn" aria-label="打开子代理的会话" title="打开子代理的会话" @click="emit('open', agent.file)">
        <icon-arrow-up-right :size="15" aria-hidden="true" />
      </button>
    </div>
    <div v-if="current" class="detailBody" tabindex="0">
      <messageMarkdown :content="current.text" :directory="directory" />
    </div>
  </div>
</template>

<script setup lang="ts">
// 内置内核一项子代理任务的详情：结果与下达的指令；完整过程在它自己的会话里，从右上角打开。
import { computed, ref } from "vue";
import { IconArrowUpRight, IconCopy } from "@tabler/icons-vue";
import messageMarkdown from "@/components/messageMarkdown.vue";
import type { SubAgentTask } from "./harnessToolMeta";
import type { LiveSubAgent } from "./types";

const props = defineProps<{ task: SubAgentTask; agent?: LiveSubAgent; directory?: string }>();
const emit = defineEmits<{ copy: [content: string]; open: [file: string] }>();

const picked = ref("");
const tabs = computed(() => [
  { key: "result", label: "结果", text: props.task.result || props.agent?.result || "" },
  { key: "prompt", label: "指令", text: props.task.task },
].filter(tab => tab.text));
const current = computed(() => tabs.value.find(tab => tab.key === picked.value) ?? tabs.value[0]);
const meta = computed(() => [
  props.task.team && `团队 ${props.task.team}`,
  props.task.fork && "分叉",
  props.agent?.modelId,
].filter(Boolean).join(" · "));
</script>

<style scoped lang="scss">
.subAgentDetail {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-width: 0;
}

.detailBar {
  display: flex;
  align-items: center;
  gap: var(--uiSpace4);
  min-width: 0;
}

.detailTabs {
  display: flex;
  flex-shrink: 0;
  gap: var(--uiSpace2);
}

.detailTab {
  height: 24px;
  padding: 0 var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextTertiary);
  font: inherit;
  font-size: var(--uiFontCaption);
  cursor: pointer;
  user-select: none;

  &:hover { color: var(--uiTextPrimary); }

  &.active {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    font-weight: 500;
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }
}

.detailMeta {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  text-overflow: ellipsis;
  white-space: nowrap;

  .detailTabs + & { text-align: right; }
}

.detailIconBtn {
  display: grid;
  flex-shrink: 0;
  place-items: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextTertiary);
  cursor: pointer;

  &:hover {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    color: var(--uiTextPrimary);
  }
}

.detailBody {
  max-height: min(52vh, 480px);
  overflow-y: auto;
  overscroll-behavior: contain;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  &:focus-visible { outline: none; }
}
</style>
