<template>
  <div class="modelChoiceCard" role="group" :aria-label="tool.question?.title" @keydown="stopPropagationUnlessAppShortcut" @keyup.stop>
    <div class="choiceHeader">
      <icon-sparkles class="choiceIcon" :size="16" aria-hidden="true" />
      <span class="choiceText">{{ tool.question?.question }}</span>
    </div>
    <div v-if="musicSummary" class="musicMetaBlock" aria-label="本次音乐任务概要">
      <p class="musicGuideText">{{ musicSummary.description }}</p>
      <div class="musicMetaRow">
        <span class="musicCategoryBadge">{{ musicSummary.categoryLabel }}</span>
        <span class="musicOpBadge">{{ musicSummary.opLabel }}</span>
        <span v-for="item in musicSummary.highlights" :key="item.label" class="musicMetaChip" :title="`${item.label}：${item.value}`">
          {{ item.label }}：{{ item.value }}
        </span>
      </div>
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
        <selectBox v-model="paramValues[field.field]" class="paramSelect" popperClass="modelChoicePopper" :disabled="submitting || isParamDisabled(field.field)" :aria-label="field.title">
          <selectOption v-for="option in field.options" :key="option" :label="option" :value="option" />
        </selectBox>
      </div>
      <actionButton variant="brand" size="medium" compactTouch :loading="submitting && !cancelling" :disabled="!selected || submitting" @click="answer(false)">{{ confirmLabel }}</actionButton>
      <actionButton size="medium" compactTouch :loading="cancelling" :disabled="submitting" @click="answer(true)">取消</actionButton>
    </div>
    <span v-else class="choiceState" role="status">{{ stateText }}</span>
    <details v-if="details" class="choiceDetails">
      <summary>{{ musicSummary ? "查看完整参数" : "查看要生成的内容" }}</summary>
      <pre tabindex="0" aria-label="要生成的内容">{{ details }}</pre>
    </details>
  </div>
</template>

<script setup lang="ts">
import { clientApi } from "@coda/contracts/clientApi";
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { IconSparkles } from "@tabler/icons-vue";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import { getMusicOperationMeta, stemLabels } from "@coda/music";
import { useAgentScope } from "@/components/agent/scope";
import actionButton from "@/components/ui/actionButton.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import { toast } from "@/components/ui/toast";
import { isMobile } from "@/lib/platform";
import { stopPropagationUnlessAppShortcut } from "@/lib/appShortcuts";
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
watch(() => paramValues.value.instrumental, value => {
  if (value === "纯音乐" && "vocalGender" in paramValues.value) {
    paramValues.value.vocalGender = "默认";
  }
});
function isParamDisabled(field: string) {
  return field === "vocalGender" && paramValues.value.instrumental === "纯音乐";
}
function truncateSummary(text: string, max = 36) {
  const clean = text.replace(/\s+/g, " ").trim();
  return clean.length > max ? `${clean.slice(0, max)}…` : clean;
}
const musicSummary = computed(() => {
  if (tool.name !== "generateMusic") return undefined;
  const raw = tool.question?.toolArgs ?? tool.args;
  let parsed: unknown = raw;
  if (typeof raw === "string") {
    try { parsed = JSON.parse(raw); } catch { return undefined; }
  }
  const input = parsed && typeof parsed === "object" && "input" in parsed
    ? (parsed as { input?: Record<string, unknown> }).input
    : undefined;
  if (!input || typeof input !== "object") return undefined;
  const meta = getMusicOperationMeta(typeof input.op === "string" ? input.op : undefined);
  if (!meta) return undefined;
  const highlights: { label: string; value: string }[] = [];
  if (typeof input.mode === "string") {
    const modeLabel = meta.op === "speech"
      ? (input.mode === "simple" ? "灵感模式" : "文稿模式")
      : (input.mode === "simple" ? "灵感模式" : "自定义模式");
    highlights.push({ label: "模式", value: modeLabel });
  }
  if (typeof input.title === "string" && input.title.trim()) highlights.push({ label: "名称", value: truncateSummary(input.title, 24) });
  if (typeof input.style === "string" && input.style.trim()) highlights.push({ label: meta.op === "speech" ? "语气" : "风格", value: truncateSummary(input.style, 32) });
  if (typeof input.prompt === "string" && input.prompt.trim()) {
    const label = meta.op === "lyrics" ? "主题" : meta.op === "speech" ? "文稿" : "描述";
    highlights.push({ label, value: truncateSummary(input.prompt, 36) });
  }
  if (typeof input.stemName === "string" && input.stemName.trim()) {
    const stem = stemLabels[input.stemName as keyof typeof stemLabels] ?? input.stemName;
    highlights.push({ label: "乐器", value: stem });
  }
  if (typeof input.duration === "number") highlights.push({ label: "时长", value: `${input.duration} 秒` });
  if (typeof input.continueAt === "number") highlights.push({ label: "续写起点", value: `${input.continueAt} 秒` });
  if (typeof input.infillStartS === "number" && typeof input.infillEndS === "number") {
    highlights.push({ label: "替换区间", value: `${input.infillStartS}–${input.infillEndS} 秒` });
  }
  if (Array.isArray(input.sources) && input.sources.length) highlights.push({ label: "参考音频", value: `${input.sources.length} 段` });
  return { category: meta.category, categoryLabel: meta.categoryLabel, opLabel: meta.label, description: meta.description, highlights };
});
const confirmLabel = computed(() => {
  if (!musicSummary.value) return "生成";
  return musicSummary.value.category === "stem" || musicSummary.value.category === "text" ? "开始处理" : "开始创作";
});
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
const waiting = computed(() => tool.status === "running" && decided.value === undefined && !tool.question?.answered);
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
  // 重新打开对话时不知道当时选了哪个，只显示结果或进行中状态。
  if (decided.value === undefined) return tool.status === "running" ? "正在生成…" : tool.status === "success" ? "已生成" : "未生成";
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
    await botRequest("post", clientApi.agentAnswer.path, cancel
      ? { directory: scope.directory(), callId, skipped: true }
      : { directory: scope.directory(), callId, answer: selected.value, ...(paramFields.value.length ? { values: { ...paramValues.value } } : {}) });
    decided.value = cancel ? "" : selected.value;
    decidedParams.value = cancel ? "" : Object.values(paramValues.value).filter(value => value && value !== "默认").join(" · ");
    // 选好后生成还要一阵，此时不再算等主人答卡，主人可以追加消息。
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

  .musicMetaBlock {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);

    .musicGuideText {
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
    }
  }

  .musicMetaRow {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace6);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);

    .musicCategoryBadge {
      padding: 2px var(--uiSpace8);
      border-radius: var(--uiRadiusSm);
      background: var(--uiBrandTint);
      color: var(--uiBrandText);
      font-weight: 500;
      white-space: nowrap;
    }

    .musicOpBadge {
      padding: 2px var(--uiSpace8);
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font-weight: 500;
      white-space: nowrap;
    }

    .musicMetaChip {
      max-width: 240px;
      padding: 2px var(--uiSpace6);
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }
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
