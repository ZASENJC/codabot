<template>
  <modalDialog :modelValue="true" class="workDialog" width="460px" alignCenter @close="emit('close')">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" :data-tone="draft && !draft.id ? 'brand' : undefined"><icon-clock /></span>
      <span :id="titleId" :class="titleClass">{{ draft ? (draft.id ? '编辑例行任务' : '新建例行任务') : `${bot.name} 的例行任务` }}</span>
    </template>
    <form v-if="draft" id="botTimerForm" class="timerForm" @submit.prevent="save">
      <label class="fieldLabel" for="botTimerTitle">名称</label>
      <textInput id="botTimerTitle" v-model="draft.title" maxlength="40" placeholder="比如：每日新闻简报" :disabled="saving" />
      <label class="fieldLabel" for="botTimerPrompt">到点后让 {{ bot.name }} 做什么</label>
      <textInput id="botTimerPrompt" v-model="draft.prompt" type="textarea" :rows="4" maxlength="4000" showWordLimit :disabled="saving" />
      <span class="fieldLabel">时间</span>
      <segmentedRadio v-model="draft.kind" :options="scheduleKindOptions" :disabled="saving" aria-label="时间安排" />
      <input
        v-if="draft.kind === 'daily'"
        class="nativePickerInput"
        type="time"
        :value="draft.time"
        aria-label="每天的时间"
        :disabled="saving"
        @input="onTimeInput"
        @change="onTimeInput"
        @blur="onTimeBlur" />
      <input
        v-else-if="draft.kind === 'once'"
        class="nativePickerInput"
        type="datetime-local"
        :value="formatDateTimeLocal(draft.at)"
        aria-label="执行时间"
        :disabled="saving"
        @input="onDateTimeInput"
        @change="onDateTimeInput"
        @blur="onDateTimeBlur" />
      <div v-else class="intervalField">
        <span>每</span>
        <numberInput v-model="draft.minutes" :min="5" :max="10080" :step="5" aria-label="检查间隔（分钟）" :disabled="saving" />
        <span>分钟检查一次，有新变化才汇报</span>
      </div>
      <template v-if="!bot.members">
        <span class="fieldLabel">执行模型</span>
        <selectBox v-model="draft.modelId" filterable defaultFirstOption :filterMethod="onTimerModelFilter" :noDataText="timerModelQuery.trim() ? '没有匹配的模型' : '暂无可用模型'" noMatchText="没有匹配的模型" :disabled="saving" aria-label="例行任务执行模型" @keydown.esc.capture="timerModelQuery = ''" @visibleChange="onTimerModelVisibleChange">
          <selectOption v-if="draftOfflineModelLabel" :value="draft.modelId" :label="draftOfflineModelLabel" disabled />
          <selectOption v-for="model in filteredTimerModels" :key="model.modelId" :value="model.modelId" :label="`${model.providerLabel} · ${model.label}`" />
        </selectBox>
        <p v-if="draftOfflineModelLabel" class="fieldHint">原配置模型已下线，请重新选择可用模型后再保存。</p>
      </template>
      <p v-else class="fieldHint">群聊例行任务到点后直接投递进群，由各成员使用自身模型分别响应。</p>
    </form>
    <ul v-else-if="bot.timers.length" class="timerList">
      <li v-for="timer in bot.timers" :key="timer.id" class="timerItem">
        <component :is="timer.schedule.kind === 'interval' ? IconRadar : IconClock" class="timerIcon" :size="18" aria-hidden="true" />
        <div class="timerText">
          <strong>{{ timer.title }}</strong>
          <span>{{ describeTimer(timer) }}</span>
          <span v-if="timer.lastError" class="timerError">上次失败：{{ timer.lastError }}</span>
        </div>
        <toggleSwitch :modelValue="timer.enabled" :loading="busyId === timer.id" :disabled="busyId !== undefined" :aria-label="`启用 ${timer.title}`" @change="toggle(timer, $event)" />
        <actionButton iconOnly size="medium" compactTouch :disabled="busyId !== undefined" :aria-label="`编辑 ${timer.title}`" @click="edit(timer)"><icon-pencil :size="16" aria-hidden="true" /></actionButton>
        <actionButton iconOnly size="medium" compactTouch class="dangerButton" :disabled="busyId !== undefined" :aria-label="`删除 ${timer.title}`" @click="remove(timer)"><icon-trash :size="16" aria-hidden="true" /></actionButton>
      </li>
    </ul>
    <p v-else class="dialogMessage">还没有例行任务。</p>
    <template #footer>
      <template v-if="draft">
        <actionButton variant="secondary" size="medium" compactTouch :disabled="saving" @click="draft = undefined">返回</actionButton>
        <actionButton variant="ink" size="medium" compactTouch nativeType="submit" form="botTimerForm" :loading="saving" :disabled="!canSave">保存</actionButton>
      </template>
      <actionButton v-else variant="ink" size="medium" compactTouch @click="edit()">
        <icon-plus :size="16" aria-hidden="true" />
        <span>新建例行任务</span>
      </actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { clientApi } from "@coda/contracts/clientApi";
import { computed, ref, watch } from "vue";
import { IconClock, IconPencil, IconPlus, IconRadar, IconTrash } from "@tabler/icons-vue";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { toast } from "@/components/ui/toast";
import { useAgentScope } from "@/components/agent/scope";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import numberInput from "@/components/ui/numberInput.vue";
import segmentedRadio, { type SegmentedRadioOption } from "@/components/ui/segmentedRadio.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import type { AgentConversation } from "@/components/agent/types";
import { displayModelId, parseCustomModelKey } from "@coda/contracts/customModel";
import { filterAndRankModels } from "@/lib/modelSearch";
import { aiModelGroups, magpieDefaultModel, modelChoices, resolveModelChoice } from "@/stores/settings";
import { botLastModel, botRequest, describeTimer, errorMessage, loadBots, type BotSchedule, type BotSummary, type BotTimer } from "./botState";

const { bot } = defineProps<{ bot: BotSummary }>();
const emit = defineEmits<{ close: [] }>();
const scope = useAgentScope();
const sessionModel = ref<string>();
const activeSessionModelId = computed(() => {
  const id = sessionModel.value;
  if (!id) return undefined;
  if (modelChoices.value.length > 0) {
    return resolveModelChoice(id, modelChoices.value)?.modelId;
  }
  return parseCustomModelKey(id)?.providerId === "magpie" && !magpieDefaultModel.value ? undefined : id;
});
const modelId = computed(() => activeSessionModelId.value
  || (botLastModel.value?.modelId ? resolveModelChoice(botLastModel.value.modelId, modelChoices.value)?.modelId : undefined)
  || modelChoices.value[0]?.modelId);
type Draft = { id?: string; title: string; prompt: string; modelId: string; enabled: boolean; kind: BotSchedule["kind"]; time: string; at: Date; minutes: number };
const scheduleKindOptions: readonly SegmentedRadioOption<BotSchedule["kind"]>[] = [
  { value: "daily", label: "每天定时" },
  { value: "once", label: "只执行一次" },
  { value: "interval", label: "持续监控" },
];
const draft = ref<Draft>();
const timerModelQuery = ref("");
const filteredTimerModels = computed(() => {
  if (!timerModelQuery.value.trim()) return modelChoices.value;
  return filterAndRankModels(aiModelGroups.value, timerModelQuery.value).map(entry => entry.model);
});
function onTimerModelFilter(query: string) { timerModelQuery.value = query; }
function onTimerModelVisibleChange(visible: boolean) { if (!visible) timerModelQuery.value = ""; }
const draftOfflineModelLabel = computed(() => {
  const id = draft.value?.modelId?.trim();
  if (!id || !modelChoices.value.length) return "";
  return resolveModelChoice(id, modelChoices.value) ? "" : `${displayModelId(id)} · 模型已下线，请重选`;
});
const saving = ref(false);
const busyId = ref<string>();
const canSave = computed(() => Boolean(draft.value?.title.trim() && draft.value.prompt.trim() && (Boolean(bot.members) || (draft.value.modelId && !draftOfflineModelLabel.value))) && !saving.value);

watch(() => bot.file, () => {
  draft.value = undefined;
  sessionModel.value = undefined;
});
watch(() => [bot.file, bot.modified] as const, async ([file]) => {
  try {
    const session = await botRequest<AgentConversation>("get", clientApi.agentGet.path, { directory: scope.directory(), sessionFile: file });
    if (bot.file === file) {
      sessionModel.value = session.modelId;
      if (draft.value && !draft.value.modelId) draft.value.modelId = activeSessionModelId.value ?? "";
    }
  } catch { /* 读取失败时退回最近选择的模型 */ }
}, { immediate: true });

function pad2(value: number): string {
  return String(value).padStart(2, "0");
}

function formatDateTimeLocal(date: Date): string {
  if (!(date instanceof Date) || Number.isNaN(date.getTime())) return "";
  return `${date.getFullYear()}-${pad2(date.getMonth() + 1)}-${pad2(date.getDate())}T${pad2(date.getHours())}:${pad2(date.getMinutes())}`;
}

function parseDateTimeLocal(value: string): Date | undefined {
  const match = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})(?::(\d{2}))?$/.exec(value.trim());
  if (!match) return undefined;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  const hours = Number(match[4]);
  const minutes = Number(match[5]);
  const seconds = match[6] ? Number(match[6]) : 0;
  const parsed = new Date(year, month - 1, day, hours, minutes, seconds, 0);
  if (
    Number.isNaN(parsed.getTime())
    || parsed.getFullYear() !== year
    || parsed.getMonth() !== month - 1
    || parsed.getDate() !== day
    || parsed.getHours() !== hours
    || parsed.getMinutes() !== minutes
  ) {
    return undefined;
  }
  return parsed;
}

function onTimeInput(event: Event) {
  if (!draft.value) return;
  const value = (event.target as HTMLInputElement).value;
  if (/^\d{2}:\d{2}$/.test(value)) {
    draft.value.time = value;
  }
}

function onTimeBlur(event: Event) {
  if (!draft.value) return;
  const input = event.target as HTMLInputElement;
  if (!/^\d{2}:\d{2}$/.test(input.value)) {
    input.value = draft.value.time;
  }
}

function onDateTimeInput(event: Event) {
  if (!draft.value) return;
  const parsed = parseDateTimeLocal((event.target as HTMLInputElement).value);
  if (parsed) {
    draft.value.at = parsed;
  }
}

function onDateTimeBlur(event: Event) {
  if (!draft.value) return;
  const input = event.target as HTMLInputElement;
  if (!parseDateTimeLocal(input.value)) {
    input.value = formatDateTimeLocal(draft.value.at);
  }
}

function edit(timer?: BotTimer) {
  const schedule = timer?.schedule;
  const rawModel = timer?.modelId ?? modelId.value ?? "";
  const resolvedModel = rawModel && modelChoices.value.length
    ? (resolveModelChoice(rawModel, modelChoices.value)?.modelId ?? rawModel)
    : rawModel;
  draft.value = {
    id: timer?.id, title: timer?.title ?? "", prompt: timer?.prompt ?? "", modelId: resolvedModel, enabled: timer?.enabled ?? true,
    kind: schedule?.kind ?? "daily",
    time: schedule?.kind === "daily" ? schedule.time : "09:00",
    at: schedule?.kind === "once" ? new Date(schedule.at) : new Date(Date.now() + 3600000),
    minutes: schedule?.kind === "interval" ? schedule.minutes : 60,
  };
}

function scheduleOf(value: Draft): BotSchedule {
  if (value.kind === "daily") return { kind: "daily", time: value.time };
  if (value.kind === "once") return { kind: "once", at: value.at.toISOString() };
  return { kind: "interval", minutes: value.minutes };
}

async function submit(timer: Omit<BotTimer, "id" | "modelId"> & { id?: string; modelId?: string }) {
  const model = bot.members ? (timer.modelId || modelId.value || "group-member-own") : (timer.modelId ?? modelId.value);
  if (!model) throw new Error("请先在输入框选择模型");
  await botRequest("post", "/api/bot/timer/save", {
    file: bot.file, id: timer.id, title: timer.title, prompt: timer.prompt, schedule: timer.schedule, enabled: timer.enabled, modelId: model,
  });
  await loadBots();
}

async function save() {
  const value = draft.value;
  if (!value || !canSave.value) return;
  if (value.kind === "once" && (Number.isNaN(value.at.getTime()) || value.at.getTime() <= Date.now())) return toast.warning("执行时间需要晚于现在");
  saving.value = true;
  try {
    await submit({ id: value.id, title: value.title.trim(), prompt: value.prompt.trim(), schedule: scheduleOf(value), enabled: value.enabled, modelId: value.modelId });
    draft.value = undefined;
  } catch (error) {
    toast.error(errorMessage(error, "保存例行任务失败"));
  } finally {
    saving.value = false;
  }
}

async function toggle(timer: BotTimer, enabled: boolean) {
  busyId.value = timer.id;
  try { await submit({ ...timer, enabled }); }
  catch (error) { toast.error(errorMessage(error, "更新例行任务失败")); }
  finally { busyId.value = undefined; }
}

async function remove(timer: BotTimer) {
  try {
    await confirmDialog.confirm(`删除例行任务「${timer.title}」？`, "删除例行任务", { type: "warning", confirmButtonText: "删除", cancelButtonText: "取消" });
  } catch { return; }
  busyId.value = timer.id;
  try {
    await botRequest("delete", "/api/bot/timer/remove", { file: bot.file, id: timer.id });
    await loadBots();
  } catch (error) {
    toast.error(errorMessage(error, "删除例行任务失败"));
  } finally {
    busyId.value = undefined;
  }
}
</script>

<style scoped lang="scss">
.timerForm {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: var(--uiSpace8);

  > .textInput { width: 100%; }

  .fieldLabel {
    margin-top: var(--uiSpace4);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 500;
  }

  .nativePickerInput {
    box-sizing: border-box;
    height: 32px;
    padding: 0 var(--uiSpace12);
    border: 0;
    border-radius: var(--uiRadiusControl);
    outline: none;
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    font-family: inherit;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    caret-color: var(--uiBrand);
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

    &:hover:not(:disabled):not(:focus) {
      background: var(--uiFillStrong);
    }

    &:focus:not(:disabled) {
      background: var(--uiBgElevated);
      box-shadow: none;
    }

    &:disabled {
      opacity: 0.4;
      cursor: not-allowed;
    }

    @media (max-width: 640px), (pointer: coarse) {
      height: 40px;
      font-size: max(16px, var(--uiFontBody));
      line-height: var(--uiLineBody);
    }

    @media (prefers-reduced-motion: reduce) {
      transition: none;
    }
  }

  .intervalField {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
  }

  .fieldHint {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }
}

.timerList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  margin: 0;
  padding: 0;
  list-style: none;

  .timerItem {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    @media (pointer: coarse) {
      gap: var(--uiSpace12);
    }

    .timerIcon { flex-shrink: 0; color: var(--uiTextSecondary); }
    .dangerButton.actionButton {
      color: var(--uiDangerText);

      &:hover:not(:disabled),
      &:focus-visible {
        color: var(--uiDangerText);
      }
    }

    .timerText {
      display: flex;
      flex: 1;
      flex-direction: column;
      gap: 2px;
      min-width: 0;

      strong { color: var(--uiTextPrimary); font-size: var(--uiFontBodySm); font-weight: 500; }
      span { color: var(--uiTextSecondary); font-size: var(--uiFontLabel); }
      .timerError { color: var(--uiDangerText); }
    }
  }
}
</style>
