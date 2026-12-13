<template>
  <div class="botChoiceCard" role="group" :aria-label="tool.question?.title || '选择目标 Coda'" @keydown="stopPropagationUnlessAppShortcut" @keyup.stop>
    <div class="choiceHeader">
      <icon-users class="choiceIcon" :size="16" aria-hidden="true" />
      <span class="choiceText">{{ tool.question?.question }}</span>
    </div>
    <template v-if="waiting">
      <ul v-if="choices.length" class="choiceList" role="radiogroup" :aria-label="tool.question?.question || '可选的 Coda'">
        <li v-for="(item, index) in choices" :key="item.label">
          <button
            :ref="element => setOptionRef(index, element)"
            type="button"
            role="radio"
            class="choiceOption"
            :class="{ selected: selected === item.label }"
            :tabindex="(selected ? selected === item.label : index === 0) ? 0 : -1"
            :aria-checked="selected === item.label"
            :disabled="submitting"
            @click="selected = item.label"
            @keydown="handleOptionKeydown($event, index)">
            <botAvatar v-if="item.file" :file="item.file" :size="24" />
            <span class="optionName">{{ item.label }}</span>
            <icon-check v-if="selected === item.label" class="optionCheck" :size="14" aria-hidden="true" />
          </button>
        </li>
      </ul>
      <div class="choiceActions">
        <actionButton
          variant="ink"
          size="medium"
          compactTouch
          :loading="submitting && !cancelling"
          :disabled="!selected || submitting"
          @click="answer(false)">
          发送
        </actionButton>
        <actionButton size="medium" compactTouch :loading="cancelling" :disabled="submitting" @click="answer(true)">
          取消
        </actionButton>
      </div>
    </template>
    <span v-else class="choiceState" role="status">{{ stateText }}</span>
    <details v-if="messagePreview" class="choiceDetails">
      <summary>查看要发送的内容</summary>
      <pre tabindex="0" aria-label="要发送的内容">{{ messagePreview }}</pre>
    </details>
  </div>
</template>

<script setup lang="ts">
import { clientApi } from "@coda/contracts/clientApi";
import { computed, ref, watch } from "vue";
import { IconCheck, IconUsers } from "@tabler/icons-vue";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import { useAgentScope } from "@/components/agent/scope";
import actionButton from "@/components/ui/actionButton.vue";
import { toast } from "@/components/ui/toast";
import { stopPropagationUnlessAppShortcut } from "@/lib/appShortcuts";
import botAvatar from "./botAvatar.vue";
import { botRequest, errorMessage } from "./botState";

const { tool } = defineProps<{ tool: AgentToolCall; directory?: string; toolSessionId?: string }>();
defineEmits<{ copy: [content: string] }>();
const scope = useAgentScope();
const choices = computed(() => {
  const structured = tool.question?.botChoice;
  if (structured?.length) return structured;
  return (tool.question?.options ?? []).map(label => ({ label, name: label, file: "" }));
});
const selected = ref(choices.value[0]?.label ?? "");
watch(choices, list => {
  if (!list.some(item => item.label === selected.value)) {
    selected.value = list[0]?.label ?? "";
  }
});
const optionRefs = ref<(HTMLButtonElement | null)[]>([]);
const submitting = ref(false);
const cancelling = ref(false);
const decided = ref<string>();
const waiting = computed(() => tool.status === "running" && !tool.question?.answered && decided.value === undefined);
const messagePreview = computed(() => {
  const rawArgs = tool.question?.toolArgs ?? tool.args;
  if (!rawArgs || typeof rawArgs !== "object") return "";
  const message = (rawArgs as { message?: unknown }).message;
  return typeof message === "string" ? message.trim() : "";
});
const stateText = computed(() => {
  if (tool.status === "interrupted") return "已停止";
  if (decided.value === "" || tool.question?.skipped) return "已取消选择";
  if (decided.value === undefined) return tool.status === "success" ? "已发送" : "未发送";
  const picked = `已选「${decided.value}」`;
  return { running: `${picked}，正在等回复…`, error: `${picked}，发送失败`, success: picked }[tool.status];
});

function setOptionRef(index: number, element: unknown) {
  optionRefs.value[index] = element instanceof HTMLButtonElement ? element : null;
}

function handleOptionKeydown(event: KeyboardEvent, index: number) {
  const list = choices.value;
  if (!list.length || submitting.value) return;
  let nextIndex = -1;
  if (event.key === "ArrowDown" || event.key === "ArrowRight") nextIndex = (index + 1) % list.length;
  else if (event.key === "ArrowUp" || event.key === "ArrowLeft") nextIndex = (index - 1 + list.length) % list.length;
  else if (event.key === "Home") nextIndex = 0;
  else if (event.key === "End") nextIndex = list.length - 1;
  if (nextIndex < 0) return;
  event.preventDefault();
  selected.value = list[nextIndex]!.label;
  optionRefs.value[nextIndex]?.focus();
}

async function answer(cancel: boolean) {
  const callId = tool.question?.callId;
  if (!callId || submitting.value || !waiting.value || (!cancel && !selected.value)) return;
  submitting.value = true;
  cancelling.value = cancel;
  try {
    await botRequest("post", clientApi.agentAnswer.path, cancel
      ? { directory: scope.directory(), callId, skipped: true }
      : { directory: scope.directory(), callId, answer: selected.value });
    decided.value = cancel ? "" : selected.value;
    if (tool.question?.callId === callId) {
      tool.question.answered = true;
      if (cancel) tool.question.skipped = true;
    }
  } catch (error) {
    toast.error(errorMessage(error, "提交选择失败，请重试"));
  } finally {
    submitting.value = false;
    cancelling.value = false;
  }
}
</script>

<style scoped lang="scss">
.botChoiceCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  margin-bottom: var(--uiSpace8);
  min-width: 0;
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

  .choiceHeader {
    display: flex;
    align-items: flex-start;
    gap: var(--uiSpace8);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);

    .choiceIcon {
      flex-shrink: 0;
      margin-top: 2px;
      color: var(--uiTextSecondary);
    }

    .choiceText { overflow-wrap: anywhere; }
  }

  .choiceList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    max-height: 220px;
    margin: 0;
    padding: 0;
    overflow: auto;
    overscroll-behavior: contain;
    list-style: none;

    .choiceOption {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      width: 100%;
      min-height: 36px;
      padding: var(--uiSpace6) var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      text-align: start;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      // 窄布局：不分屏时看视口，分屏时看分区宽度（codaPane 容器查询）；触屏照旧。
      @media (max-width: 640px) {
        :where(:root:not(.moduleSplit)) & { min-height: 44px; }
      }

      @media (hover: none) and (pointer: coarse) {
        min-height: 44px;
      }

      @container codaPane (max-width: 640px) {
        min-height: 44px;
      }

      &.selected {
        background: var(--uiFillStrong);
        color: var(--uiTextPrimary);
      }

      &:hover:not(:disabled) {
        background: var(--uiFillStrong);
      }

      &.selected:hover:not(:disabled) {
        background: var(--uiFillStrong);
        color: var(--uiTextPrimary);
      }

      &:focus-visible,
      &.selected:focus-visible {
        outline: none;
        background: var(--uiFocusPlate);
        color: var(--uiTextPrimary);
      }

      &:disabled {
        opacity: 0.4;
        cursor: not-allowed;
      }

      .optionName {
        flex: 1;
        min-width: 0;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .optionCheck {
        flex-shrink: 0;
        color: currentColor;
      }
    }
  }

  .choiceActions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
  }

  .choiceState {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  .choiceDetails {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);

    summary {
      width: fit-content;
      padding: 2px var(--uiSpace6);
      margin-inline: calc(var(--uiSpace6) * -1);
      cursor: pointer;
      border-radius: var(--uiRadiusSm);
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover { background: var(--uiFillDefault); }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); }
    }

    pre {
      max-height: 200px;
      margin: var(--uiSpace4) 0 0;
      padding: var(--uiSpace8);
      overflow: auto;
      overscroll-behavior: contain;
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font-family: var(--uiFontMono);
      white-space: pre-wrap;
      overflow-wrap: anywhere;
    }
  }
}
</style>
