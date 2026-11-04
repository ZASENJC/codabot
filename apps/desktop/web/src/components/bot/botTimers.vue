<template>
  <el-dialog v-model="visible" :title="draft ? (draft.id ? '编辑例行任务' : '新建例行任务') : `${bot.name} 的例行任务`" width="min(520px, 92vw)" alignCenter @closed="draft = undefined">
    <form v-if="draft" id="botTimerForm" class="timerForm" @submit.prevent="save">
      <label class="fieldLabel" for="botTimerTitle">名称</label>
      <el-input id="botTimerTitle" v-model="draft.title" maxlength="40" placeholder="比如：每日新闻简报" :disabled="saving" />
      <label class="fieldLabel" for="botTimerPrompt">到点后让 {{ bot.name }} 做什么</label>
      <el-input id="botTimerPrompt" v-model="draft.prompt" type="textarea" :rows="4" maxlength="4000" showWordLimit :disabled="saving" />
      <span class="fieldLabel">时间</span>
      <el-radio-group v-model="draft.kind" :disabled="saving" aria-label="时间安排">
        <el-radio-button value="daily">每天定时</el-radio-button>
        <el-radio-button value="once">只执行一次</el-radio-button>
        <el-radio-button value="interval">持续监控</el-radio-button>
      </el-radio-group>
      <el-time-picker v-if="draft.kind === 'daily'" v-model="draft.time" format="HH:mm" valueFormat="HH:mm" :clearable="false" aria-label="每天的时间" :disabled="saving" />
      <el-date-picker v-else-if="draft.kind === 'once'" v-model="draft.at" type="datetime" format="YYYY-MM-DD HH:mm" :clearable="false" aria-label="执行时间" :disabled="saving" />
      <div v-else class="intervalField">
        <span>每</span>
        <el-input-number v-model="draft.minutes" :min="5" :max="10080" :step="5" aria-label="检查间隔（分钟）" :disabled="saving" />
        <span>分钟检查一次，有新变化才汇报</span>
      </div>
    </form>
    <ul v-else-if="bot.timers.length" class="timerList">
      <li v-for="timer in bot.timers" :key="timer.id" class="timerItem">
        <component :is="timer.schedule.kind === 'interval' ? IconRadar : IconClock" class="timerIcon" :size="18" aria-hidden="true" />
        <div class="timerText">
          <strong>{{ timer.title }}</strong>
          <span>{{ describe(timer) }}</span>
          <span v-if="timer.lastError" class="timerError">上次失败：{{ timer.lastError }}</span>
        </div>
        <el-switch :modelValue="timer.enabled" :loading="busyId === timer.id" :disabled="busyId !== undefined" :aria-label="`启用 ${timer.title}`" @change="toggle(timer, Boolean($event))" />
        <el-button text circle :disabled="busyId !== undefined" :aria-label="`编辑 ${timer.title}`" @click="edit(timer)"><icon-pencil :size="16" /></el-button>
        <el-button text circle class="dangerButton" :disabled="busyId !== undefined" :aria-label="`删除 ${timer.title}`" @click="remove(timer)"><icon-trash :size="16" /></el-button>
      </li>
    </ul>
    <p v-else class="timerEmpty">还没有例行任务。</p>
    <template #footer>
      <template v-if="draft">
        <el-button :disabled="saving" @click="draft = undefined">返回</el-button>
        <el-button type="primary" nativeType="submit" form="botTimerForm" :loading="saving" :disabled="!canSave">保存</el-button>
      </template>
      <el-button v-else type="primary" @click="edit()"><icon-plus :size="16" />新建例行任务</el-button>
    </template>
  </el-dialog>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { ElMessage, ElMessageBox } from "element-plus";
import { IconClock, IconPencil, IconPlus, IconRadar, IconTrash } from "@tabler/icons-vue";
import { botRequest, errorMessage, formatBotTime, loadBots, type BotSchedule, type BotSummary, type BotTimer } from "./botState";

const visible = defineModel<boolean>({ default: false });
const { bot, modelId } = defineProps<{ bot: BotSummary; modelId?: string }>();
type Draft = { id?: string; title: string; prompt: string; enabled: boolean; kind: BotSchedule["kind"]; time: string; at: Date; minutes: number };
const draft = ref<Draft>();
const saving = ref(false);
const busyId = ref<string>();
const canSave = computed(() => Boolean(draft.value?.title.trim() && draft.value.prompt.trim()) && !saving.value);

function describe(timer: BotTimer) {
  const { schedule } = timer;
  const plan = schedule.kind === "daily" ? `每天 ${schedule.time}`
    : schedule.kind === "once" ? `${formatBotTime(schedule.at)} 执行一次` : `每 ${schedule.minutes} 分钟检查一次`;
  if (!timer.enabled) return `${plan} · 已暂停`;
  if (timer.nextRunAt) return `${plan} · 下次 ${formatBotTime(timer.nextRunAt)}`;
  return timer.lastRunAt ? `${plan} · 已于 ${formatBotTime(timer.lastRunAt)} 执行` : plan;
}

function edit(timer?: BotTimer) {
  const schedule = timer?.schedule;
  draft.value = {
    id: timer?.id, title: timer?.title ?? "", prompt: timer?.prompt ?? "", enabled: timer?.enabled ?? true,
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
  const model = timer.modelId ?? modelId;
  if (!model) throw new Error("请先在输入框选择模型");
  await botRequest("post", "/api/bot/timer/save", {
    file: bot.file, id: timer.id, title: timer.title, prompt: timer.prompt, schedule: timer.schedule, enabled: timer.enabled, modelId: model,
  });
  await loadBots();
}

async function save() {
  const value = draft.value;
  if (!value || !canSave.value) return;
  if (value.kind === "once" && value.at.getTime() <= Date.now()) return ElMessage.warning("执行时间需要晚于现在");
  saving.value = true;
  try {
    const previous = bot.timers.find(timer => timer.id === value.id);
    await submit({ id: value.id, title: value.title.trim(), prompt: value.prompt.trim(), schedule: scheduleOf(value), enabled: value.enabled, modelId: previous?.modelId });
    draft.value = undefined;
  } catch (error) {
    ElMessage.error(errorMessage(error, "保存例行任务失败"));
  } finally {
    saving.value = false;
  }
}

async function toggle(timer: BotTimer, enabled: boolean) {
  busyId.value = timer.id;
  try { await submit({ ...timer, enabled }); }
  catch (error) { ElMessage.error(errorMessage(error, "更新例行任务失败")); }
  finally { busyId.value = undefined; }
}

async function remove(timer: BotTimer) {
  try {
    await ElMessageBox.confirm(`删除例行任务「${timer.title}」？`, "删除例行任务", { type: "warning", confirmButtonText: "删除", cancelButtonText: "取消" });
  } catch { return; }
  busyId.value = timer.id;
  try {
    await botRequest("delete", "/api/bot/timer/remove", { file: bot.file, id: timer.id });
    await loadBots();
  } catch (error) {
    ElMessage.error(errorMessage(error, "删除例行任务失败"));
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

  > .el-input, > .el-textarea { width: 100%; }

  .fieldLabel {
    margin-top: var(--uiSpace4);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 500;
  }

  .intervalField {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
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

    .el-button { margin: 0; }
    .timerIcon { flex-shrink: 0; color: var(--uiTextSecondary); }
    .dangerButton { color: var(--uiDangerText); }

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

.timerEmpty {
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
}
</style>
