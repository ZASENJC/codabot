<template>
  <div ref="root" class="agentConversation" :class="{ harnessSurface: scope.surface === 'harness', botSurface: scope.kind === 'bot' }" @wheel.capture="handleConversationWheel">
    <messageList
      ref="list"
      :messages="messages"
      :directory="directory"
      :active="active"
      :disabled="disabled"
      :locked="contentLocked"
      :modelSaving="modelSaving"
      :busy="busy"
      :remoteRunning="remoteRunning"
      :compacting="compacting"
      :editingId="editingId"
      :deletingId="deletingId"
      :rewindingId="rewindingId"
      :forkingId="forkingId"
      :isSubAgent="Boolean(initialSession?.parentFile)"
      :voiceActive="voiceActive"
      :intro="intro"
      :bottomInset="scope.kind === 'bot' ? dockHeight : 0"
      :draftOccupied="input?.draftOccupied || choosingIntro || goalMode"
      @fillPrompt="fillSuggestion($event)"
      @sendPrompt="fillSuggestion($event, true)"
      @retryIntro="emit('retryIntro')"
      @copy="copyMessage"
      @resend="sendMessage($event)"
      @edit="input?.editMessage($event)"
      @rewind="rewindMessage"
      @fork="forkMessage"
      @delete="deleteMessage"
      @cancelEdit="input?.cancelEdit()" />
    <!-- Coda 里消息流延伸到这块下面，由它的顶边（进度行）直接盖住内容，不另加遮罩。 -->
    <div ref="dock" class="composerDock" :class="{ covering: scope.kind === 'bot' }">
      <botProgress v-if="scope.kind === 'bot'" :messages="messages" :retryAttempt="retryAttempt" :running="busy || remoteRunning" :compacting="compacting" />
      <div v-else-if="scope.surface !== 'harness' && compacting" class="compactionStatus" role="status">
        <spinnerIcon class="spinIcon" :size="14" />
        <span>正在整理较早的对话…</span>
      </div>
      <goalStatusBar
        v-if="visibleSessionGoal"
        :goal="visibleSessionGoal"
        :busy="busy || remoteRunning"
        :cancelling="cancellingGoal"
        :disabled="goalWriteDisabled"
        :resumeDisabled="recoveryBlocked"
        @stop="stopMessage('user')"
        @resume="resumeGoal"
        @cancel="cancelGoal"
        @dismiss="dismissSessionGoal" />
      <section
        v-if="recoveryBlocked && !busy && !remoteRunning"
        class="recoveryCard"
        aria-label="核实中断的操作"
        :aria-busy="syncingGoal || !!writingGoal">
        <div role="status">
          <strong>请核实中断的操作</strong>
          <div v-if="recoveryStale">核实记录可能已变化，请刷新后再确认。</div>
          <div v-else>请先检查实际结果。仍不确定时会保持暂停，全部核实后也不会自动执行。</div>
        </div>
        <actionButton v-if="recoveryStale" variant="secondary" size="medium" :loading="syncingGoal" @click="syncSessionGoal()">刷新</actionButton>
        <div
          v-for="item in recovery"
          :key="JSON.stringify([item.intentId, item.callId, item.revision])"
          class="recoveryItem"
          role="group"
          :aria-label="item.toolName">
          <div><bdi class="toolName">{{ item.toolName }}</bdi> <bdi>{{ item.summary }}</bdi></div>
          <div v-if="!recoveryStale" class="recoveryActions">
            <actionButton variant="secondary" size="medium" :disabled="goalWriteDisabled" @click="resolveRecovery(item, 'applied')">已生效</actionButton>
            <actionButton variant="secondary" size="medium" :disabled="goalWriteDisabled" @click="resolveRecovery(item, 'notApplied')">未生效</actionButton>
            <actionButton size="medium" :disabled="goalWriteDisabled" @click="resolveRecovery(item, 'unknown')">仍不确定</actionButton>
          </div>
        </div>
      </section>
      <botProgress
        v-if="scope.surface === 'harness'"
        harness
        :expanded="harnessComposerExpanded"
        :messages="messages"
        :retryAttempt="retryAttempt"
        :running="busy || remoteRunning"
        :compacting="compacting"
        :tps="liveTps" />
      <messageInput
        ref="input"
        v-model:selectedModel="selectedModel"
        v-model:reasoningEffort="reasoningEffort"
        v-model:contextLimit="contextLimit"
        v-model:outputLimit="outputLimit"
        v-model:editingId="editingId"
        v-model:voiceActive="voiceActive"
        v-model:restoringAttachment="restoringAttachment"
        v-model:goalMode="goalMode"
        :active="active"
        :disabled="disabled"
        :modelSaving="modelSaving"
        :busy="busy"
        :remoteRunning="remoteRunning"
        :sendBlocked="sendBlocked || modelSaving"
        :appendable="appendable"
        :deletingId="deletingId ?? rewindingId ?? forkingId"
        :directory="directory"
        :contextUsage="contextUsage"
        :stats="stats"
        :contextWindow="contextWindow"
        :placeholder="placeholder"
        :inputHistory="inputHistory"
        :localKernel="externalKernel"
        :showGoalToggle="showGoalToggle && !externalKernel"
        :goalToggleDisabled="hasActiveGoal || contentLocked || remoteRunning || editingId !== undefined"
        @modelPicked="saveModel"
        @submit="submitMessage"
        @stop="stopMessage('user')"
        @openKeyboard="!editingId && list?.scrollToBottom()">
        <template #nativeModel>
          <kernelModelPicker
            v-if="kernel === 'codex' || kernel === 'agy'"
            :key="selectionKey"
            :selection="nativeSelection"
            :loading="nativeCatalogLoading"
            :error="nativeCatalogError"
            :kernel="kernel"
            :active="active"
            :disabled="kernelLocked"
            @openMenu="loadNativeCatalog({ purpose: 'menu' })"
            @closeMenu="cancelNativeCatalog('menu')"
            @pickModel="pickNativeModel" />
        </template>
        <template #nativeThinking>
          <thinkingSlider
            v-if="nativeThinkingVisible"
            ref="nativeThinkingRef"
            v-model="nativeThinkingEffort"
            :customOptions="nativeThinkingOptions"
            :loading="nativeCatalogLoading"
            :lazyLoad="nativeThinkingNeedsCatalog"
            :active="active"
            :disabled="kernelLocked"
            @requestOptions="requestNativeThinking" />
        </template>
        <template #default>
          <kernelPicker v-if="kernelKey" v-model:saving="switchingKernel" :model="kernel" :file="kernelKey" :disabled="kernelLocked" />
        </template>
      </messageInput>
    </div>
    <goalStartDialog
      v-model="goalConfirmVisible"
      :objective="goalConfirmObjective"
      :isProject="scope.kind === 'project'"
      :disabled="locked || remoteRunning"
      @confirm="confirmGoalStart" />
  </div>
</template>

<script setup lang="ts">
import { settings } from "@/stores/settings";
import kernelPicker from "@/components/bot/kernelPicker.vue";
import kernelModelPicker from "@/components/bot/kernelModelPicker.vue";
import { effectiveModelForSelection, useNativeSelection } from "@/components/bot/kernelMenu";
import thinkingSlider from "@/components/thinkingSlider.vue";
import { clientApi } from "@coda/contracts/clientApi";
import spinnerIcon from "@/components/ui/spinnerIcon.vue";
import actionButton from "@/components/ui/actionButton.vue";
import { locale, translate } from "@coda/i18n/vue";
import { computed, inject, nextTick, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { sendWorkbenchResult } from "@/lib/botWorkbench";
import { isDesktop, isMobile, isRemoteConnection, isTauriShell } from "@/lib/platform";
import { clientId, confirmLeaseLost } from "@/lib/projectLease";
import axios from "axios";
import { toast } from "@/components/ui/toast";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { getReadableFileExtension, getReadableFileMimeType } from "@coda/contracts/documentFormats";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import { prepareCloudProject } from "@/lib/cloudClient";
import { writeClipboardText } from "@/lib/clipboard";
import anonymousData from "@/lib/anonymousData";
import useConversationModel from "./conversation/useConversationModel";
import useSessionGoal, { type GoalTurnRequest } from "./conversation/useSessionGoal";
import { useWorkspaceStore } from "@/stores/workspace";
import type { AgentAttachment, AgentConversation, AgentIntro, AgentMessage, AgentMessagePart } from "./types";
import type { AgentEvent, GoalStatus } from "@coda/contracts/agent/types";
import { pendingBotMessages } from "./pendingBotMessages";
import { createConversationStream, isStreamDetached, readAgentEvents } from "./replyStream";
import { mentionPlainText } from "./mentionText";
import type { CanvasContext } from "@coda/contracts/canvas";
import { botTools } from "@coda/bot";
import messageList from "./conversation/messageList.vue";
import messageInput from "./conversation/messageInput.vue";
import { draftKey, keepDraft, takeDraft } from "./conversation/draftMemory";
import { createLiveTpsMeter } from "./conversation/liveTps";
import { stripLeadingQuotes, type QuoteReplyItem } from "./conversation/quoteReply";
import botProgress from "@/components/bot/botProgress.vue";
import goalStartDialog from "@/components/bot/goalStartDialog.vue";
import goalStatusBar from "@/components/bot/goalStatusBar.vue";
import { isGoalTerminal, maxGoalObjectiveChars, minGoalObjectiveChars } from "@/components/bot/goalDisplay";
import { confirmMessageRemoval, findBot, findBotByRef, loadBots, setLiveBotActivity } from "@/components/bot/botState";
import { toolLabel } from "@/components/bot/botToolLabels";
import { notifyAttention } from "@/lib/notifications";
import { useAgentScope } from "./scope";

const props = defineProps<{ active: boolean; initialSession: AgentConversation | null; sessionFile?: string; disabled: boolean; placeholder?: string; intro?: AgentIntro }>();
const emit = defineEmits<{ session: [file: string]; sent: [prompt: string]; modelSaved: [modelId: string]; settled: []; reconnect: []; event: [event: AgentEvent]; retryIntro: []; busy: [active: boolean]; forked: [session: AgentConversation] }>();
const workspaceStore = useWorkspaceStore();
const scope = useAgentScope();
const directory = scope.directory();
const kernelKey = computed(() => scope.kind === "bot" && props.sessionFile && isTauriShell && isDesktop && !isMobile && !isRemoteConnection
  ? props.sessionFile : "");
const switchingKernel = ref(false);
const kernel = computed<"codacli" | "codex" | "codexCoda" | "agy">(() => {
  const id = (settings.value.botLocalKernels as Record<string, unknown> | undefined)?.[kernelKey.value];
  return kernelKey.value && (id === "codex" || id === "codexCoda" || id === "agy") ? id : "codacli";
});
const externalKernel = computed(() => kernelKey.value && kernel.value !== "codacli" ? kernel.value : undefined);
const nativeSession = computed(() => kernelKey.value && (props.initialSession?.historyId ?? kernelKey.value));
const createCanvasContext = inject<(() => CanvasContext | undefined) | undefined>("canvas", undefined);
// 正在生成的回复与排队中的追加没有稳定 ID，在页面里另行分配。
function normalizeSessionMessage(message: AgentMessage): AgentMessage {
  return { ...message, id: message.id === "streaming" || message.queued ? crypto.randomUUID() : message.id };
}

const pendingSends = pendingBotMessages(scope.kind === "bot" ? props.initialSession?.historyId : undefined);
const recovered = pendingSends.recover(props.initialSession?.requestReceipts);
const messages = ref<AgentMessage[]>([...(props.initialSession?.messages ?? []).map(normalizeSessionMessage), ...recovered]);
if (recovered.length) emit("reconnect");
const stream = createConversationStream(messages, { autoExpandThinking: scope.surface !== "harness" });
const remoteRunning = ref(props.initialSession?.running ?? false);
const stats = ref(props.initialSession?.stats);
const contextUsage = ref(props.initialSession?.contextUsage);
const latestSessionFile = ref(props.sessionFile);

function activeSessionFile(): string | undefined {
  return props.sessionFile ?? latestSessionFile.value ?? props.initialSession?.file;
}

const busy = ref(false);
const liveTps = ref<number | null>(null);
const tpsMeter = scope.surface === "harness"
  ? createLiveTpsMeter({ onChange: value => { liveTps.value = value; } })
  : null;
let lastStatsOutput = props.initialSession?.stats?.tokens.output ?? 0;
watch(() => busy.value || remoteRunning.value, active => {
  emit("busy", active);
  if (!tpsMeter) return;
  if (active) {
    lastStatsOutput = stats.value?.tokens.output ?? lastStatsOutput;
    tpsMeter.reset();
    tpsMeter.noteStepStart();
  } else {
    tpsMeter.reset();
  }
}, { immediate: true });
const compacting = ref(false);
const retryAttempt = ref(props.initialSession?.modelRetry);
function reconcileSend(id: string, optimistic: AgentMessage) {
  const message = pendingSends.get(id);
  if (message) {
    const index = messages.value.indexOf(optimistic);
    if (index >= 0) messages.value.splice(index, 1, message);
    else messages.value.push(message);
  }
  console.warn("页面连接在收到消息回执前断开", props.sessionFile, id);
  emit("reconnect");
}
const deletingId = ref<string>();
const rewindingId = ref<string>();
const forkingId = ref<string>();
const restoringAttachment = ref(false);
const list = ref<InstanceType<typeof messageList>>();
const input = ref<InstanceType<typeof messageInput>>();
const harnessComposerExpanded = computed(() => Boolean(input.value?.harnessExpanded));
// 输入框上下方向键翻看的历史：本会话主人亲自发送的文字消息，相邻重复只留一条（跳过续跑轮宿主提示）。
const inputHistory = computed(() => messages.value.reduce<string[]>((list, item) => {
  const text = item.role === "user" && !item.relay && !item.link && !item.report && !item.goalRound ? item.content.trim() : "";
  if (text && list[list.length - 1] !== text) list.push(text);
  return list;
}, []));
const root = ref<HTMLDivElement>();
function handleConversationWheel(event: WheelEvent) {
  const target = event.target;
  if (target instanceof Element && target.closest(".contentRail, .amapSdkCanvas, .mapShell, .composerDock, input, textarea, [contenteditable='true']")) return;
  const scrollElement = list.value?.getScrollElement?.();
  if (!scrollElement || !event.deltaY || scrollElement.scrollHeight <= scrollElement.clientHeight) return;
  event.preventDefault();
  scrollElement.scrollTop += event.deltaY;
}
function pauseAllMedia() {
  if (!root.value) return;
  if (document.fullscreenElement && root.value.contains(document.fullscreenElement)) {
    void document.exitFullscreen().catch(() => {});
  }
  for (const media of root.value.querySelectorAll<HTMLMediaElement>("video, audio")) {
    if (!media.paused) media.pause();
  }
}
watch(() => props.active, active => {
  if (!active) pauseAllMedia();
});
// 输入区高度（进度行 + 输入框，多行输入时会变高），仅 bot 对话用它给消息流底部留白；Harness 不使用 bottomInset，不挂观察器。
const dock = ref<HTMLDivElement>();
const dockHeight = ref(0);
watch(dock, (element, _previous, onCleanup) => {
  if (!element || scope.kind !== "bot") {
    dockHeight.value = 0;
    return;
  }
  dockHeight.value = element.offsetHeight;
  const observer = new ResizeObserver(entries => {
    const entry = entries[0];
    const nextHeight = entry?.borderBoxSize?.[0]?.blockSize ?? element.offsetHeight;
    const rounded = Math.round(nextHeight);
    if (dockHeight.value !== rounded) dockHeight.value = rounded;
  });
  observer.observe(element);
  onCleanup(() => observer.disconnect());
}, { immediate: true });
const voiceActive = ref(false);
const interactionLocked = computed(() => props.disabled || busy.value || deletingId.value !== undefined || rewindingId.value !== undefined || forkingId.value !== undefined || restoringAttachment.value || voiceActive.value);
const editingId = ref<string>();
// Coda 回复进行中可追加文字；等主人回答提问或授权时先答卡，不追加（服务端会把新消息当作结束提问另起一轮）。
const appendingCount = ref(0);
const asking = computed(() => messages.value.some(message => message.parts?.some(part => part.type === "tool" && part.tool.status === "running" && part.tool.question && !part.tool.question.answered)));
let controller: AbortController | undefined;
// 切换页面也可能中止本地读取，只有主人主动停止才据此记作取消。
let stopRequested: "user" | "detach" | undefined;
const appendControllers = new Set<AbortController>();
let appendQueue = Promise.resolve();
const { selectedModel, reasoningEffort, contextLimit, outputLimit, selectedModelChoice, contextWindow, modelSaving, saveModel }
  = useConversationModel(props, contextUsage, modelId => emit("modelSaved", modelId));
function applyEvent(event: AgentEvent) {
  switch (event.type) {
    case "subAgent":
    case "subAgentEvent": emit("event", event); break;
    case "report":
      if (event.parentFile !== props.sessionFile) { emit("event", event); break; }
      if (!messages.value.some(message => message.id === event.id)) messages.value.push({
        id: event.id, role: "assistant", content: event.content,
        parts: [{ id: event.id, type: "text", content: event.content }], report: { file: event.file, name: event.name },
      });
      break;
    case "modelRetry":
      retryAttempt.value = event.attempt || undefined;
      if (event.attempt) {
        tpsMeter?.pause();
        console.warn("模型请求重连", props.sessionFile, event.code, event.attempt);
      }
      break;
    case "compaction":
      compacting.value = event.active;
      if (event.active) tpsMeter?.pause();
      else tpsMeter?.noteStepStart();
      break;
    case "goalEvent": updateSessionGoal(event.goal, isGoalTerminal(event.goal)); break;
    case "session":
      latestSessionFile.value = event.file;
      emit("session", event.file);
      break;
    case "stats": {
      const nextOutput = event.stats?.tokens?.output ?? 0;
      if (tpsMeter && (busy.value || remoteRunning.value)) {
        tpsMeter.recordStepFallback(Math.max(0, nextOutput - lastStatsOutput));
      }
      if (nextOutput > 0) lastStatsOutput = nextOutput;
      stats.value = event.stats;
      contextUsage.value = event.contextUsage;
      break;
    }
    default:
      if (tpsMeter) {
        if ((event.type === "text" || event.type === "thinking") && event.delta) {
          tpsMeter.pushText(event.delta);
        } else if (event.type === "question") {
          tpsMeter.pause();
        } else if (event.type === "tool") {
          if (event.tool.status === "running") tpsMeter.pause(true);
          else tpsMeter.noteNextStepStart();
        } else if (event.type === "userMessage") {
          tpsMeter.noteStepStart();
        }
      }
      stream.receive(event);
  }
}

function receiveEvent(event: AgentEvent) {
  const wasRunning = remoteRunning.value;
  if (event.type === "done" || event.type === "error") {
    remoteRunning.value = false;
    compacting.value = false;
  } else if (["userMessage", "text", "thinking", "tool"].includes(event.type)) remoteRunning.value = true;
  if (event.type === "question" && !event.answered) {
    notifyAttention({
      kind: event.permission ? "approval" : "ask",
      title: event.permission ? "需要你授权确认" : "Coda 向你提问",
      body: event.question || event.title,
      dedupeKey: `q:${event.callId}`,
    });
  } else if (event.type === "done" && wasRunning && !(event as { cancelled?: boolean }).cancelled) {
    const file = latestSessionFile.value ?? props.sessionFile;
    const botName = scope.kind === "bot" && file ? findBot(file)?.name : undefined;
    notifyAttention({
      kind: "done",
      title: botName ? `${botName} 已完成回复` : "任务已完成",
      dedupeKey: file ? `done:${file}` : undefined,
    });
  }
  applyEvent(event);
}

function samePart(left: AgentMessagePart, right: AgentMessagePart) {
  if (left.type !== right.type) return false;
  if (left.type !== "tool" && right.type !== "tool") {
    const leftCollapsed = left.type === "thinking" ? left.collapsed : undefined;
    const rightCollapsed = right.type === "thinking" ? right.collapsed : undefined;
    return left.content === right.content && leftCollapsed === rightCollapsed;
  }
  if (left.type !== "tool" || right.type !== "tool") return false;
  return left.collapsed === right.collapsed
    && left.tool.id === right.tool.id
    && left.tool.name === right.tool.name
    && left.tool.status === right.tool.status
    && left.tool.result === right.tool.result
    && JSON.stringify(left.tool.args) === JSON.stringify(right.tool.args)
    && left.tool.question?.callId === right.tool.question?.callId
    && left.tool.question?.permissionAnswer === right.tool.question?.permissionAnswer
    && left.tool.question?.answered === right.tool.question?.answered
    && left.tool.question?.skipped === right.tool.question?.skipped;
}

function mergeMessage(previous: AgentMessage, next: AgentMessage): AgentMessage {
  const previousParts = previous.parts ?? [];
  const nextParts = next.parts?.map((part, index) => {
    const old = previousParts[index];
    if (!old || old.type !== part.type || (part.type === "tool" && old.type === "tool" && old.tool.id !== part.tool.id)) return part;
    if (part.type === "thinking" && old.type === "thinking") {
      return { ...part, id: old.id, collapsed: old.collapsed ?? part.collapsed, duration: part.duration ?? old.duration };
    }
    if (part.type === "tool" && old.type === "tool") {
      const rawQuestion = part.tool.question ?? (part.tool.status === "running" || old.tool.question?.skipped ? old.tool.question : undefined);
      const question = rawQuestion && old.tool.question?.callId === rawQuestion.callId && (old.tool.question.answered || old.tool.question.skipped)
        ? {
          ...rawQuestion,
          ...(old.tool.question.answered ? { answered: true } : {}),
          ...(old.tool.question.skipped ? { skipped: true } : {}),
        }
        : rawQuestion;
      return {
        ...part,
        id: old.id,
        collapsed: old.collapsed ?? part.collapsed,
        startedAt: part.startedAt ?? old.startedAt,
        durationMs: part.durationMs ?? old.durationMs,
        tool: { ...part.tool, question },
      };
    }
    return { ...part, id: old.id };
  });
  const at = previous.at ?? next.at;
  const keepLocalTerminal = !next.streaming && !previous.streaming && !next.entryId && !next.content && !(next.parts?.length);
  const error = next.error ?? (keepLocalTerminal ? previous.error : undefined);
  const cancelled = next.cancelled || (keepLocalTerminal && previous.cancelled) ? true : undefined;
  const unchanged = previous.entryId === next.entryId
    && previous.replyTo === next.replyTo
    && previous.content === next.content
    && previous.directTo?.file === next.directTo?.file
    && previous.goalRound?.goalId === next.goalRound?.goalId
    && previous.goalRound?.roundIndex === next.goalRound?.roundIndex
    && previous.goalRound?.maxGoalRounds === next.goalRound?.maxGoalRounds
    && Boolean(previous.queued) === Boolean(next.queued)
    && Boolean(previous.streaming) === Boolean(next.streaming)
    && previous.error === error
    && Boolean(previous.cancelled) === Boolean(cancelled)
    && previous.at === at
    && (previous.attachments?.length ?? 0) === (next.attachments?.length ?? 0)
    && previousParts.length === (nextParts?.length ?? 0)
    && previousParts.every((part, index) => samePart(part, nextParts![index]!));
  if (unchanged) return previous;
  return { ...next, id: previous.id, at, parts: nextParts, error, ...(cancelled ? { cancelled: true } : {}) };
}

// 后台进展（其他 bot 转达、例行任务）：本页不在发送、编辑或删除时，对齐服务端最新内容，复用已有消息与分段 ID 避免整行重建闪屏。
function refresh(session: AgentConversation) {
  if (busy.value || appendingCount.value > 0 || editingId.value !== undefined || deletingId.value !== undefined || rewindingId.value !== undefined || forkingId.value !== undefined || writingGoal.value) return false;
  const unresolved = pendingSends.recover(session.requestReceipts);
  const used = new Set<AgentMessage>();
  const next = session.messages.map(item => {
    const matched = messages.value.find(old => !used.has(old) && old.role === item.role && Boolean(old.report) === Boolean(item.report) && (
      item.role === "user"
        ? (item.entryId !== undefined && (old.entryId === item.entryId || old.id === item.entryId)) || old.id === item.id
          // 排队中的追加还没有会话条目：与本页刚追加或上次读到的排队消息按正文对上，送达后同一个气泡换上正式条目，不闪也不重复。
          || (!item.goalRound && !old.goalRound && !old.entryId && !old.error && (old.queued || item.queued) && old.content === item.content && old.directTo?.file === item.directTo?.file)
        : item.report
          ? old.id === item.id || (item.entryId !== undefined && old.entryId === item.entryId)
          : (item.replyTo !== undefined && old.replyTo === item.replyTo) || (item.entryId !== undefined && item.entryId !== "streaming" && (old.entryId === item.entryId || old.id === item.entryId)) || (item.id !== "streaming" && old.id === item.id)
    ));
    if (!matched) return normalizeSessionMessage(item);
    used.add(matched);
    return mergeMessage(matched, item);
  });
  // 保留本页尚未落盘但已带失败或取消状态的助手回复气泡，避免 settled -> sync() 刷掉错误提示。
  for (const old of messages.value) {
    if (used.has(old) || old.role !== "assistant" || old.entryId || old.streaming || old.report || !(old.error || old.cancelled) || !old.replyTo) continue;
    const userIndex = next.findIndex(item => item.role === "user" && item.entryId === old.replyTo);
    if (userIndex < 0) continue;
    if (next.some(item => item.role === "assistant" && !item.report && item.replyTo === old.replyTo)) continue;
    const nextUserIndex = next.findIndex((item, idx) => idx > userIndex && item.role === "user");
    if (nextUserIndex < 0) next.push(old);
    else next.splice(nextUserIndex, 0, old);
  }
  // 本页发送或追加失败、没写进会话的主人消息（标着失败）留在末尾，刷新不把文字刷掉。
  next.push(...messages.value.filter(old => !used.has(old) && old.role === "user" && !old.entryId && old.error && !old.unconfirmed));
  next.push(...unresolved);
  if (next.length !== messages.value.length || next.some((item, index) => item !== messages.value[index])) {
    messages.value = next;
  }
  remoteRunning.value = session.running ?? false;
  retryAttempt.value = session.modelRetry;
  stats.value = session.stats;
  lastStatsOutput = session.stats?.tokens.output ?? lastStatsOutput;
  contextUsage.value = session.contextUsage;
  applyRefreshGoal(session.goal ?? null);
  return true;
}

const {
  sessionGoal,
  cancellingGoal,
  writingGoal,
  goalWriteDisabled,
  recovery,
  recoveryStale,
  recoveryBlocked,
  syncingGoal,
  resolveRecovery,
  refreshOnConflict,
  goalMode,
  goalConfirmVisible,
  goalConfirmObjective,
  sessionGoalEligible,
  hasActiveGoal,
  showGoalToggle,
  visibleSessionGoal,
  updateSessionGoal,
  applyRefreshGoal,
  dismissSessionGoal,
  syncSessionGoal,
  abortGoalSync,
  openGoalStartConfirm,
  confirmGoalStart,
  resumeGoal,
  cancelGoal,
  dispose: disposeSessionGoal,
} = useSessionGoal({
  active: () => props.active,
  initialSession: () => props.initialSession,
  directory,
  activeSessionFile,
  busy,
  remoteRunning,
  locked: computed(() => interactionLocked.value || modelSaving.value),
  editingId,
  hasSelectedModel: computed(() => Boolean(selectedModelChoice.value)),
  readDraftPrompt: () => input.value?.getDraft().prompt,
  onStartOrResume: goalRequest => {
    void sendMessage(undefined, undefined, goalRequest);
  },
  onSettled: () => emit("settled"),
});

const sendBlocked = computed(() => switchingKernel.value || recoveryBlocked.value || !!writingGoal.value);
// 保存模型只拦截发送和会话写操作，不影响草稿编辑、目标开关和开场卡。
const contentLocked = computed(() => interactionLocked.value || sendBlocked.value);
const locked = computed(() => contentLocked.value || modelSaving.value);
const kernelLocked = computed(() => locked.value || remoteRunning.value || goalMode.value || hasActiveGoal.value);
const {
  key: selectionKey,
  selection: nativeSelection,
  input: nativeInput,
  loadingCatalog: nativeCatalogLoading,
  catalogError: nativeCatalogError,
  thinkingOptions: nativeThinkingOptions,
  thinkingEffort: nativeThinkingEffort,
  thinkingNeedsCatalog: nativeThinkingNeedsCatalog,
  loadCatalog: loadNativeCatalog,
  cancelCatalog: cancelNativeCatalog,
  pickModel: pickNativeModel,
  receive: receiveCatalog,
} = useNativeSelection(nativeSession, kernel, kernelKey, computed(() => kernelLocked.value || !props.active));
const nativeThinkingRef = ref<InstanceType<typeof thinkingSlider>>();
const nativeThinkingVisible = computed(() =>
  (kernel.value === "codex" || kernel.value === "agy")
  && (nativeThinkingOptions.value.length > 0 || nativeThinkingNeedsCatalog.value),
);
async function requestNativeThinking() {
  const ok = await loadNativeCatalog({ force: true, purpose: "effort" });
  if (!ok) {
    if (nativeCatalogError.value) toast.error(nativeCatalogError.value);
    return;
  }
  if (!nativeThinkingOptions.value.length) {
    toast.info("当前原生模型没有可调的推理强度档位");
    return;
  }
  await nextTick();
  nativeThinkingRef.value?.openPanel();
}
const appendable = computed(() => !externalKernel.value && scope.kind === "bot" && (busy.value || remoteRunning.value) && !asking.value && !props.disabled && !sendBlocked.value);

defineExpose({
  receiveEvent,
  refresh,
  sendPrompt,
  fillPrompt: async (prompt: string, options?: { append?: boolean }): Promise<boolean> => {
    if (!input.value) return false;
    return await input.value.fillPrompt(prompt, options);
  },
  addQuote: async (quote: QuoteReplyItem): Promise<boolean> => {
    if (!input.value) return false;
    return await input.value.addQuote(quote);
  },
  sendLink,
  stop: () => stopMessage("detach"),
  // 输入框里还有未发送的文字、附件、提及或引用：宿主代发消息前据此拒绝，避免覆盖或夹带主人的草稿
  hasDraft: () => Boolean(input.value?.hasUserDraft()),
  focusInput: () => input.value?.focus(),
  searchMessages: () => list.value?.searchMessages() ?? [],
  locateResult: (id: string) => list.value?.locateResult(id),
  scrollToBottom: () => list.value?.scrollToBottom(),
  getScrollElement: () => list.value?.getScrollElement?.(),
  isBusy: () => busy.value,
  sendBlocked,
  hasMessages: () => messages.value.length > 0,
  hasPendingState: () =>
    busy.value
    || appendingCount.value > 0
    || editingId.value !== undefined
    || deletingId.value !== undefined
    || rewindingId.value !== undefined
    || forkingId.value !== undefined
    || !!writingGoal.value
    || voiceActive.value
    || messages.value.some(item => !item.entryId && (
      (item.role === "user" && Boolean(item.error))
      || (item.role === "assistant" && !item.report && Boolean(item.error || item.cancelled))
    )),
});

// 宿主扩展点（Harness 远程联调，harnessRemoteLinkDesign §9.2）：把一条远端来信作为新回合发出，不经输入框、不碰主人的草稿。
// 现在不能发（忙、在编辑、在追加）返回 false；服务端没接下（联调会话正忙、来信已被别处投递）时撤下这条消息，由 Harness 页面按事件流里的来信状态再投。
function sendLink(link: { messageId: string; text: string; source: string; kind: "ask" | "tell"; hostId?: string }) {
  if (scope.kind !== "project" || scope.surface !== "harness" || locked.value || busy.value || remoteRunning.value) return false;
  if (editingId.value !== undefined || appendingCount.value > 0 || modelSaving.value || !input.value) return false;
  const message = reactive<AgentMessage>({
    id: crypto.randomUUID(), role: "user", content: link.text,
    link: { kind: link.kind, source: link.source, hostId: link.hostId, messageId: link.messageId }, at: new Date().toISOString(),
  });
  const resend: AppendResend = { message, accepted: false, started: () => {} };
  void sendMessage(undefined, resend).finally(() => {
    if (!resend.accepted) messages.value = messages.value.filter(item => item !== message);
  });
  return true;
}

// 开场正文只追加草稿。单独的发送按钮在恢复草稿后再次核对，不能带走既有附件、引用或别的会话。
const choosingIntro = ref(false);
async function fillSuggestion(prompt: string, send = false) {
  const editor = input.value;
  if (!editor || locked.value || choosingIntro.value) return;
  if (scope.kind !== "bot") return editor.fillPrompt(prompt);
  if (!prompt) return editor.focus();
  const file = activeSessionFile();
  const selected = kernel.value;
  const current = () => props.active && !locked.value && !remoteRunning.value && editingId.value === undefined &&
    input.value === editor && activeSessionFile() === file && kernel.value === selected && !messages.value.length;
  if (!current()) return;
  choosingIntro.value = true;
  try {
    const applied = await editor.fillPrompt(prompt, {
      append: true,
      accept: () => current() && (!send || (!editor.draftOccupied && !editor.hasUserDraft() && !goalMode.value)),
    });
    if (!send || !applied || !current() || goalMode.value) return;
    const draft = editor.getDraft();
    if (draft.attachments.length || draft.mentions.length || draft.quotes.length || draft.mentionedIds.length ||
        draft.rawPrompt.trim() !== prompt.trim()) return;
    await submitMessage();
  } finally {
    choosingIntro.value = false;
  }
}

async function sendPrompt(prompt: string) {
  if (locked.value || !input.value) return;
  if (!(await input.value.fillPrompt(prompt))) return;
  await submitMessage();
}

function submitMessage() {
  if (modelSaving.value || sendBlocked.value) return;
  if (runLocalCommand()) return;
  if (busy.value || (scope.kind === "bot" && remoteRunning.value)) return appendable.value ? appendMessage() : undefined;
  if (editingId.value) return sendMessage(messages.value.find(item => item.id === editingId.value));
  if (sessionGoalEligible.value && goalMode.value) {
    openGoalStartConfirm();
    return;
  }
  return sendMessage();
}

// 作用域提供的本地口令在页面里直接处理，不发给模型（回复进行中也不追加）；编辑消息、带附件或提及时照常发送。
// 在发送手势内同步调用，口令处理里可以直接启动音频等需要用户手势的能力。
function runLocalCommand() {
  const instance = input.value;
  if (!scope.command || !instance || editingId.value !== undefined) return false;
  const draft = instance.getDraft();
  if (draft.attachments.length || draft.mentionedIds.length || draft.quotes.length || !scope.command(draft.prompt.trim())) return false;
  void instance.clearDraft();
  return true;
}

async function copyMessage(content: string) {
  try {
    await writeClipboardText(content);
    toast.success("已复制");
  } catch {
    toast.error("复制失败，请重试");
  }
}

async function deleteMessage(item: AgentMessage) {
  if (locked.value || remoteRunning.value || item.streaming || item.report) return;
  if (scope.kind === "bot" && (item.entryId || item.replyTo)) {
    const file = props.sessionFile;
    if (!await confirmMessageRemoval(Boolean(item.replyTo)) || file !== props.sessionFile || !props.active
      || locked.value || remoteRunning.value || !messages.value.some(m => m.id === item.id && m.entryId === item.entryId)) return;
  }
  deletingId.value = item.id;
  try {
    if (item.entryId || item.replyTo) {
      if (!directory || !props.sessionFile) throw new Error("请重新打开对话后再删除");
      const { data } = await axios.delete<{ code: number; data: AgentConversation; message?: string }>(clientApi.agentMessage.path, {
        data: {
          directory, sessionFile: props.sessionFile,
          ...(item.replyTo ? { replyTo: item.replyTo } : { entryIds: [item.entryId!] }),
        },
        headers: { "x-coda-workspace": "1", "x-coda-lease": clientId() },
      });
      if (data.code !== 200) throw new Error(data.message || "删除消息失败");
      stats.value = data.data.stats;
      contextUsage.value = data.data.contextUsage;
    }
    pendingSends.settle(item.id);
    messages.value = messages.value.filter(message => message.id !== item.id
      && !(item.replyTo && message.role === "assistant" && !message.report && message.replyTo === item.replyTo)
      && !(item.role === "user" && item.entryId && message.role === "assistant" && !message.entryId && !message.report && message.replyTo === item.entryId));
  } catch (error) {
    refreshOnConflict(error);
    const message = axios.isAxiosError<{ message?: string }>(error) ? error.response?.data?.message : undefined;
    toast.error(message || (error instanceof Error ? error.message : "删除消息失败"));
  } finally {
    deletingId.value = undefined;
  }
}

async function rewindMessage(item: AgentMessage) {
  if (locked.value || remoteRunning.value || item.streaming || item.role !== "user" || !item.entryId || props.initialSession?.parentFile) return;
  const sessionFile = activeSessionFile();
  if (!directory || !sessionFile) {
    toast.error("请重新打开对话后再回退");
    return;
  }
  const confirmed = await confirmDialog
    .confirm(
      "回退将移除这条消息以及之后的全部对话记录，不会撤销工作区里已经修改的文件。确定要回退吗？",
      "回退对话",
      { type: "warning", confirmButtonText: "回退", cancelButtonText: "取消" },
    )
    .catch(() => null);
  if (!confirmed || locked.value || remoteRunning.value) return;
  rewindingId.value = item.id;
  try {
    const { data } = await axios.post<{ code: number; data: AgentConversation; message?: string }>("/api/agent/rewind", {
      directory,
      sessionFile,
      entryId: item.entryId,
    }, { headers: { "x-coda-workspace": "1", "x-coda-lease": clientId() } });
    if (data.code !== 200) throw new Error(data.message || "回退对话失败");
    if (editingId.value !== undefined) await input.value?.cancelEdit();
    messages.value = data.data.messages.map(normalizeSessionMessage);
    stats.value = data.data.stats;
    contextUsage.value = data.data.contextUsage;
    applyRefreshGoal(data.data.goal ?? null);
    emit("settled");
    toast.success("已回退对话");
  } catch (error) {
    refreshOnConflict(error);
    const message = axios.isAxiosError<{ message?: string }>(error) ? error.response?.data?.message : undefined;
    toast.error(message || (error instanceof Error ? error.message : "回退对话失败"));
  } finally {
    rewindingId.value = undefined;
  }
}

async function forkMessage(item: AgentMessage) {
  if (locked.value || remoteRunning.value || item.streaming || item.role !== "assistant" || item.report || props.initialSession?.parentFile) return;
  if (!item.replyTo && !item.entryId) return;
  const sessionFile = activeSessionFile();
  if (!directory || !sessionFile) {
    toast.error("请重新打开对话后再创建分支");
    return;
  }
  forkingId.value = item.id;
  try {
    const { data } = await axios.post<{ code: number; data: AgentConversation; message?: string }>("/api/agent/fork", {
      directory,
      sessionFile,
      ...(item.replyTo ? { replyTo: item.replyTo } : { entryId: item.entryId! }),
    }, { headers: { "x-coda-workspace": "1", "x-coda-lease": clientId() } });
    if (data.code !== 200) throw new Error(data.message || "创建对话分支失败");
    emit("forked", data.data);
    toast.success("已创建对话分支");
  } catch (error) {
    refreshOnConflict(error);
    const message = axios.isAxiosError<{ message?: string }>(error) ? error.response?.data?.message : undefined;
    toast.error(message || (error instanceof Error ? error.message : "创建对话分支失败"));
  } finally {
    forkingId.value = undefined;
  }
}

let workStopFallbackTimer: number | undefined;
function clearWorkStopFallbackTimer() {
  if (workStopFallbackTimer !== undefined) {
    window.clearTimeout(workStopFallbackTimer);
    workStopFallbackTimer = undefined;
  }
}

function stopMessage(reason: "user" | "detach" = "user") {
  for (const item of appendControllers) item.abort();
  appendControllers.clear();
  stopRequested = reason;
  clearWorkStopFallbackTimer();
  const activeController = controller;
  const streaming = Boolean(activeController);
  const stoppingGoal = Boolean(sessionGoal.value?.running);
  const sessionFile = activeSessionFile();
  // Coda 的回复在服务端独立运行，断开连接不会停止，须显式通知服务端。
  if (scope.kind === "bot" && sessionFile) {
    void fetch(clientApi.bot.path, {
      method: "POST",
      headers: { "Accept-Language": locale.value, "Content-Type": "application/json", "x-coda-workspace": "1", "x-coda-lease": clientId() },
      body: JSON.stringify({ sessionFile, stop: true }),
    }).then(() => {
      if (!streaming || stoppingGoal) emit("settled");
    }).catch(() => {});
  }
  // Work / Harness 主人手动点击停止：先显式通知服务端写 userStopped，避免客户端先断开流被记作 pageDetached；
  // 离开页面、切工程与卸载走 reason === "detach"，直接中止流按 pageDetached 落盘。
  if (scope.kind === "project" && reason === "user" && directory && sessionFile && streaming) {
    workStopFallbackTimer = window.setTimeout(() => {
      workStopFallbackTimer = undefined;
      if (controller === activeController) activeController?.abort();
    }, 1500);
    void fetch("/api/agent", {
      method: "POST",
      headers: { "Accept-Language": locale.value, "Content-Type": "application/json", "x-coda-workspace": "1", "x-coda-lease": clientId() },
      body: JSON.stringify({ directory, sessionFile, stop: true }),
      keepalive: true,
    }).then(response => {
      if (!response.ok && controller === activeController) {
        clearWorkStopFallbackTimer();
        activeController?.abort();
      }
      // 通常由回合结束触发读取。若先断流、停止回执晚到，再对齐一次最终状态。
      if (!controller && activeController?.signal.aborted) void syncSessionGoal();
    }).catch(() => {
      if (controller === activeController) {
        clearWorkStopFallbackTimer();
        activeController?.abort();
      }
    });
    return;
  }
  if (stoppingGoal) emit("reconnect");
  if (activeController) {
    activeController.abort();
    return;
  }
  remoteRunning.value = false;
  compacting.value = false;
  if (scope.kind === "project" && stoppingGoal && reason === "user") void syncSessionGoal();
}

async function uploadAttachments(attachments: AgentAttachment[], directory: string, signal: AbortSignal) {
  if (!attachments.some(item => item.file)) return;
  const files = useWorkspaceFiles(directory);
  await files.mkdir("assets/chat", true);
  signal.throwIfAborted();
  for (const attachment of attachments) {
    if (!attachment.file) continue;
    attachment.mimeType = getReadableFileMimeType(attachment.name, attachment.mimeType) ?? attachment.mimeType;
    const readableExtension = getReadableFileExtension(attachment.name, attachment.mimeType);
    const extension = readableExtension ? `.${readableExtension}` : attachment.name.match(/\.[a-zA-Z0-9]{1,10}$/)?.[0].toLowerCase() ?? "";
    const path = `assets/chat/${crypto.randomUUID()}${extension}`;
    await files.write(path, attachment.file, true, signal);
    attachment.path = path;
    attachment.file = undefined;
    signal.throwIfAborted();
  }
}

async function sendCanvasResult(event: Extract<AgentEvent, { type: "canvasCall" }>, canvasContext: CanvasContext | undefined, canvasDirectory: string | undefined, signal: AbortSignal) {
  let body: string;
  try {
    if (!canvasContext) throw new Error("当前页面没有激活的工作台");
    const result = await canvasContext.call(event, signal);
    body = JSON.stringify({ directory: canvasDirectory, callId: event.callId, result: result ?? null });
  } catch (error) {
    body = JSON.stringify({ directory: canvasDirectory, callId: event.callId, error: (error instanceof Error && error.message ? error.message : translate("工作台操作失败")).slice(0, 8000) });
  }
  const cancelled = signal.aborted;
  if (cancelled) body = JSON.stringify({ directory: canvasDirectory, callId: event.callId, error: translate("工作台操作已取消") });
  const response = await fetch("/api/agent/canvasResult", {
    method: "POST",
    headers: { "Accept-Language": locale.value, "Content-Type": "application/json", "x-coda-workspace": "1", "x-coda-lease": clientId() },
    body,
    keepalive: cancelled,
    signal: cancelled ? AbortSignal.timeout(5000) : signal,
  });
  if (!response.ok) {
    const error = await response.json().catch(() => null);
    throw new Error(error?.message || "工作台操作结果回传失败");
  }
}

// 追加到达时回复刚结束，改作新消息发出：message 是列表里已有的那条追加；accepted 表示新一轮已在服务端登记
// （收到 session、accepted 或 userMessage），同时调用 started，之后排着的追加就能排进这一轮。
// 登记前失败或被停止时 sendMessage 不提示，把错误写进 failure 交回追加调用方，由它退回文字与发送对象。
type AppendResend = { message: AgentMessage; accepted: boolean; uncertain?: boolean; failure?: string; started: () => void };

async function sendMessage(source?: AgentMessage, resend?: AppendResend, goalRequest?: GoalTurnRequest) {
  const instance = input.value;
  const draft = instance?.getDraft();
  const editing = Boolean(source && editingId.value === source.id);
  const prompt = (resend ? resend.message.content : source && !editing ? source.content : (draft?.prompt ?? "")).trim();
  const attachments = reactive((resend ? [] : source && !editing ? source.attachments ?? [] : draft?.attachments ?? []).map(item => ({ ...item })));
  const mentionedIds = resend ? [] : source && !editing ? (source.mentions ?? []).filter(mention => prompt.includes(`{{mention:${mention.id}}}`)).map(mention => mention.id)
    : draft?.mentionedIds ?? [];
  const references = resend ? [] : source && !editing ? source.mentions ?? [] : draft?.mentions ?? [];
  const mentions = references.filter(mention => mentionedIds.includes(mention.id)).map(mention => ({ ...mention }));
  if (mentionedIds.some(id => !mentions.some(mention => mention.id === id))) return toast.warning("存在无法读取的提及，请删除后重新选择");
  if (!source && !resend && editingId.value !== undefined) return;
  const resendIndex = source ? messages.value.findIndex(item => item.id === source.id) : -1;
  if (source && (source.role !== "user" || resendIndex < 0)) return;
  const localFailedSource = Boolean(source && !editing && !source.entryId && !source.unconfirmed);
  const directResendSource = Boolean(source && !editing && !source.entryId);
  const resendFrom = goalRequest
    ? undefined
    : source && !localFailedSource
      ? source.entryId ?? (source.unconfirmed ? undefined : messages.value.slice(resendIndex + 1).find(item => item.role === "user" && item.entryId)?.entryId)
      : undefined;
  const previousSourceError = source?.error;
  const hasDraftQuotes = Boolean((!source || editing) && !resend && !goalRequest && draft?.quotes.length);
  const hasDraftQuoteReply = Boolean(draft?.quotes.some(item => Boolean(item.reply?.trim())));
  if (hasDraftQuotes && !(draft?.rawPrompt.trim() || attachments.length || hasDraftQuoteReply)) return;
  const hasUserBubble = Boolean(resend || source || prompt || attachments.length);
  if (locked.value || !instance || (goalRequest && remoteRunning.value) || (!hasUserBubble && goalRequest?.action !== "resume")) return;
  if (goalRequest?.action === "start" && (prompt.length < minGoalObjectiveChars || prompt.length > maxGoalObjectiveChars)) {
    toast.warning(`会话目标描述需在 ${minGoalObjectiveChars}–${maxGoalObjectiveChars} 字之间`);
    return;
  }
  const localKernel = externalKernel.value;
  const nativeOwner = nativeSession.value;
  const requestedNative = nativeInput.value;
  if (localKernel && (goalRequest || resend || remoteRunning.value)) return toast.warning("请等当前回合结束或切回 Coda");
  if (localKernel && mentions.length) return toast.warning("外部内核不支持提及，请改用附件或切回 Coda");
  if (localKernel && attachments.length) {
    const effectiveModelKey = requestedNative.kernelModel || effectiveModelForSelection(nativeSelection.value);
    const choice = nativeSelection.value.catalog?.models.find(m => m.key === effectiveModelKey);
    let total = 0;
    for (const item of attachments) {
      const audio = item.mimeType.startsWith("audio/");
      if (item.mimeType.startsWith("video/")) return toast.warning("外部内核不支持视频附件，请切回 Coda");
      if ((audio && choice?.audio === false) || (item.mimeType.startsWith("image/") && choice?.image === false))
        return toast.warning("当前原生模型不支持此附件，请在输入框左侧选择其他模型");
      if (audio && localKernel === "codexCoda") return toast.warning("Codex 的 Coda 模型通道不支持音频，请换用支持音频的原生模型");
      const limit = audio ? (localKernel === "agy" ? 16 : 12) : item.mimeType.startsWith("image/") ? 16 : 10;
      const size = item.file?.size ?? 0;
      if (size > limit * 1024 * 1024) return toast.warning(`${item.name} 超过 ${limit} MiB 上限`);
      total += size;
    }
    if (total > 20 * 1024 * 1024) return toast.warning("外部内核每条消息的附件合计不能超过 20 MiB");
  }
  const model = selectedModelChoice.value;
  if (!directory) return toast.warning("请先打开项目");
  if (!model && (!localKernel || localKernel === "codexCoda")) return toast.warning("请先选择模型");

  const savedDraft = !source && !resend && hasUserBubble ? instance.snapshotDraft() : undefined;
  const requestController = new AbortController();
  const canvasContext = createCanvasContext?.();
  // Coda 页没有提供 canvas：它的工作台调用另走 workbenchCall，在后台的 Work 工作台执行。
  const canvasDirectory = canvasContext && scope.kind === "project" ? directory : undefined;
  controller = requestController;
  stopRequested = undefined;
  abortGoalSync();
  let detached = false;
  busy.value = true;
  compacting.value = false;
  const now = new Date().toISOString();
  const reply = reactive<AgentMessage>({ id: crypto.randomUUID(), role: "assistant", kernel: localKernel, content: "", parts: [], streaming: true, at: now });
  const userMessage = resend?.message ?? (hasUserBubble ? reactive<AgentMessage>({ id: crypto.randomUUID(), role: "user", content: prompt, attachments, mentions, at: now }) : undefined);
  let ownsStream = !remoteRunning.value;
  let forwarded = false;
  if (!source) {
    if (userMessage && !messages.value.includes(userMessage)) messages.value.push(userMessage);
    if (ownsStream) messages.value.push(reply);
  } else if (directResendSource && source) {
    source.error = undefined;
    if (ownsStream) messages.value.push(reply);
  }
  // 外部内核首次授权在接收原话前发卡，重发也要给授权卡留出可见的回复气泡。
  if (localKernel && source && ownsStream && !messages.value.includes(reply)) messages.value.push(reply);
  const clientRequestId = crypto.randomUUID();
  let posted = false;
  let accepted = false;
  let currentReply = reply;
  if (ownsStream) stream.begin(reply);
  const handledCanvasCalls = new Set<string>();
  const pendingQuestions = new Map<string, string>();
  const activeChildFiles = new Set<string>();
  const finishStats = anonymousData.startAgent(scope.kind === "bot" ? "coda" : scope.surface === "harness" ? "harness" : "work");
  let goalStatus: GoalStatus | undefined;
  let serverCancelled = false;
  try {
    if (!source && !resend && hasUserBubble) await instance.clearDraft();
    requestController.signal.throwIfAborted();
    await uploadAttachments(attachments, directory, requestController.signal);
    // bot 家目录与独立 Harness 代码目录不强绑 Work 的 .coda.json 清单，也不登记到 Work 最近项目列表。
    if (scope.kind === "project" && scope.surface !== "harness") {
      const prepared = await prepareCloudProject(directory);
      workspaceStore.updateManifest(directory, prepared.manifest);
    }
    requestController.signal.throwIfAborted();
    if (scope.kind === "bot" && userMessage) pendingSends.remember(clientRequestId, userMessage, source?.unconfirmed ? source.id : undefined);
    posted = true;
    const response = await fetch(scope.kind === "bot" ? clientApi.bot.path : "/api/agent", {
      method: "POST",
      headers: {
        "Accept-Language": locale.value, "Content-Type": "application/json", "x-coda-workspace": "1", "x-coda-lease": clientId(),
        ...(localKernel || scope.surface === "harness" && isTauriShell && isDesktop && !isMobile && !isRemoteConnection
          && !goalRequest && !source && !resend ? { "x-coda-desktop": "1" } : {}),
      },
      body: JSON.stringify({
        prompt, mentions, attachments: attachments.map(({ name, path, mimeType }) => ({ name, path, mimeType })),
        ...(scope.kind === "bot"
          ? {
            clientRequestId, localKernel, ...requestedNative,
            ...(goalRequest ? { goal: goalRequest } : {}),
          }
          : {
            directory,
            // Harness 页面：宿主按来源判定后为本机主人的顶层回合开放本机终端与后台服务。
            ...(scope.surface === "harness" ? { harness: true } : {}),
            // 远程联调来信：宿主按编号取出原文开回合，不信任这里的 prompt（harnessRemoteLinkDesign §9.2）。
            ...(scope.surface === "harness" && userMessage?.link?.messageId ? { linkMessageId: userMessage?.link?.messageId } : {}),
            ...(goalRequest ? { goal: goalRequest } : {}),
          }),
        modelId: model?.modelId, thinkingLevel: reasoningEffort.value || undefined, sessionFile: activeSessionFile(), resendFrom,
        contextWindow: contextLimit.value, maxOutputTokens: outputLimit.value,
        canvas: canvasContext?.id && canvasDirectory ? { id: canvasContext.id, tools: canvasContext.tools } : undefined,
      }),
      signal: requestController.signal,
    });
    for await (const event of readAgentEvents(response, requestController.signal)) {
      if (event.type === "kernelCatalog") {
        if (nativeOwner && nativeOwner === nativeSession.value && event.kernel === localKernel) receiveCatalog(event);
        continue;
      }
      if (resend && !resend.accepted && (event.type === "session" || event.type === "accepted" || event.type === "userMessage")) {
        resend.accepted = true;
        resend.started();
      }
      // 子任务复用发起委派时的工作台与取消通道，界面切换不改变工具执行目标。
      let toolEvent: AgentEvent = event;
      let scope = "";
      while (toolEvent.type === "subAgentEvent") {
        if (toolEvent.event.type === "done" || toolEvent.event.type === "error") activeChildFiles.delete(toolEvent.file);
        else activeChildFiles.add(toolEvent.file);
        scope += `${toolEvent.file}/`;
        toolEvent = toolEvent.event;
      }
      if (toolEvent.type === "question") {
        pendingQuestions.set(`${scope}${toolEvent.toolCallId}`, toolEvent.callId);
        if (!toolEvent.answered) {
          notifyAttention({
            kind: toolEvent.permission ? "approval" : "ask",
            title: toolEvent.permission ? "需要你授权确认" : "Coda 向你提问",
            body: toolEvent.question || toolEvent.title,
            dedupeKey: `q:${toolEvent.callId}`,
          });
        }
      }
      if (toolEvent.type === "tool" && toolEvent.tool.status !== "running") pendingQuestions.delete(`${scope}${toolEvent.tool.id}`);
      if (toolEvent.type === "canvasCall") {
        if (handledCanvasCalls.has(toolEvent.callId)) throw new Error("收到重复的工作台调用");
        handledCanvasCalls.add(toolEvent.callId);
        await sendCanvasResult(toolEvent, canvasContext, canvasDirectory, requestController.signal);
        continue;
      }
      if (toolEvent.type === "workbenchCall") {
        if (handledCanvasCalls.has(toolEvent.callId)) throw new Error("收到重复的工作台调用");
        handledCanvasCalls.add(toolEvent.callId);
        await sendWorkbenchResult(toolEvent, requestController.signal);
        continue;
      }
      if (event.type === "accepted" || event.type === "userMessage") pendingSends.settle(clientRequestId);
      if (event.type === "goalEvent") {
        goalStatus = event.goal.running ? "active" : event.goal.status;
      }
      if (event.type === "done") serverCancelled = event.cancelled === true;
      if (event.type === "error" && (event as { code?: unknown }).code === "leaseLost") confirmLeaseLost();
      switch (event.type) {
        case "accepted":
          forwarded = true;
          if (source && (source.unconfirmed || localFailedSource || !resendFrom)) {
            const currentIndex = messages.value.indexOf(source);
            if (currentIndex >= 0) messages.value.splice(currentIndex, 1);
            if (userMessage && !messages.value.includes(userMessage)) messages.value.push(userMessage);
            if (editing) await instance.restoreEditingDraft();
          } else if (editing) {
            await instance.restoreEditingDraft();
          }
          if (ownsStream) {
            stream.finish();
            messages.value = messages.value.filter(message => message !== reply);
          }
          break;
        case "userMessage":
          // 回复中追加的消息或后续自动续跑轮送达模型：由流归并插在当前回复之后，并开始新的回复气泡。
          if (accepted) {
            applyEvent(event);
            currentReply = messages.value.findLast(message => message.role === "assistant" && message.streaming) ?? currentReply;
            break;
          }
          // 空正文继续会话目标：不插入乐观主人气泡，将首个带 goalRound 的 userMessage 放在回复气泡之前。
          if (!userMessage && !source) {
            messages.value = messages.value.filter(message => message !== reply);
            if (!ownsStream) stream.begin(reply);
            reply.replyTo = event.id;
            accepted = true;
            ownsStream = true;
            applyEvent(event);
            if (!messages.value.includes(reply)) messages.value.push(reply);
            break;
          }
          if (!ownsStream) {
            messages.value.push(reply);
            stream.begin(reply);
          }
          if (userMessage) userMessage.entryId = event.id;
          reply.replyTo = event.id;
          if (source && !accepted && userMessage) {
            messages.value = messages.value.filter(message => message !== reply);
            const currentIndex = messages.value.indexOf(source);
            if (source.unconfirmed || localFailedSource || !resendFrom) {
              if (currentIndex >= 0) messages.value.splice(currentIndex, 1);
              messages.value.push(userMessage, reply);
            } else {
              if (currentIndex >= 0) {
                messages.value.splice(currentIndex, messages.value.length - currentIndex, userMessage, reply);
              } else {
                messages.value.push(userMessage, reply);
              }
              stats.value = undefined;
              lastStatsOutput = 0;
              contextUsage.value = undefined;
            }
            if (editing) await instance.restoreEditingDraft();
          }
          accepted = true;
          ownsStream = true;
          applyEvent(event);
          break;
        case "stats":
          if (source && !accepted) break;
          applyEvent(event);
          break;
        default: applyEvent(event);
      }
    }
    if (serverCancelled || goalStatus === "cancelled") finishStats("cancelled");
    else if (goalStatus === "paused" || goalStatus === "blocked") finishStats(goalStatus);
    if (source && !accepted && !forwarded) throw new Error("服务端未确认重发，请重新打开对话后重试");
    if (!forwarded && !serverCancelled && (goalStatus === "completed" || (!goalRequest && !goalStatus))) {
      finishStats("success");
      const file = latestSessionFile.value ?? props.sessionFile;
      const botName = scope.kind === "bot" && file ? findBot(file)?.name : undefined;
      notifyAttention({
        kind: "done",
        title: botName ? `${botName} 已完成回复` : "任务已完成",
        body: currentReply.content,
        dedupeKey: `done:${file ?? clientRequestId}`,
      });
    }
    emit("sent", mentionPlainText(stripLeadingQuotes(prompt) || prompt, mentions) || attachments[0]?.name || (goalRequest ? "继续会话目标" : "新对话"));
  } catch (error) {
    // 各入口断流后都只计已知结果。Coda 还会在后台继续，改由读取会话续上进度。
    const disconnected = posted && (requestController.signal.aborted || isStreamDetached(error));
    if (stopRequested === "user" || serverCancelled || goalStatus === "cancelled") finishStats("cancelled");
    else if (!disconnected) finishStats("failed");
    else if (goalStatus === "paused" || goalStatus === "blocked") finishStats(goalStatus);
    else if (goalStatus === "completed") finishStats("success");
    if (scope.kind === "bot" && !stopRequested && disconnected) {
      if (!accepted && !forwarded && !requestController.signal.aborted) {
        if (resend) resend.uncertain = true;
        messages.value = messages.value.filter(item => item !== reply);
        if (source && (source.unconfirmed || directResendSource)) {
          reconcileSend(clientRequestId, source);
        } else if (userMessage) {
          reconcileSend(clientRequestId, userMessage);
        } else {
          emit("reconnect");
        }
      } else emit("reconnect");
      detached = true;
      if (editing && !accepted && !forwarded && input.value === instance) await instance.restoreEditingDraft();
      stream.detach();
      remoteRunning.value = accepted || forwarded || remoteRunning.value;
      return;
    }
    const needsRecovery = refreshOnConflict(error);
    if (resend && !resend.accepted) {
      messages.value = messages.value.filter(item => item !== reply);
      if (!requestController.signal.aborted) resend.failure = error instanceof Error && error.message ? error.message : "发送失败，请重试";
      return;
    }
    // 终帧和重新打开会话后均可能先收到发送手势，后收到核实列表。回填前保留期间新写的草稿。
    const restoreUnsentDraft = async () => {
      if (!savedDraft || !userMessage || input.value !== instance || editingId.value !== undefined || instance.hasUserDraft()) return false;
      messages.value = messages.value.filter(item => item !== userMessage);
      // 上传成功的项已有工作区路径，未完成的项仍保留 File。重发只需上传后者。
      const restoredDraft = localKernel ? { ...savedDraft, attachments: attachments.map(item => ({ ...item })) } : savedDraft;
      await instance.restoreDraft(restoredDraft, { focus: props.active });
      return true;
    };
    if (requestController.signal.aborted) {
      if (!accepted || !ownsStream) {
        if (!accepted && !forwarded) {
          messages.value = messages.value.filter(item => item !== reply);
          if (savedDraft && userMessage) {
            if (!(await restoreUnsentDraft())) userMessage.error = "已取消发送";
          } else if (directResendSource && source) {
            source.error = source.unconfirmed ? (previousSourceError || "发送状态待确认") : "已取消发送";
          }
        }
        toast.info("已停止生成");
      } else {
        currentReply.cancelled = true;
      }
      if (ownsStream && props.initialSession?.parentFile && props.sessionFile) {
        emit("event", { type: "subAgentEvent", file: props.sessionFile, event: { type: "done", cancelled: true } });
      }
      return;
    }
    const errorCode = (error as { code?: unknown; response?: { data?: { data?: { code?: unknown }; code?: unknown } } })?.code
      ?? (error as { response?: { data?: { data?: { code?: unknown }; code?: unknown } } })?.response?.data?.data?.code;
    if (errorCode === "leaseLost") confirmLeaseLost();
    const responseMessage = (error as { response?: { data?: { message?: string } } })?.response?.data?.message;
    const message = responseMessage || (error instanceof Error ? error.message : "发送失败，请重试");
    if (!accepted || !ownsStream) {
      if (!accepted && !forwarded) {
        messages.value = messages.value.filter(item => item !== reply);
      }
      const restored = (needsRecovery || Boolean(localKernel)) && !accepted && !forwarded && await restoreUnsentDraft();
      if (directResendSource && source) source.error = message;
      else if (userMessage && !restored) userMessage.error = message;
      toast.error(message);
    } else {
      currentReply.error = message;
    }
    if (ownsStream && props.initialSession?.parentFile && props.sessionFile) {
      emit("event", { type: "subAgentEvent", file: props.sessionFile, event: { type: "error", message } });
    }
  } finally {
    if (!detached || accepted || forwarded || stopRequested) pendingSends.forget(clientRequestId);
    if (!detached) for (const file of activeChildFiles) emit("event", { type: "subAgentEvent", file, event: { type: "error", message: "委派连接已结束，请重新打开子会话查看结果" } });
    // ACT: Bun 的流断开事件可能不触发；Work 主动结束仍在等待的提问，不依赖断开通知。
    // Coda 的提问随回复留在服务端，回到对话后照常作答，只在主人点停止时结束。
    if (scope.kind !== "bot" || stopRequested) {
      for (const callId of pendingQuestions.values()) {
        void fetch(clientApi.agentAnswer.path, {
          method: "POST", headers: { "Accept-Language": locale.value, "Content-Type": "application/json", "x-coda-workspace": "1", "x-coda-lease": clientId() },
          body: JSON.stringify({ directory, callId, cancelled: true }), keepalive: true,
        }).catch(() => {});
      }
    }
    if (ownsStream && !forwarded && !detached) stream.finish();
    clearWorkStopFallbackTimer();
    compacting.value = false;
    busy.value = false;
    retryAttempt.value = undefined;
    controller = undefined;
    emit("settled");
  }
}

// 等本页正在接收的回复结束（服务端回“已结束”后它很快结束），最多等 resendWaitMs；主人点停止或页面卸载时立即结束等待。
const resendWaitMs = 10000;
function whenIdle(signal: AbortSignal) {
  return new Promise<void>(resolve => {
    const finish = () => { clearTimeout(timer); stop(); signal.removeEventListener("abort", finish); resolve(); };
    const timer = setTimeout(finish, resendWaitMs);
    const stop = watch(busy, value => { if (!value) finish(); });
    signal.addEventListener("abort", finish, { once: true });
  });
}

// 把一条“回复已结束”的追加作为新消息发出：新一轮在服务端登记后返回，排在它后面的追加就能排进这一轮。
// 单独传话另起的是独立回合，不能再追加，等它整轮结束再返回，后面的追加届时按“已结束”改作新消息。
// 主人点停止（signal）后不再发出。返回值的 accepted 为 false 时没能交给服务端，由调用方退回文字（failure 是具体原因）。
async function resendAsNew(message: AgentMessage, signal: AbortSignal) {
  const started = Promise.withResolvers<void>();
  const resend: AppendResend = { message, accepted: false, started: started.resolve };
  if (busy.value && !signal.aborted) await whenIdle(signal);
  if (busy.value || signal.aborted) return resend;
  const sending = sendMessage(undefined, resend);
  await Promise.race([started.promise, sending]);
  return resend;
}

// 回复进行中追加文字：服务端排进当前回复，这一步结束后送达模型，送达时随当前回复流换上服务端的消息。
async function appendMessage() {
  const instance = input.value;
  const draft = instance?.getDraft();
  const prompt = draft?.prompt.trim() ?? "";
  if (!instance || !draft || !appendable.value || !prompt) return;
  if (draft.attachments.length || draft.mentionedIds.length) return toast.warning("回复进行中只能追加文字，附件请等当前回复结束后发送");
  const model = selectedModelChoice.value;
  if (!model) return toast.warning("请先选择模型");
  const userMessage = reactive<AgentMessage>({ id: crypto.randomUUID(), role: "user", content: prompt, at: new Date().toISOString() });
  messages.value.push(userMessage);
  const requestController = new AbortController();
  appendControllers.add(requestController);
  appendingCount.value++;
  await instance.clearDraft();
  const task = appendQueue.then(async () => {
    let failure: unknown;
    let accepted = false;
    const clientRequestId = crypto.randomUUID();
    pendingSends.remember(clientRequestId, userMessage);
    try {
      const response = await fetch(clientApi.bot.path, {
        method: "POST",
        headers: { "Accept-Language": locale.value, "Content-Type": "application/json", "x-coda-workspace": "1", "x-coda-lease": clientId() },
        body: JSON.stringify({ prompt, clientRequestId, modelId: model.modelId, thinkingLevel: reasoningEffort.value || undefined, sessionFile: props.sessionFile, append: true }),
        signal: requestController.signal,
      });
      // 追加只排进当前回复，服务端不为追加另起一轮：回复已结束时页面改为发新消息，正等答卡等其他拒绝时文字退回输入框。
      for await (const event of readAgentEvents(response, requestController.signal)) if (event.type === "accepted") accepted = true;
      if (!accepted) throw new Error("服务端未确认追加，请重试");
    } catch (error) {
      failure = error;
    }
    // 追加的取消通道与计数覆盖到改发与退回结束：等待改发时主人点停止也能取消，期间页面刷新不会把这条气泡刷掉。
    try {
      if (!failure || accepted || stopRequested || (!requestController.signal.aborted && !isStreamDetached(failure))) pendingSends.forget(clientRequestId);
      if (!failure || requestController.signal.aborted) return;
      refreshOnConflict(failure);
      if (isStreamDetached(failure)) {
        if (!accepted) reconcileSend(clientRequestId, userMessage);
        else emit("reconnect");
        return;
      }
      let message = failure instanceof Error ? failure.message : "追加失败，请重试";
      // 回复在追加到达前刚结束（服务端已等它彻底收尾）：直接作为新消息发出，后面排着的追加接着排进这条新回复，不用主人重发。
      if ((failure as { code?: unknown }).code === "ENDED") {
        const resend = await resendAsNew(userMessage, requestController.signal);
        if (resend.accepted || resend.uncertain) return;
        if (resend.failure) message = resend.failure;
      }
      if (!requestController.signal.aborted) toast.error(message);
      const restorable = input.value === instance && !instance.getDraft().prompt.trim();
      if (!restorable) {
        userMessage.error = message;
        return;
      }
      messages.value = messages.value.filter(item => item !== userMessage);
      await instance.fillPrompt(prompt);
    } finally {
      appendControllers.delete(requestController);
      appendingCount.value--;
    }
  });
  appendQueue = task.catch(() => {});
  return task;
}

const liveBotTargets = computed(() => {
  const sessionBot = props.sessionFile ? findBot(props.sessionFile) : undefined;
  const sessionRunning = busy.value || (remoteRunning.value && (props.active || Boolean(sessionBot?.running)));
  if (scope.kind !== "bot" || !props.sessionFile || !sessionRunning) {
    return { running: false, entries: [] as [string, string][] };
  }
  const activeReply = messages.value.findLast(item => item.role === "assistant" && item.streaming);
  const entries = new Map<string, string>();
  for (const part of activeReply?.parts ?? []) {
    if (part.type !== "tool" || part.tool.name !== botTools.message || part.tool.status !== "running") continue;
    if (part.tool.question && !part.tool.question.answered) continue;
    let details: { file?: unknown; status?: unknown; progress?: unknown } | undefined;
    if (typeof part.tool.result === "string" && part.tool.result) {
      try {
        const parsed: unknown = JSON.parse(part.tool.result);
        if (parsed && typeof parsed === "object") details = parsed as { file?: unknown; status?: unknown; progress?: unknown };
      } catch { /* 忽略非 JSON 中间结果 */ }
    }
    const args = (part.tool.args && typeof part.tool.args === "object" ? part.tool.args : {}) as { bot?: unknown };
    const rawRef = (typeof details?.file === "string" && details.file) || (typeof args.bot === "string" && args.bot) || "";
    const target = findBotByRef(rawRef, { singleOnly: true });
    if (!target || target.file === props.sessionFile) continue;
    if (scope.group?.() && !sessionBot?.members?.includes(target.file)) continue;
    const statusAction = typeof details?.status === "string" && details.status ? toolLabel(details.status, "running") : "";
    const stage = typeof details?.progress === "string" ? details.progress : "";
    const label = statusAction || stage || (scope.group?.() ? "正在群聊中回复" : "正在协作回复");
    entries.set(target.file, label);
  }
  return { running: true, entries: [...entries] };
});

let previousLiveSessionFile: string | undefined;
let previousLiveMembers = new Set<string>();
let previousLiveRunning = false;

watch([() => props.sessionFile, liveBotTargets] as const, ([file, current]) => {
  if (scope.kind !== "bot") return;
  if (previousLiveSessionFile && previousLiveSessionFile !== file) {
    setLiveBotActivity(previousLiveSessionFile, null);
    previousLiveMembers = new Set();
    previousLiveRunning = false;
  }
  previousLiveSessionFile = file;
  if (!file) return;
  const nextMembers = new Map(current.entries);
  const memberFinished = [...previousLiveMembers].some(memberFile => !nextMembers.has(memberFile));
  const remoteSettled = previousLiveRunning && !current.running && !busy.value;
  previousLiveMembers = new Set(nextMembers.keys());
  previousLiveRunning = current.running;
  setLiveBotActivity(file, current.running ? { running: true, members: nextMembers } : null);
  if ((current.running && memberFinished) || remoteSettled) {
    void loadBots().catch(() => {});
  }
}, { immediate: true });

// Harness 输入框的草稿跟着对话走：同一工程内切换对话时视图一直保留，草稿本就还在；切换工程、离开页面会卸载视图，
// 这时记下草稿，同一对话（新对话按工程）下次挂载时填回，不抢焦点。工程在挂载时取定，卸载时作用域可能已换到新工程。
const draftDirectory = scope.kind === "project" && scope.surface === "harness" ? scope.directory() : undefined;
onMounted(() => {
  if (!draftDirectory || !input.value) return;
  const draft = takeDraft(draftKey(draftDirectory, props.sessionFile));
  if (draft) void input.value.restoreDraft(draft, { focus: false });
});

onBeforeUnmount(() => {
  clearWorkStopFallbackTimer();
  disposeSessionGoal();
  const draft = draftDirectory ? input.value?.draftToKeep() : undefined;
  if (draftDirectory && draft) keepDraft(draftKey(draftDirectory, props.sessionFile), draft);
  if (scope.kind === "bot" && previousLiveSessionFile) {
    setLiveBotActivity(previousLiveSessionFile, null);
  }
  pauseAllMedia();
  controller?.abort();
  for (const item of appendControllers) item.abort();
  appendControllers.clear();
});
</script>

<style scoped lang="scss">
.agentConversation {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-height: 0;
  overflow: hidden;

  // Coda 输入条在回复中亮起光云（§9.4），光要从输入条底边向下透出约 26px：纵向不裁切，横向仍裁切。
  &.botSurface {
    overflow: clip visible;
  }

  // Harness 中栏满宽承载滚动区，输入条居中限宽 660px，压缩提示与目标状态条同步居中对齐。
  &.harnessSurface {
    .composerDock {
      .compactionStatus {
        box-sizing: border-box;
        width: calc(100% - var(--uiSpace48));
        max-width: 660px;
        margin: 0 auto var(--uiSpace8);
      }

      .goalStatusBar,
      .recoveryCard {
        width: calc(100% - var(--uiSpace48));
        max-width: 660px;
        margin: var(--uiSpace8) auto 0;
      }
    }
  }

  .composerDock {
    display: flex;
    flex-shrink: 0;
    flex-direction: column;

    .recoveryCard {
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      justify-items: start;
      gap: var(--uiSpace12);
      box-sizing: border-box;
      max-height: min(32dvh, 280px);
      margin: 0 var(--uiSpace12) var(--uiSpace8);
      padding: var(--uiSpace16);
      overflow: auto;
      overscroll-behavior: contain;
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgSurface);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      overflow-wrap: anywhere;

      strong {
        color: var(--uiTextPrimary);
        font-size: var(--uiFontTitleSm);
        line-height: var(--uiLineTitleSm);
        font-weight: 600;
      }

      .recoveryItem {
        min-width: 0;
        user-select: text;

        .toolName {
          color: var(--uiTextPrimary);
          font-weight: 500;
          margin-inline-end: var(--uiSpace4);
        }

        .recoveryActions {
          display: flex;
          flex-wrap: wrap;
          gap: var(--uiSpace8);
          margin-top: var(--uiSpace8);
        }
      }
    }

    // 不透明、叠在消息流之上：内容滚到这里就被顶边盖住。
    &.covering {
      position: relative;
      z-index: 1;
      background: var(--uiBgCanvas);
    }
  }

  .compactionStatus {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace6);
    margin: 0 var(--uiSpace12) var(--uiSpace8);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);

    .spinIcon {
      flex-shrink: 0;
      animation: spin 1s linear infinite;
    }

    @media (prefers-reduced-motion: reduce) {
      .spinIcon {
        animation: none;
      }
    }
  }
}

@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}
</style>
