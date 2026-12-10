<template>
  <!-- 排队中的消息：供应商不支持回合内追加输入时，回合进行中发出的消息停在这里，回合结束后按顺序自动发出 -->
  <div v-if="items.length" class="acpQueueDock" :class="{ isWide: Boolean(expanded) }" data-quote-skip="1" role="region" aria-label="排队中的消息">
    <div class="acpQueueHead">
      <span class="acpQueueTag">排队中</span>
      <span class="acpQueueCount tabularNums">{{ items.length }}</span>
      <span class="acpQueueHint">{{ hint }}</span>
      <actionButton v-if="!running" class="acpQueueSend" size="small" @click="emit('resume')">立即发送</actionButton>
    </div>
    <ul class="acpQueueList">
      <li v-for="item in items" :key="item.id" class="acpQueueRow" :class="{ isFailed: item.failed }">
        <span class="acpQueueText" :title="item.draft.text">{{ preview(item) }}</span>
        <span v-if="attachmentCount(item)" class="acpQueueMeta tabularNums">{{ attachmentCount(item) }} 个附件</span>
        <span v-if="item.failed" class="acpQueueMeta isFailed">发送失败</span>
        <button type="button" class="acpQueueBtn" title="撤回到输入框" aria-label="撤回到输入框" @click="emit('withdraw', item.id)">
          <icon-arrow-back-up :size="14" aria-hidden="true" />
        </button>
        <button type="button" class="acpQueueBtn" title="删除这条排队消息" aria-label="删除这条排队消息" @click="emit('remove', item.id)">
          <icon-x :size="14" aria-hidden="true" />
        </button>
      </li>
    </ul>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconArrowBackUp, IconX } from "@tabler/icons-vue";
import { useHost } from "../host";
import type { AcpQueuePause, AcpQueuedPrompt } from "./acpSession";

const props = defineProps<{
  items: readonly AcpQueuedPrompt[];
  /** 会话正在回合中：回合结束后自动发出。 */
  running: boolean;
  paused?: AcpQueuePause;
  /** 输入浮岛展开时与它同宽。 */
  expanded?: boolean;
}>();

const emit = defineEmits<{
  withdraw: [id: string];
  remove: [id: string];
  resume: [];
}>();

const {
  components: { actionButton },
} = useHost();

const hint = computed(() => {
  if (props.paused === "stopped") return "已停止，排队的消息暂不自动发送";
  if (props.paused === "error") return "上一条出错了，排队的消息暂不自动发送";
  if (props.paused === "failed") return "没能发出，排队的消息暂不自动发送";
  return props.running ? "回合结束后自动发送" : "这一轮已经结束";
});

// 单行预览：折叠换行，附件与引用只在原稿里。
function preview(item: AcpQueuedPrompt): string {
  const text = item.draft.text.replace(/\s+/g, " ").trim();
  return text || (item.draft.quotes?.length ? "（引用回复）" : "（仅附件）");
}

function attachmentCount(item: AcpQueuedPrompt): number {
  return item.draft.attachments.length;
}
</script>

<style lang="scss" scoped>
.acpQueueDock {
  position: relative;
  z-index: 3;
  flex-shrink: 0;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  width: min(calc(100% - 32px), 440px);
  max-width: 100%;
  margin: 0 auto var(--uiSpace6);
  padding: var(--uiSpace6) var(--uiSpace10);
  box-sizing: border-box;
  border: 1px solid var(--uiBorderSubtle);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  color: var(--uiTextPrimary);
  transition: width 260ms var(--uiEaseStandard);

  &.isWide {
    width: min(calc(100% - 32px), 660px);
  }

  .tabularNums {
    font-variant-numeric: tabular-nums;
  }

  .acpQueueHead {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    min-width: 0;
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    color: var(--uiTextTertiary);
  }

  .acpQueueTag {
    color: var(--uiTextSecondary);
    font-weight: 600;
  }

  .acpQueueCount {
    padding: 0 var(--uiSpace6);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
  }

  .acpQueueHint {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .acpQueueList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    margin: 0;
    padding: 0;
    list-style: none;
    max-height: 132px;
    overflow-y: auto;
  }

  .acpQueueRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    min-width: 0;
    padding: var(--uiSpace2) 0;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
  }

  .acpQueueText {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--uiTextPrimary);
  }

  .acpQueueMeta {
    flex-shrink: 0;
    font-size: var(--uiFontCaption);
    color: var(--uiTextTertiary);

    &.isFailed {
      color: var(--uiWarningText);
    }
  }

  .acpQueueBtn {
    flex-shrink: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }
  }
}

@media (prefers-reduced-motion: reduce) {
  .acpQueueDock {
    transition: none;
  }
}
</style>
