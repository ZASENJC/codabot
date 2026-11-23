<template>
  <div class="modelChoiceCard" role="group" :aria-label="tool.question?.title" @keydown.stop @keyup.stop>
    <div class="choiceHeader">
      <icon-sparkles class="choiceIcon" :size="16" aria-hidden="true" />
      <span class="choiceText">{{ tool.question?.question }}</span>
    </div>
    <div v-if="waiting" class="choiceRow">
      <selectBox
        ref="choiceSelect"
        v-model="selected"
        class="choiceSelect"
        popperClass="modelChoicePopper"
        :filterable="!isMobile && !touchInput && options.length > 6"
        :fallbackPlacements="['bottom-start', 'top-start']"
        :disabled="submitting"
        :aria-label="tool.question?.question"
        @visibleChange="onSelectVisibleChange">
        <selectOption v-for="option in options" :key="option" :label="option" :value="option" />
      </selectBox>
      <!-- 所选模型目录声明的生成参数；换模型时换成新模型的选项与默认值。 -->
      <div v-for="field in paramFields" :key="`${selected}:${field.field}`" class="paramItem">
        <span class="paramTitle">{{ field.title }}</span>
        <selectBox v-model="paramValues[field.field]" class="paramSelect" popperClass="modelChoicePopper" :disabled="submitting" :aria-label="field.title">
          <selectOption v-for="option in field.options" :key="option" :label="option" :value="option" />
        </selectBox>
      </div>
      <actionButton variant="primary" size="medium" compactTouch :loading="submitting && !cancelling" :disabled="!selected || submitting" @click="answer(false)">生成</actionButton>
      <actionButton size="medium" compactTouch :loading="cancelling" :disabled="submitting" @click="answer(true)">取消</actionButton>
    </div>
    <span v-else class="choiceState" role="status">{{ stateText }}</span>
    <details v-if="details" class="choiceDetails">
      <summary>查看要生成的内容</summary>
      <pre tabindex="0" aria-label="要生成的内容">{{ details }}</pre>
    </details>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { IconSparkles } from "@tabler/icons-vue";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import { useAgentScope } from "@/components/agent/scope";
import actionButton from "@/components/ui/actionButton.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import { toast } from "@/components/ui/toast";
import { isMobile } from "@/lib/platform";
import { touchInput } from "@/lib/viewport";
import { botRequest, errorMessage } from "./botState";

// Coda 生成图片、视频、音频、音乐前，主人在这里选用哪个模型；选中即授权这次生成，取消则不生成。第一项是 Coda 原本挑的模型。
const { tool } = defineProps<{ tool: AgentToolCall; directory?: string; toolSessionId?: string }>();
defineEmits<{ copy: [content: string] }>();
const scope = useAgentScope();
const choiceSelect = ref<InstanceType<typeof selectBox>>();
const options = computed(() => tool.question?.options ?? []);
const selected = ref(options.value[0] ?? "");
const submitting = ref(false);
// 当前所选模型的参数字段与取值；换模型时重置为该模型的默认值（宿主已按 Coda 原参数换成新模型支持的值）。
const paramFields = computed(() => tool.question?.modelParams?.[selected.value] ?? []);
const paramValues = ref<Record<string, string>>({});
watch(paramFields, fields => {
  paramValues.value = Object.fromEntries(fields.map(field => [field.field, String(field.defaultValue ?? field.options?.[0] ?? "")]));
}, { immediate: true });
const cancelling = ref(false);
let popperFrame = 0;
let stopPopperTrack: (() => void) | undefined;

function syncSelectPopper() {
  if (popperFrame) return;
  popperFrame = requestAnimationFrame(() => {
    popperFrame = 0;
    choiceSelect.value?.updatePosition();
  });
}

function onSelectVisibleChange(visible: boolean) {
  stopPopperTrack?.();
  stopPopperTrack = undefined;
  if (!visible) return;
  window.addEventListener("coda:viewport-resize", syncSelectPopper);
  window.addEventListener("resize", syncSelectPopper);
  document.addEventListener("scroll", syncSelectPopper, true);
  window.visualViewport?.addEventListener("resize", syncSelectPopper);
  window.visualViewport?.addEventListener("scroll", syncSelectPopper);
  syncSelectPopper();
  stopPopperTrack = () => {
    if (popperFrame) {
      cancelAnimationFrame(popperFrame);
      popperFrame = 0;
    }
    window.removeEventListener("coda:viewport-resize", syncSelectPopper);
    window.removeEventListener("resize", syncSelectPopper);
    document.removeEventListener("scroll", syncSelectPopper, true);
    window.visualViewport?.removeEventListener("resize", syncSelectPopper);
    window.visualViewport?.removeEventListener("scroll", syncSelectPopper);
  };
}

onBeforeUnmount(() => stopPopperTrack?.());
// decided：选中的模型名称；空字符串表示主人取消了。
const decided = ref<string>();
// 选定时不是“默认”的参数，显示在状态里。
const decidedParams = ref("");
const waiting = computed(() => tool.status === "running" && decided.value === undefined);
watch(waiting, value => { if (!value) onSelectVisibleChange(false); });
const details = computed(() => {
  const args = tool.question?.toolArgs ?? tool.args;
  if (args === undefined) return "";
  try { return JSON.stringify(typeof args === "string" ? JSON.parse(args) : args, null, 2); }
  catch { return String(args); }
});
const stateText = computed(() => {
  if (tool.status === "interrupted") return "已停止";
  if (decided.value === "") return "已取消";
  // 重新打开对话时不知道当时选了哪个，只显示结果。
  if (decided.value === undefined) return tool.status === "success" ? "已生成" : "未生成";
  const params = decidedParams.value ? ` · ${decidedParams.value}` : "";
  const picked = `已选「${decided.value}」${params}`;
  return { running: `${picked}，正在生成…`, error: `${picked}，生成失败`, success: picked }[tool.status];
});

async function answer(cancel: boolean) {
  const callId = tool.question?.callId;
  if (!callId || submitting.value || !waiting.value || (!cancel && !selected.value)) return;
  submitting.value = true;
  cancelling.value = cancel;
  try {
    await botRequest("post", "/api/agent/answer", cancel
      ? { directory: scope.directory(), callId, skipped: true }
      : { directory: scope.directory(), callId, answer: selected.value, ...(paramFields.value.length ? { values: { ...paramValues.value } } : {}) });
    decided.value = cancel ? "" : selected.value;
    decidedParams.value = cancel ? "" : Object.values(paramValues.value).filter(value => value && value !== "默认").join(" · ");
    // 选好后生成还要一阵，此时不再算等主人答卡，主人可以追加消息。
    if (tool.question?.callId === callId) tool.question.answered = true;
  } catch (error) {
    toast.error(errorMessage(error, "提交选择失败，请重试"));
  } finally {
    submitting.value = false;
    cancelling.value = false;
  }
}
</script>

<style scoped lang="scss">
.modelChoiceCard {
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

  .choiceDetails {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);

    summary {
      width: fit-content;
      padding: 2px var(--uiSpace6);
      margin-inline: calc(var(--uiSpace6) * -1);
      cursor: pointer;
      border-radius: var(--uiRadiusSm);
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover { background: var(--uiFillDefault); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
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

  // 一行：下拉选模型，右侧生成与取消；窄屏时按钮换到下一行。
  .choiceRow {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);

    .choiceSelect {
      flex: 1 1 220px;
      max-width: 320px;
    }

    .paramItem {
      display: inline-flex;
      flex: 0 1 auto;
      align-items: center;
      gap: var(--uiSpace6);
      min-width: 0;

      .paramTitle {
        flex-shrink: 0;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
      }

      .paramSelect { width: 140px; }
    }
  }

  .choiceState {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
  }
}
</style>
