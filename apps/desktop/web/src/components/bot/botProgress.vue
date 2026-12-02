<template>
  <div class="botProgress" role="status">
    <span v-if="summary" class="progressPulseDot" aria-hidden="true" />
    <!-- 每换一句，旧的上移淡出、新的从下方弹入。文字上有循环动画，指明只等过渡，否则 Vue 会按循环动画的时长才移除。 -->
    <transition name="progressSwap" type="transition">
      <span v-if="summary" :key="summary" class="progressText">{{ summary }}</span>
    </transition>
    <span v-if="summary && meta" class="progressMeta">{{ meta }}</span>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { botProgressStepThreshold, botProgressTimeThresholdMs, botTools, hostTools, readToolTodoPlan, summarizeBotProgress } from "@coda/bot";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import type { AgentMessage } from "@/components/agent/types";
import { formatElapsed, latestToolOutputLine, toolActionFromArgs, toolLabel } from "./botToolLabels";

// 输入框上方的一行纯文字进度：回复进行中显示当前这一步的摘要，正文开始流出后消失；长任务达阈值后附带步数与已耗时。
const { messages, running, compacting, retryAttempt } = defineProps<{ retryAttempt?: number; messages: AgentMessage[]; running: boolean; compacting: boolean }>();
const thinking = "正在思考";
const startedAt = ref(0);
const now = ref(0);
let timer: ReturnType<typeof setInterval> | undefined;

function stopTimer() {
  if (!timer) return;
  clearInterval(timer);
  timer = undefined;
}

watch(() => running, active => {
  stopTimer();
  if (!active) {
    startedAt.value = 0;
    now.value = 0;
    return;
  }
  const current = Date.now();
  const activeReply = messages.findLast(item => item.role === "assistant" && item.streaming);
  const lastUser = (activeReply?.replyTo ? messages.find(item => item.entryId === activeReply.replyTo) : undefined)
    ?? messages.findLast(item => item.role === "user");
  const parsed = lastUser?.at ? Date.parse(lastUser.at) : NaN;
  startedAt.value = !Number.isNaN(parsed) && parsed <= current && current - parsed < 12 * 3600_000 ? parsed : current;
  now.value = current;
  timer = setInterval(() => { now.value = Date.now(); }, 1000);
}, { immediate: true });

onBeforeUnmount(stopTimer);

const isNotice = (item: AgentMessage | undefined) =>
  Boolean(item?.parts?.length && item.parts.every(part => part.type === "tool" && part.tool.name === "codaNotice"));
const lastMessage = computed(() => messages.at(-1));
const reply = computed(() => messages.findLast(item => item.role === "assistant" && item.streaming)
  ?? (lastMessage.value?.role === "assistant" && !isNotice(lastMessage.value) ? lastMessage.value : undefined));
const toolCount = computed(() => reply.value?.parts?.filter(item => item.type === "tool").length ?? 0);
const elapsedSeconds = computed(() => running && startedAt.value ? Math.max(0, Math.floor((now.value - startedAt.value) / 1000)) : 0);
const isLongTask = computed(() => toolCount.value >= botProgressStepThreshold || elapsedSeconds.value >= botProgressTimeThresholdMs / 1000);
const activeTodoEntry = computed(() => {
  const parts = reply.value?.parts;
  if (!parts?.length) return undefined;
  for (let index = parts.length - 1; index >= 0; index--) {
    const part = parts[index]!;
    if (part.type !== "tool" || part.tool.name !== botTools.plan) continue;
    const parsed = readToolTodoPlan(part.tool);
    if (parsed) return { plan: parsed, index };
  }
  return undefined;
});
const activeTodoPlan = computed(() => activeTodoEntry.value?.plan);
const todoProgressMeta = computed(() => {
  const plan = activeTodoPlan.value;
  if (!plan?.items.length) return "";
  const activeItems = plan.items.filter(item => item.status !== "cancelled");
  const total = activeItems.length || plan.items.length;
  const completed = activeItems.filter(item => item.status === "completed").length;
  return `规划 ${completed}/${total}`;
});

// 从思考或工具前的过渡文字里提取最新一条阶段摘要：工具执行中或刚结束、下一段思考还没写完一句时保留上一条摘要，不跳回“正在思考”。
function findLatestStage(parts: NonNullable<AgentMessage["parts"]>, explicitOnly = false) {
  const lastToolIndex = parts.findLastIndex(item => item.type === "tool");
  for (let index = parts.length - 1; index >= 0; index--) {
    const item = parts[index]!;
    if (item.type === "thinking" || (item.type === "text" && index < lastToolIndex)) {
      const stage = summarizeBotProgress(item.content, explicitOnly ? { explicitOnly: true } : undefined);
      if (stage) return stage;
    }
  }
  return "";
}

function botName(tool: AgentToolCall) {
  try {
    const { bot } = JSON.parse(typeof tool.result === "string" ? tool.result : "") as { bot?: unknown };
    if (typeof bot === "string" && bot) return bot;
  } catch { /* 结果还不是 JSON，用通用称呼 */ }
  return "成员";
}

function toolSummary(tool: AgentToolCall) {
  if (tool.status !== "running") return thinking;
  if (tool.question && !tool.question.answered) {
    return tool.question.permission ? "等你授权" : tool.question.modelChoice ? "等你选模型" : tool.question.botChoice ? "等你选 Coda" : "等你回答";
  }
  if (tool.name === hostTools.bash) {
    const live = latestToolOutputLine(tool.result, 60);
    if (live) return `${toolLabel(tool.name, "running")}：${live}`;
  }
  try {
    const { bot, status, progress } = JSON.parse(typeof tool.result === "string" ? tool.result : "") as { bot?: unknown; status?: unknown; progress?: unknown };
    const stage = typeof progress === "string" ? progress : "";
    const action = typeof status === "string" && status ? toolLabel(status, "running") : "";
    const detail = stage && action && stage !== action ? `${stage} · ${action}` : stage || action;
    if (tool.name === botTools.message) {
      const target = typeof bot === "string" && bot ? ` ${bot}` : "";
      return detail ? `正在等${target}：${detail}` : `正在等${target}回复`;
    }
    if (detail) return detail;
  } catch { /* 结果还不是 JSON，用工具自己的文案 */ }
  const action = toolActionFromArgs(tool.name, tool.args);
  return toolLabel(tool.name, "running", action);
}

const summary = computed(() => {
  if (running && retryAttempt) return `正在重连，第 ${retryAttempt}/3 次`;
  if (compacting) return "正在压缩上下文";
  if (!running) return "";
  const current = reply.value;
  if (!current?.parts?.length) return thinking;
  const parts = current.parts;
  const last = parts.at(-1)!;
  if (last.type === "text" && last.content) return "";
  const pendingQuestionPart = parts.findLast(item => item.type === "tool" && item.tool.status === "running" && item.tool.question && !item.tool.question.answered);
  if (pendingQuestionPart?.type === "tool") return toolSummary(pendingQuestionPart.tool);
  const runningPart = parts.findLast(item => item.type === "tool" && item.tool.status === "running");
  const runningTool = runningPart?.type === "tool" ? runningPart.tool : undefined;
  // 群聊主持同时交给多位成员时，列出所有还在运行的成员。
  const waitingBots = parts.flatMap(item => item.type === "tool" && item.tool.name === botTools.message && item.tool.status === "running" ? [botName(item.tool)] : []);
  if (waitingBots.length > 1) return `正在等 ${waitingBots.join("、")} 回复`;
  const todoEntry = activeTodoEntry.value;
  const inProgressStage = todoEntry?.plan.items.find(item => item.status === "inProgress")?.content ?? "";
  const stage = inProgressStage
    ? (findLatestStage(parts.slice(todoEntry!.index + 1), true) || inProgressStage)
    : findLatestStage(parts);
  if (runningTool) {
    if (runningTool.question) return toolSummary(runningTool);
    const action = toolSummary(runningTool);
    return (isLongTask.value || Boolean(activeTodoPlan.value)) && stage && stage !== action ? `${stage} · ${action}` : action;
  }
  return stage || thinking;
});

const meta = computed(() => {
  if (compacting) return elapsedSeconds.value >= botProgressTimeThresholdMs / 1000 ? formatElapsed(elapsedSeconds.value) : "";
  if (!running) return "";
  const segments: string[] = [];
  if (todoProgressMeta.value) segments.push(todoProgressMeta.value);
  if (isLongTask.value) {
    const time = formatElapsed(Math.max(1, elapsedSeconds.value));
    segments.push(toolCount.value > 0 ? `第 ${toolCount.value} 步 · ${time}` : time);
  }
  return segments.join(" · ");
});
</script>

<style scoped lang="scss">
// 高度常驻，进度出现或消失时消息区和输入框都不跳动；文字对齐输入框里的文字。
.botProgress {
  position: relative;
  display: flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: flex-end;
  gap: var(--uiSpace8);
  box-sizing: border-box;
  height: 28px;
  margin: 0 12px 4px;
  padding-left: 52px;
  text-align: right;

  .progressPulseDot {
    position: relative;
    flex-shrink: 0;
    width: 6px;
    height: 6px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrand);
    animation: progressPulseCore var(--uiDurationPulse) var(--uiEaseInOut) infinite;

    &::after {
      content: "";
      position: absolute;
      inset: 0;
      border-radius: inherit;
      background: color-mix(in oklch, var(--uiBrand) 34%, transparent);
      animation: progressPulseHalo var(--uiDurationPulse) var(--uiEaseOutExpo) infinite;
    }
  }

  // 一道明暗变化持续扫过文字，表示还在进行；两端同色，循环时没有接缝。
  .progressText {
    min-width: 0;
    overflow: hidden;
    background: linear-gradient(90deg, var(--uiTextSecondary) 30%, var(--uiTextPrimary) 50%, var(--uiTextSecondary) 70%) 0 0 / 200% 100%;
    background-clip: text;
    color: transparent;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    text-overflow: ellipsis;
    white-space: nowrap;
    animation: progressShade var(--uiDurationShimmer) linear infinite;
  }

  .progressMeta {
    flex-shrink: 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
}

.progressSwap-enter-active { transition: opacity var(--uiDurationBase) var(--uiEaseOutExpo), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy); }
// 离开的一句叠在原位淡出，不占位置。
.progressSwap-leave-active {
  position: absolute;
  right: 0;
  max-width: calc(100% - 52px);
  transition: opacity var(--uiDurationFast) var(--uiEaseExit), transform var(--uiDurationBase) var(--uiEaseExit);
}
.progressSwap-enter-from { opacity: 0; transform: translateY(8px); }
.progressSwap-leave-to { opacity: 0; transform: translateY(-8px); }

@keyframes progressPulseCore {
  0%, 100% { transform: scale(1); opacity: 0.92; }
  50% { transform: scale(1.16); opacity: 1; }
}

@keyframes progressPulseHalo {
  0% { transform: scale(1); opacity: 0.55; }
  70%, 100% { transform: scale(2.5); opacity: 0; }
}

@keyframes progressShade {
  from { background-position: 200% 0; }
  to { background-position: 0 0; }
}

@media (prefers-reduced-motion: reduce) {
  .botProgress {
    .progressPulseDot,
    .progressPulseDot::after { animation: none; }
    .progressPulseDot::after { opacity: 0; }

    .progressText {
      background: none;
      color: var(--uiTextSecondary);
      animation: none;
    }
  }
}
</style>
