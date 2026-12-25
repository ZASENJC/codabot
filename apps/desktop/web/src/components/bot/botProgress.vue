<template>
  <div class="botProgressDock" :class="{ harness, active: Boolean(status), isWide: Boolean(expanded) }">
    <div class="botProgressInner">
      <div class="botProgress" :class="{ active: Boolean(status) }" role="status">
        <pixelStatusIcon :kind="displayKind" :active="Boolean(status)" />
        <!-- 每换一句，旧的上移淡出、新的从下方弹入。文字上有循环动画，指明只等过渡，否则 Vue 会按循环动画的时长才移除。 -->
        <span class="progressTextSlot">
          <transition name="progressSwap" type="transition">
            <span v-if="status" :key="status.text" class="progressText">{{ status.text }}</span>
          </transition>
        </span>
        <span v-if="status && meta" class="progressMeta">{{ meta }}</span>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import {
  botProgressStepThreshold,
  botProgressTimeThresholdMs,
  botTools,
  harnessTools,
  hostTools,
  readToolTodoPlan,
  scienceTools,
  vpsTools,
  workspaceTools,
} from "@coda/bot";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import type { AgentMessage } from "@/components/agent/types";
import { formatTps } from "@/components/agent/conversation/liveTps";
import { formatElapsed, toolActionFromArgs, toolLabel } from "./botToolLabels";
import pixelStatusIcon, { type PixelStatusKind } from "./pixelStatusIcon.vue";

type ProgressStatus = { kind: PixelStatusKind; text: string };

// 输入框上方的一行状态进度：按当前阶段展示对应 5×5 像素状态动画与简洁状态文案，不显示思考链内容；长任务达阈值后右侧附带步数与已耗时，harness 模式下右侧同步显示实时 TPS 速度。
// harness 模式下与 Harness 输入浮岛（440px ↔ 660px）同宽同缓动，空闲时平滑收起不占空隙。
const { messages, running, compacting, retryAttempt, harness, expanded, tps } = defineProps<{
  retryAttempt?: number;
  messages: AgentMessage[];
  running: boolean;
  compacting: boolean;
  harness?: boolean;
  expanded?: boolean;
  tps?: number | null;
}>();
const startedAt = ref(0);
const now = ref(0);
const lastKind = ref<PixelStatusKind>("thinking");
let timer: ReturnType<typeof setInterval> | undefined;

function stopTimer() {
  if (!timer) return;
  clearInterval(timer);
  timer = undefined;
}

function parseValidStart(iso: string | undefined, current: number) {
  const parsed = iso ? Date.parse(iso) : NaN;
  return !Number.isNaN(parsed) && parsed <= current && current - parsed < 12 * 3600_000 ? parsed : undefined;
}

function resolveStartTime(current: number) {
  const activeReply = messages.findLast(item => item.role === "assistant" && item.streaming);
  if (activeReply?.replyTo) {
    const targetUser = messages.find(item => item.entryId === activeReply.replyTo);
    const fromTarget = parseValidStart(targetUser?.at, current);
    if (fromTarget !== undefined) return fromTarget;
  }
  const fromReply = parseValidStart(activeReply?.at, current);
  if (fromReply !== undefined) return fromReply;
  // 仅在刚恢复远端运行且消息尾就是尚未回复的用户消息时回溯；编辑/重发旧消息时尾部仍是旧回复，直接按当前时间起算。
  const tail = messages.at(-1);
  if (!activeReply && tail?.role === "user") {
    const fromTail = parseValidStart(tail.at, current);
    if (fromTail !== undefined) return fromTail;
  }
  return current;
}

watch(() => running, active => {
  stopTimer();
  if (!active) {
    startedAt.value = 0;
    now.value = 0;
    return;
  }
  const current = Date.now();
  startedAt.value = resolveStartTime(current);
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
const activeTodoPlan = computed(() => {
  const parts = reply.value?.parts;
  if (!parts?.length) return undefined;
  for (let index = parts.length - 1; index >= 0; index--) {
    const part = parts[index]!;
    if (part.type !== "tool" || part.tool.name !== botTools.plan) continue;
    const parsed = readToolTodoPlan(part.tool);
    if (parsed) return parsed;
  }
  return undefined;
});
const todoProgressMeta = computed(() => {
  const plan = activeTodoPlan.value;
  if (!plan?.items.length) return "";
  const activeItems = plan.items.filter(item => item.status !== "cancelled");
  const total = activeItems.length || plan.items.length;
  const completed = activeItems.filter(item => item.status === "completed").length;
  return `规划 ${completed}/${total}`;
});

const searchingTools = new Set<string>([
  "web_search",
  "web_fetch",
  "browser",
  "biliEyes",
  "read",
  "ls",
  "grep",
  "find",
  "glob",
  "getDocument",
  "openDocument",
  "ffprobe",
  "mailbox",
  "listMediaModels",
  "getMediaStatus",
  "getMusicStatus",
  "listMusicWorks",
  "getMusicConnection",
  "resolveMusicBilibili",
  "getMusicUpload",
  harnessTools.list,
  botTools.list,
  botTools.read,
  hostTools.otherMemory,
  hostTools.listAppOperations,
  scienceTools.literatureSearch,
  scienceTools.literatureFeed,
  scienceTools.zoteroLibrary,
  scienceTools.listScienceProjects,
  workspaceTools.list,
  workspaceTools.search,
  workspaceTools.docRead,
  workspaceTools.kbSearch,
  workspaceTools.todoList,
  workspaceTools.surveySummary,
  vpsTools.listSessions,
  vpsTools.terminalSnapshot,
  vpsTools.agentTranscript,
]);

const writingTools = new Set<string>([
  "write",
  "edit",
  "writeDocument",
  "generateImage",
  "generateVideo",
  "generateAudio",
  "generateMusic",
  "downloadImage",
  "transcribeAudio",
  "extractMusicBilibili",
  "createMusicUpload",
  "sendMusicUpload",
  "removeMusicUpload",
  botTools.copy,
  botTools.plan,
  botTools.replyInGroup,
  botTools.routine,
  scienceTools.createScienceProject,
  workspaceTools.docDraft,
  workspaceTools.kbPropose,
  workspaceTools.todoUpsert,
  vpsTools.terminalSend,
]);

const runningTools = new Set<string>([
  hostTools.bash,
  "bashOutput",
  "bashStop",
  hostTools.appOperation,
  harnessTools.workbench,
  workspaceTools.cfPreflight,
  workspaceTools.cfDeploy,
  vpsTools.terminalOpen,
  vpsTools.terminalTakeover,
  vpsTools.terminalWait,
  vpsTools.exec,
  "ffmpeg",
  "runTeam",
  "skillOperator",
  "stopMusic",
  "recoverMusic",
]);

const readLikeActions = new Set(["get", "read", "list", "ls", "search", "find", "stat", "info", "grep", "glob", "inspect", "status", "listSuggestions"]);
const writeLikeActions = new Set(["write", "edit", "create", "mkdir", "save", "append", "patch", "copy", "move", "rename", "delete", "remove", "saveCard", "importPaper", "proposeEdit", "import", "set", "bind", "unbind", "reset", "add"]);

function classifyToolKind(name: string, action?: string): PixelStatusKind {
  if (name === "askUser") return "asking";
  if (name === scienceTools.runScienceFigure || name === scienceTools.scienceOcrWorkflow || name === "pluginBuilder") {
    return action && readLikeActions.has(action) ? "searching" : "running";
  }
  if (name === scienceTools.scienceKnowledge || name === scienceTools.scienceManuscript || name === "workspaceFiles" || name === "memory") {
    if (action && writeLikeActions.has(action)) return "writing";
    return "searching";
  }
  if (name === botTools.plugins || name === botTools.persona || name === botTools.avatar || name === botTools.workspace || name === botTools.groupMembers) {
    return action && readLikeActions.has(action) ? "searching" : "writing";
  }
  if (runningTools.has(name)) return "running";
  if (searchingTools.has(name)) return "searching";
  if (writingTools.has(name)) return "writing";
  if (/(?:^|_)(?:bash|exec|run|shell|terminal|code|script|build|deploy|compile|test|eval)(?:$|_)/i.test(name)) return "running";
  if (/search|find|grep|glob|fetch|read|list|lookup|inspect|query|browse|get/i.test(name)) return "searching";
  if (/write|edit|draft|create|save|update|patch|append|compose|generate|post|send/i.test(name)) return "writing";
  return "thinking";
}

function botName(tool: AgentToolCall) {
  try {
    const { bot } = JSON.parse(typeof tool.result === "string" ? tool.result : "") as { bot?: unknown };
    if (typeof bot === "string" && bot) return bot;
  } catch { /* 结果还不是 JSON，用通用称呼 */ }
  return "成员";
}

function questionStatus(tool: AgentToolCall): ProgressStatus {
  const question = tool.question;
  if (question?.permission) return { kind: "asking", text: "等你授权…" };
  if (question?.modelChoice) return { kind: "asking", text: "等你选模型…" };
  if (question?.botChoice) return { kind: "asking", text: "等你选 Coda…" };
  return { kind: "asking", text: "等你回答…" };
}

function toolStatus(tool: AgentToolCall): ProgressStatus {
  if (tool.status !== "running") return { kind: "thinking", text: "正在思考…" };
  if (tool.question && !tool.question.answered) return questionStatus(tool);
  if (tool.name === botTools.message) {
    try {
      const { bot, status: childTool } = JSON.parse(typeof tool.result === "string" ? tool.result : "") as { bot?: unknown; status?: unknown };
      const target = typeof bot === "string" && bot ? bot : "";
      if (typeof childTool === "string" && childTool) {
        return {
          kind: classifyToolKind(childTool),
          text: target ? `正在等 ${target}：${toolLabel(childTool, "running")}…` : `正在等成员：${toolLabel(childTool, "running")}…`,
        };
      }
      return { kind: "thinking", text: target ? `正在等 ${target} 回复…` : "正在等成员回复…" };
    } catch {
      return { kind: "thinking", text: "正在等成员回复…" };
    }
  }
  const action = toolActionFromArgs(tool.name, tool.args);
  return {
    kind: classifyToolKind(tool.name, action),
    text: `${toolLabel(tool.name, "running", action)}…`,
  };
}

const status = computed<ProgressStatus | null>(() => {
  if (running && retryAttempt) return { kind: "thinking", text: `正在重连，第 ${retryAttempt}/3 次…` };
  if (compacting) return { kind: "thinking", text: "正在整理较早的对话…" };
  if (!running) return null;
  const current = reply.value;
  if (!current?.parts?.length) return { kind: "thinking", text: "正在思考…" };
  const parts = current.parts;
  const pendingQuestionPart = parts.findLast(item => item.type === "tool" && item.tool.status === "running" && item.tool.question && !item.tool.question.answered);
  if (pendingQuestionPart?.type === "tool") return questionStatus(pendingQuestionPart.tool);
  const runningPart = parts.findLast(item => item.type === "tool" && item.tool.status === "running");
  if (runningPart?.type === "tool") {
    // 群聊主持同时交给多位成员时，列出所有还在运行的成员。
    const waitingBots = parts.flatMap(item => item.type === "tool" && item.tool.name === botTools.message && item.tool.status === "running" ? [botName(item.tool)] : []);
    if (waitingBots.length > 1) return { kind: "thinking", text: `正在等 ${waitingBots.join("、")} 回复…` };
    return toolStatus(runningPart.tool);
  }
  const last = parts.at(-1)!;
  if (last.type === "text" && last.content) return { kind: "writing", text: "正在回复…" };
  return { kind: "thinking", text: "正在思考…" };
});

watch(status, value => {
  if (value) lastKind.value = value.kind;
}, { immediate: true });

const displayKind = computed<PixelStatusKind>(() => status.value?.kind ?? lastKind.value);

const meta = computed(() => {
  if (compacting) return elapsedSeconds.value >= botProgressTimeThresholdMs / 1000 ? formatElapsed(elapsedSeconds.value) : "";
  if (!running) return "";
  const segments: string[] = [];
  if (todoProgressMeta.value) segments.push(todoProgressMeta.value);
  if (isLongTask.value) {
    const time = formatElapsed(Math.max(1, elapsedSeconds.value));
    segments.push(toolCount.value > 0 ? `第 ${toolCount.value} 步 · ${time}` : time);
  }
  if (harness) {
    const speed = formatTps(tps);
    if (speed) segments.push(speed);
  }
  return segments.join(" · ");
});
</script>

<style scoped lang="scss">
.botProgressDock:not(.harness),
.botProgressDock:not(.harness) > .botProgressInner {
  display: contents;
}

// Harness 模式下与下方输入浮岛（messageInput.harnessSurface）同步宽度（440px ↔ 660px）与缓动，空闲平滑收起。
.botProgressDock.harness {
  position: relative;
  z-index: 2;
  display: grid;
  grid-template-rows: 0fr;
  flex-shrink: 0;
  box-sizing: border-box;
  width: calc(100% - 48px);
  max-width: 440px;
  margin: 0 auto;
  pointer-events: none;
  transition:
    max-width 220ms cubic-bezier(0.22, 1, 0.36, 1),
    grid-template-rows 180ms cubic-bezier(0.22, 1, 0.36, 1),
    margin 180ms cubic-bezier(0.22, 1, 0.36, 1);

  &.isWide {
    max-width: 660px;
    transition:
      max-width 250ms cubic-bezier(0.22, 1, 0.36, 1),
      grid-template-rows 180ms cubic-bezier(0.22, 1, 0.36, 1),
      margin 180ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  &.active {
    grid-template-rows: 1fr;
    margin: var(--uiSpace4) auto -8px;
  }

  > .botProgressInner {
    min-height: 0;
    overflow: hidden;
  }

  .botProgress {
    margin: 0;
    padding-inline: 14px;
    user-select: none;
  }
}

// 高度常驻，进度出现或消失时消息区和输入框都不跳动；左右与输入框行内最靠边的控件对齐（12px 外边距 + 8px 输入框水平内边距）。
.botProgress {
  position: relative;
  display: flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: flex-start;
  gap: var(--uiSpace8);
  box-sizing: border-box;
  height: 28px;
  margin: 0 12px 4px;
  padding-inline: var(--uiSpace8);
  text-align: left;

  .progressTextSlot {
    position: relative;
    display: flex;
    flex: 1;
    align-items: center;
    justify-content: flex-start;
    min-width: 0;
  }

  // 一道明暗高光从左向右扫过文字并短暂停顿，贴合参考视频的呼吸节奏。
  .progressText {
    display: block;
    min-width: 0;
    max-width: 100%;
    overflow: hidden;
    background: linear-gradient(
      90deg,
      var(--uiTextSecondary) 0%,
      var(--uiTextSecondary) 38%,
      var(--uiTextPrimary) 50%,
      var(--uiTextSecondary) 62%,
      var(--uiTextSecondary) 100%
    ) 100% 0 / 280% 100%;
    background-clip: text;
    color: transparent;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    text-overflow: ellipsis;
    white-space: nowrap;
    animation: progressShade 2.2s var(--uiEaseStandard) infinite;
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
  inset-inline-start: 0;
  max-width: 100%;
  transition: opacity var(--uiDurationFast) var(--uiEaseExit), transform var(--uiDurationBase) var(--uiEaseExit);
}
.progressSwap-enter-from { opacity: 0; transform: translateY(8px); }
.progressSwap-leave-to { opacity: 0; transform: translateY(-8px); }

@keyframes progressShade {
  0% { background-position: 100% 0; }
  62% { background-position: 0% 0; }
  100% { background-position: 0% 0; }
}

@media (prefers-reduced-motion: reduce) {
  .botProgressDock.harness {
    transition: none;

    &.isWide {
      transition: none;
    }
  }

  .botProgress {
    .progressText {
      background: none;
      color: var(--uiTextSecondary);
      animation: none;
    }
  }

  .progressSwap-enter-active,
  .progressSwap-leave-active {
    transition: none;
  }
}
</style>
