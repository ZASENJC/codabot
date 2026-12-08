<template>
  <div class="ccConversation">
    <div ref="scrollRef" class="ccScroll" @scroll.passive="onScroll">
      <!-- 草稿态：选执行位置（远程主机 + 远端目录），发出第一条时在那里新开终端运行原版 Claude Code（§6.2） -->
      <div v-if="!session" class="ccDraft">
        <img :src="claudeCodeLogo" class="ccDraftLogo" alt="" aria-hidden="true" />
        <h2 class="ccDraftTitle">在远程主机上运行 Claude Code</h2>
        <p class="ccDraftSub">中栏显示远端终端里原版 Claude Code 的会话，终端在右栏随时可看；不用 <code>claude -p</code>。</p>

        <div v-if="!remote.hosts.value.length" class="ccDraftEmpty">
          <span>还没有远程主机。</span>
          <button type="button" class="ccLinkBtn" @click="emit('openRemote')">添加主机</button>
        </div>
        <div v-else class="ccPlace" role="group" aria-label="执行位置">
          <label class="ccPlaceRow">
            <span class="ccPlaceLabel">主机</span>
            <select v-model="draftHostId" class="ccSelect" aria-label="远程主机">
              <option v-for="host in remote.hosts.value" :key="host.hostId" :value="host.hostId">
                {{ host.alias }}{{ hostConnected(host.hostId) ? "" : "（未连接）" }}
              </option>
            </select>
            <span class="ccDot" :class="{ on: hostConnected(draftHostId) }" aria-hidden="true" />
            <button v-if="draftHostId && !hostConnected(draftHostId)" type="button" class="ccLinkBtn" :disabled="connector.busy.value" @click="connector.connect(draftHostId)">
              {{ connector.busy.value ? "连接中…" : "连接" }}
            </button>
          </label>
          <label class="ccPlaceRow">
            <span class="ccPlaceLabel">目录</span>
            <input v-model.trim="draftCwd" class="ccInput" placeholder="远端绝对路径，如 /home/me/project" spellcheck="false" aria-label="远端目录" />
            <button type="button" class="ccLinkBtn" :disabled="!hostConnected(draftHostId)" @click="pickerOpen = true">浏览…</button>
          </label>
          <p v-if="draftHint" class="ccPlaceHint">{{ draftHint }}</p>
        </div>
        <p v-if="store.startError.value" class="ccError" role="alert">{{ store.startError.value }}</p>
      </div>

      <div v-else class="ccMessageList">
        <button v-if="conv?.hasMore" type="button" class="ccOlder" :disabled="conv.loadingOlder" @click="store.loadOlder()">
          {{ conv.loadingOlder ? "正在载入…" : "载入更早的消息" }}
        </button>
        <div v-if="conv?.loading && !conv.entries.length" class="ccCenter">
          <component :is="spinnerIcon" :size="14" />
          <span>正在读取会话记录…</span>
        </div>
        <p v-else-if="conv?.error" class="ccCenter">{{ conv.error }}</p>
        <p v-else-if="!view.messages.length && !startPhaseText" class="ccCenter">
          {{ ended ? "终端已结束。" : `${session.cwd} · 发出第一条消息后，会话会出现在这里。` }}
        </p>

        <messageRows :messages="rows" :busy="working" :directory="session.cwd" />

        <!-- 排队中：工作中发出的消息，CC 回合结束后自动送达（§6.4）；会话记录还没写排队时用屏幕上的 -->
        <div v-for="(text, index) in pendingQueue" :key="`q${index}`" class="ccQueued">
          <span class="ccQueuedTag">排队中</span>
          <span class="ccQueuedText">{{ text }}</span>
        </div>

        <!-- 新建过程：启动、等待空闲、遇到对话框 -->
        <div v-if="startPhaseText" class="ccStatusRow" role="status">
          <component :is="spinnerIcon" v-if="store.startPhase.value !== 'blocked'" :size="14" />
          <span>{{ startPhaseText }}</span>
        </div>

        <!-- 运行中指示：实时层的转圈行（动词、耗时与 token 数，§5） -->
        <div v-else-if="working" class="ccStatusRow" role="status">
          <span class="ccPulse" aria-hidden="true" />
          <span class="ccSpinnerText">{{ spinnerText }}</span>
        </div>

        <!-- 等待主人：去终端作答（§6.5） -->
        <div v-if="awaiting" class="ccAwait" role="alert">
          <icon-alert-triangle :size="15" aria-hidden="true" />
          <span>需要在终端作答：{{ dialogLabel }}</span>
          <button type="button" class="ccLinkBtn" @click="openTerminal">去终端</button>
        </div>

        <p v-if="store.startError.value" class="ccError" role="alert">{{ store.startError.value }}</p>
      </div>
    </div>

    <!-- 终端输入框里已有半句（PROMPT_NOT_EMPTY） -->
    <div v-if="conflict" class="ccConflict" role="alertdialog" aria-label="终端输入框里有未发送的文字">
      <span>终端输入框里已有未发送的文字。</span>
      <button type="button" class="ccLinkBtn" :disabled="sending" @click="resolveConflict('clear')">清空终端输入框后发送</button>
      <button type="button" class="ccLinkBtn" @click="resolveConflict('terminal')">去终端</button>
      <button type="button" class="ccLinkBtn muted" @click="resolveConflict('cancel')">取消</button>
    </div>

    <!-- 输入浮岛 -->
    <div
      class="ccComposer"
      :class="{ expanded: composerExpanded, dragging: draggingFiles }"
      @dragover.prevent="draggingFiles = true"
      @dragleave="draggingFiles = false"
      @drop.prevent="onDrop">
      <component :is="glowField" v-if="glowField" class="ccGlow" :on="true" :live="working" />
      <div class="ccCard">
        <div v-if="attachments.length" class="ccChips">
          <span v-for="(file, index) in attachments" :key="index" class="ccChip">
            <icon-photo :size="12" aria-hidden="true" />
            <span>{{ file.name || "图片" }}</span>
            <button type="button" class="ccChipRemove" aria-label="移除附件" @click="attachments.splice(index, 1)">×</button>
          </span>
        </div>
        <textarea
          ref="textareaRef"
          v-model="text"
          class="ccTextarea"
          rows="1"
          :placeholder="placeholder"
          :disabled="inputDisabled"
          aria-label="发给 Claude Code"
          @focus="composerExpanded = true"
          @blur="composerExpanded = Boolean(text)"
          @keydown="onKeydown"
          @paste="onPaste"
          @input="autoGrow" />
        <div class="ccBar">
          <button type="button" class="ccIconBtn" title="附加图片" aria-label="附加图片" :disabled="inputDisabled" @click="imageInputRef?.click()">
            <icon-photo :size="16" aria-hidden="true" />
          </button>
          <input ref="imageInputRef" type="file" accept="image/*" multiple hidden @change="onPickImages" />
          <!-- 状态条：模型、思考强度、权限模式与上下文用量（取自会话记录，§6.6；点一下去终端） -->
          <div v-if="session" class="ccMeta">
            <button v-if="meta.model" type="button" class="ccMetaChip" :title="`模型 ${meta.model}（在终端里用 /model 切换）`" @click="openTerminal">
              <img :src="claudeCodeLogo" class="ccMetaLogo" alt="" aria-hidden="true" />
              <span>{{ shortModel(meta.model) }}</span>
            </button>
            <span v-if="meta.effort" class="ccMetaChip plain" :title="`思考强度 ${meta.effort}`">{{ meta.effort }}</span>
            <button v-if="meta.permissionMode" type="button" class="ccMetaChip" :title="`权限模式 ${meta.permissionMode}（在终端里按 Shift+Tab 切换）`" @click="openTerminal">
              {{ modeLabel(meta.permissionMode) }}
            </button>
            <span v-if="meta.contextTokens" class="ccMetaChip plain" title="最近一次请求的上下文用量">{{ formatTokens(meta.contextTokens) }}</span>
          </div>
          <span class="ccSpacer" />
          <button
            v-if="working && !text.trim() && !attachments.length"
            type="button"
            class="ccSendBtn stop"
            title="停止（Esc）"
            aria-label="停止"
            @click="onStop">
            <icon-player-stop-filled :size="14" aria-hidden="true" />
          </button>
          <button
            v-else
            type="button"
            class="ccSendBtn"
            :disabled="!canSend"
            :title="working ? '排队发送（回车）' : '发送（回车）'"
            :aria-label="working ? '排队发送' : '发送'"
            @click="submit()">
            <icon-arrow-up :size="16" aria-hidden="true" />
          </button>
        </div>
      </div>
    </div>

    <connectDialog
      :flow="connector.flow.value"
      :busy="connector.busy.value"
      :hostLabel="hostLabel(connector.flow.value?.hostId)"
      :canForget="connector.flow.value?.kind === 'changed'"
      @close="connector.close()"
      @trust="connector.trust($event)"
      @answer="connector.answer($event)"
      @forget="connector.forgetFingerprint()" />
    <dirTreePicker
      v-if="draftHostId && hostConnected(draftHostId)"
      v-model="pickerOpen"
      :title="`选择远端目录（${hostLabel(draftHostId)}）`"
      :source="remoteDirSource(draftHostId)"
      :initialPath="draftCwd || undefined"
      @pick="draftCwd = $event" />
  </div>
</template>

<script setup lang="ts">
// 中栏 Claude Code 内核视图（设计 harnessTermViewDesign §6）：会话来自远端终端里原版 CC 的会话记录（结构层）与屏幕（实时层），
// 输入按真人输入经 `compose` 写进终端；工作中回车即走 CC 原生排队，停止发 `Escape`，对话框到终端作答。
import { computed, nextTick, onMounted, ref, watch } from "vue";
import { IconAlertTriangle, IconArrowUp, IconPhoto, IconPlayerStopFilled } from "@tabler/icons-vue";
import { useHost } from "../host";
import connectDialog from "../remote/connectDialog.vue";
import { useConnectFlow } from "../remote/connectFlow";
import dirTreePicker from "../remote/files/dirTreePicker.vue";
import { remoteDirSource } from "../remote/files/dirSources";
import { uploadFiles } from "../remote/remoteApi";
import { useRemoteSession } from "../remote/remoteSession";
import { useSyncStore } from "../remote/sync/syncStore";
import { blobUploadLimitBytes } from "../remote/terminalUpload";
import messageRows from "../rows/messageRows.vue";
import type { AcpMessagePart, AcpToolCall } from "@coda/contracts/harnessAcp";
import type { RowMessage } from "../rows/toolMeta";
import { buildCcMessages, normalizeText } from "./ccMessages";
import type { CcSendResult, CcStore } from "./ccSession";
import claudeCodeLogo from "./claudeCodeLogo.svg";

const props = defineProps<{
  /** 本机工程目录（左栏归属）。 */
  directory: string;
  store: CcStore;
}>();

const emit = defineEmits<{
  /** 打开右栏远程面并切到该终端。 */
  openTerminal: [hostId: string, terminalId: string];
  /** 打开右栏远程面（添加主机）。 */
  openRemote: [];
  sessionCreated: [sessionId: string];
}>();

const { toast, components: { spinnerIcon, glowField } } = useHost();
const remote = useRemoteSession();
const syncStore = useSyncStore();
const connector = useConnectFlow(remote);

const scrollRef = ref<HTMLElement>();
const textareaRef = ref<HTMLTextAreaElement>();
const imageInputRef = ref<HTMLInputElement>();
const text = ref("");
const attachments = ref<File[]>([]);
const composerExpanded = ref(false);
const draggingFiles = ref(false);
const sending = ref(false);
const pickerOpen = ref(false);
const conflict = ref<{ text: string; files: File[] } | null>(null);
const stickToBottom = ref(true);

const session = computed(() => props.store.activeSession.value);
const terminal = computed(() => props.store.activeTerminal.value);
const conv = computed(() => props.store.activeConversation.value);
const view = computed(() => buildCcMessages(conv.value?.entries ?? []));
const meta = computed(() => conv.value?.meta ?? {});
const working = computed(() => terminal.value?.agent.state === "working");
const awaiting = computed(() => terminal.value?.agent.state === "awaitingHuman" && props.store.startPhase.value !== "blocked");
const ended = computed(() => Boolean(session.value) && (!terminal.value || terminal.value.status === "ended"));

// —— 实时层（§5.3）：屏幕上会话记录里还没有的进行中内容，合进消息列表末尾；会话记录到达后按规范化文本去掉 ——

const live = computed(() => (working.value ? conv.value?.live ?? null : null));

/** 当前回合（最后一条用户消息之后）会话记录里的正文，规范化后用于比对。 */
const turnTexts = computed(() => {
  const messages = view.value.messages;
  let start = messages.length;
  while (start > 0 && messages[start - 1]!.role !== "user") start -= 1;
  return messages.slice(start).flatMap(item => (item.parts ?? []).flatMap(part => (part.type === "text" ? [normalizeText(part.text)] : [])));
});

const liveText = computed(() => {
  const text = live.value?.text;
  if (!text) return "";
  const key = normalizeText(text).slice(0, 48);
  if (!key) return "";
  return turnTexts.value.some(done => done.includes(key) || (done.length >= 8 && key.startsWith(done.slice(0, 48)))) ? "" : text;
});

function lastRunningTool(messages: RowMessage[]): AcpToolCall | undefined {
  const last = messages.at(-1);
  if (!last || last.role !== "assistant" || last.note) return undefined;
  return [...(last.parts ?? [])].reverse().find((part): part is Extract<AcpMessagePart, { type: "tool" }> => part.type === "tool" && part.tool.status === "in_progress")?.tool;
}

/** 消息列表 + 实时内容：运行中工具的输出尾部填进会话记录里那个还没结果的调用，正在生成的正文接在末尾。 */
const rows = computed<RowMessage[]>(() => {
  const messages = view.value.messages;
  const current = live.value;
  if (!current || (!current.tool && !liveText.value)) return messages;
  const extra: AcpMessagePart[] = [];
  let out = messages;
  const running = current.tool ? lastRunningTool(messages) : undefined;
  if (current.tool && running) {
    const last = messages.at(-1)!;
    const parts = (last.parts ?? []).map(part => (part.type === "tool" && part.tool === running ? { type: "tool" as const, tool: { ...running, output: current.tool!.lines.join("\n") } } : part));
    out = [...messages.slice(0, -1), { ...last, parts }];
  } else if (current.tool) {
    extra.push({ type: "tool", tool: { toolCallId: "live:tool", name: current.tool.title || "运行中", title: current.tool.title, kind: "execute", status: "in_progress", args: {}, output: current.tool.lines.join("\n") } });
  }
  if (liveText.value) extra.push({ type: "text", text: liveText.value });
  if (!extra.length) return out;
  const last = out.at(-1);
  if (last && last.role === "assistant" && !last.note) return [...out.slice(0, -1), { ...last, parts: [...(last.parts ?? []), ...extra] }];
  return [...out, { id: "live", role: "assistant", text: "", parts: extra, createdAt: Date.now() }];
});

const pendingQueue = computed(() => (view.value.pending.length ? view.value.pending : live.value?.queued ?? []));

const spinnerText = computed(() => {
  const spinner = live.value?.spinner;
  if (!spinner) return "Claude Code 正在执行…（可以继续输入，回车即排队）";
  return `${spinner.verb}…${spinner.detail ? `（${spinner.detail}）` : ""}`;
});

const dialogLabels: Record<string, string> = {
  trust: "信任目录",
  signIn: "登录",
  onboarding: "初次引导",
  resume: "续接选择",
  permission: "权限确认",
  unknownDialog: "终端里的对话框",
};
const dialogLabel = computed(() => dialogLabels[terminal.value?.agent.dialog ?? "unknownDialog"] ?? "终端里的对话框");

const startPhaseText = computed(() => {
  switch (props.store.startPhase.value) {
    case "connecting": return "正在连接主机…";
    case "opening": return "正在远端新开终端并启动 Claude Code…";
    case "waiting": return "等待 Claude Code 就绪…";
    case "blocked": return `Claude Code 启动时需要在终端作答（${dialogLabel.value}），完成后会自动发出第一条消息`;
    case "sending": return "正在发出第一条消息…";
    default: return "";
  }
});

const inputDisabled = computed(() => Boolean(session.value) && (ended.value || Boolean(props.store.startPhase.value)));
const canSend = computed(() => !sending.value && !inputDisabled.value && Boolean(text.value.trim() || attachments.value.length) && (Boolean(session.value) || draftReady.value));
const placeholder = computed(() => {
  if (!session.value) return "在所选主机与目录启动 Claude Code 并发送…";
  if (ended.value) return "终端已结束";
  return working.value ? "回车排队，CC 本回合结束后送达…" : "发给 Claude Code（/ 开头为斜杠命令）";
});

// —— 草稿：执行位置 ——

const locationKey = (directory: string) => `coda.harness.cc.location:${directory}`;
const draftHostId = ref("");
const draftCwd = ref("");

function hostConnected(hostId: string) {
  return remote.hostStates.value[hostId]?.status === "connected";
}

function hostLabel(hostId: string | undefined) {
  return remote.hosts.value.find(item => item.hostId === hostId)?.alias ?? "";
}

/** 当前工程在该主机上的同步绑定远端路径，没有就用主机的默认远端目录。 */
function defaultCwd(hostId: string): string {
  const binding = syncStore.list.value.find(item => item.binding.hostId === hostId && props.directory.startsWith(item.binding.localDirectory))?.binding;
  if (binding) {
    const rest = props.directory.slice(binding.localDirectory.length).replace(/\\/g, "/").replace(/^\/+/, "");
    return rest ? `${binding.remotePath.replace(/\/+$/, "")}/${rest}` : binding.remotePath;
  }
  return remote.hosts.value.find(item => item.hostId === hostId)?.defaultRemoteDir ?? "";
}

function restoreLocation() {
  let saved: { hostId?: string; cwd?: string } = {};
  try {
    saved = JSON.parse(localStorage.getItem(locationKey(props.directory)) ?? "{}");
  } catch {
    saved = {};
  }
  const hosts = remote.hosts.value;
  const bound = syncStore.list.value.find(item => props.directory.startsWith(item.binding.localDirectory))?.binding.hostId;
  const hostId = [saved.hostId, bound, remote.selectedHostId.value, hosts[0]?.hostId].find(id => id && hosts.some(item => item.hostId === id)) ?? "";
  draftHostId.value = hostId;
  draftCwd.value = saved.hostId === hostId && saved.cwd ? saved.cwd : defaultCwd(hostId);
}

watch(() => [props.directory, remote.hosts.value.length] as const, restoreLocation, { immediate: true });
watch(draftHostId, (hostId, previous) => {
  if (previous && hostId !== previous) draftCwd.value = defaultCwd(hostId);
});

const draftReady = computed(() => hostConnected(draftHostId.value) && draftCwd.value.startsWith("/"));
const draftHint = computed(() => {
  if (!draftHostId.value) return "";
  if (!hostConnected(draftHostId.value)) return "先连接主机，再发送第一条消息。";
  if (!draftCwd.value) return "填写或浏览选择远端目录。";
  if (!draftCwd.value.startsWith("/")) return "远端目录须是绝对路径。";
  return "";
});

// —— 发送 ——

async function uploadAll(terminalId: string, files: File[]): Promise<string[]> {
  if (!files.length) return [];
  const total = files.reduce((sum, file) => sum + file.size, 0);
  if (total > blobUploadLimitBytes) throw new Error("附件合计超过 25 MiB");
  const blobs = await Promise.all(files.map(async (file, index) => ({ name: file.name || `image-${Date.now()}-${index + 1}.png`, data: await readBase64(file) })));
  const result = await uploadFiles(terminalId, { blobs, paste: false });
  return result.files.map(item => item.remotePath);
}

function readBase64(file: File) {
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(reader.error ?? new Error("读取文件失败"));
    reader.onload = () => resolve(String(reader.result).replace(/^data:[^,]*,/, ""));
    reader.readAsDataURL(file);
  });
}

async function submit(clearPrompt = false, pending?: { text: string; files: File[] }) {
  const message = pending?.text ?? text.value;
  const files = pending?.files ?? [...attachments.value];
  if (!message.trim() && !files.length) return;
  sending.value = true;
  try {
    if (!session.value) {
      await createAndSend(message, files);
      return;
    }
    const terminalId = terminal.value?.terminalId;
    if (!terminalId) return;
    let uploaded: string[] = [];
    try {
      uploaded = await uploadAll(terminalId, files);
    } catch (error) {
      toast.error(error instanceof Error ? error.message : "上传附件失败");
      return;
    }
    if (!pending) {
      text.value = "";
      attachments.value = [];
      void nextTick(autoGrow);
    }
    stickToBottom.value = true;
    handleResult(await props.store.send(message, { uploaded, clearPrompt }), { text: message, files });
  } finally {
    sending.value = false;
  }
}

async function createAndSend(message: string, files: File[]) {
  if (!draftReady.value) return;
  localStorage.setItem(locationKey(props.directory), JSON.stringify({ hostId: draftHostId.value, cwd: draftCwd.value }));
  text.value = "";
  attachments.value = [];
  stickToBottom.value = true;
  const sessionId = await props.store.create({
    hostId: draftHostId.value,
    cwd: draftCwd.value,
    project: props.directory,
    text: message,
    upload: files.length ? terminalId => uploadAll(terminalId, files) : undefined,
  });
  if (sessionId) emit("sessionCreated", sessionId);
  else text.value = message;
}

function handleResult(result: CcSendResult, original: { text: string; files: File[] }) {
  if (result.ok) {
    conflict.value = null;
    if (result.outcome.tookControl) toast.info("已从 Harness 收回这个终端的控制权");
    return;
  }
  if (result.code === "PROMPT_NOT_EMPTY") {
    conflict.value = { text: original.text, files: [] };
    return;
  }
  if (result.code === "AWAITING_HUMAN") {
    toast.warning(`Claude Code 正在等待在终端作答（${dialogLabel.value}），请先去终端处理`);
  } else {
    toast.error(result.message);
  }
  if (!text.value) text.value = original.text;
}

function resolveConflict(action: "clear" | "terminal" | "cancel") {
  const pending = conflict.value;
  conflict.value = null;
  if (!pending) return;
  if (action === "clear") void submit(true, pending);
  else {
    if (!text.value) text.value = pending.text;
    if (action === "terminal") openTerminal();
  }
}

async function onStop() {
  const result = await props.store.stop();
  if (!result.ok) toast.error(result.message);
}

function onKeydown(event: KeyboardEvent) {
  if (event.isComposing || event.keyCode === 229) return;
  if (event.key === "Enter" && !event.shiftKey && !event.altKey) {
    event.preventDefault();
    if (canSend.value) void submit();
  } else if (event.key === "Escape" && working.value && !text.value) {
    event.preventDefault();
    void onStop();
  }
}

function addFiles(files: File[]) {
  const images = files.filter(file => file.type.startsWith("image/"));
  if (images.length < files.length) toast.warning("中栏只能附加图片；其他文件请拖进右栏终端上传");
  attachments.value = [...attachments.value, ...images];
}

function onPaste(event: ClipboardEvent) {
  const files = [...(event.clipboardData?.files ?? [])];
  if (!files.length) return;
  event.preventDefault();
  addFiles(files);
}

function onDrop(event: DragEvent) {
  draggingFiles.value = false;
  addFiles([...(event.dataTransfer?.files ?? [])]);
}

function onPickImages(event: Event) {
  const input = event.target as HTMLInputElement;
  addFiles([...(input.files ?? [])]);
  input.value = "";
}

function autoGrow() {
  const el = textareaRef.value;
  if (!el) return;
  el.style.height = "auto";
  el.style.height = `${Math.min(el.scrollHeight, 240)}px`;
}

function openTerminal() {
  const current = session.value;
  if (current?.terminalId) emit("openTerminal", current.hostId, current.terminalId);
}

// —— 状态条文字 ——

function shortModel(model: string) {
  return model.replace(/^claude-/, "").replace(/-\d{8}$/, "");
}

const modeLabels: Record<string, string> = {
  default: "逐项确认",
  acceptEdits: "自动接受编辑",
  plan: "计划模式",
  bypassPermissions: "跳过确认",
  auto: "自动模式",
};

function modeLabel(mode: string) {
  return modeLabels[mode] ?? mode;
}

function formatTokens(value: number) {
  return value >= 1000 ? `${(value / 1000).toFixed(value >= 100_000 ? 0 : 1)}k 上下文` : `${value} 上下文`;
}

// —— 贴底跟随 ——

function onScroll() {
  const el = scrollRef.value;
  if (!el) return;
  stickToBottom.value = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
  if (el.scrollTop < 40 && conv.value?.hasMore) void props.store.loadOlder();
}

watch(
  () => [conv.value?.entries.length, pendingQueue.value.length, working.value, awaiting.value, props.store.startPhase.value, liveText.value.length, live.value?.tool?.lines.length],
  () => {
    if (!stickToBottom.value) return;
    void nextTick(() => {
      const el = scrollRef.value;
      if (el) el.scrollTop = el.scrollHeight;
    });
  },
);

watch(() => props.store.activeSessionId.value, () => {
  stickToBottom.value = true;
  conflict.value = null;
});

function focusInput() {
  textareaRef.value?.focus();
}

onMounted(autoGrow);

defineExpose({ focusInput });
</script>

<style lang="scss" scoped>
.ccConversation {
  position: relative;
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
}

.ccScroll {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: var(--uiSpace16) var(--uiSpace24) var(--uiSpace8);
}

.ccMessageList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace14);
  max-width: 880px;
  width: 100%;
  margin: 0 auto;
}

.ccDraft {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: var(--uiSpace10);
  max-width: 520px;
  margin: 12vh auto 0;
  text-align: center;
}

.ccDraftLogo {
  width: 32px;
  height: 32px;
}

.ccDraftTitle {
  margin: 0;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontTitleSm, 16px);
  font-weight: 600;
}

.ccDraftSub,
.ccDraftEmpty,
.ccPlaceHint {
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  code { font-family: var(--uiFontMono); }
}

.ccPlace {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  width: 100%;
  margin-top: var(--uiSpace8);
  text-align: left;
}

.ccPlaceRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  min-width: 0;
}

.ccPlaceLabel {
  flex-shrink: 0;
  width: 32px;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
}

.ccSelect,
.ccInput {
  flex: 1;
  min-width: 0;
  height: 30px;
  padding: 0 var(--uiSpace8);
  border: 1px solid var(--uiBorderDefault);
  border-radius: var(--uiRadiusSm);
  background: var(--uiBgSurface);
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);

  &:focus-visible {
    outline: 2px solid var(--uiFocusRing, var(--uiBrand));
    outline-offset: 1px;
  }
}

.ccInput { font-family: var(--uiFontMono); }

.ccDot {
  flex-shrink: 0;
  width: 7px;
  height: 7px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiTextTertiary);

  &.on { background: var(--uiSuccessIcon, var(--uiBrand)); }
}

.ccLinkBtn {
  flex-shrink: 0;
  padding: 2px var(--uiSpace6);
  border: none;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiBrandText, var(--uiBrand));
  font: inherit;
  font-size: var(--uiFontLabel);
  cursor: pointer;

  &:hover:not(:disabled) { background: var(--uiFillSubtle); }
  &:disabled { color: var(--uiTextTertiary); cursor: default; }
  &.muted { color: var(--uiTextSecondary); }
}

.ccCenter,
.ccStatusRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  margin: 0;
  padding: 0 var(--uiSpace8);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}

.ccCenter { justify-content: center; padding: var(--uiSpace24) 0; }

// 运行中：§9.4 品牌色光点，与行组件的 rowPulse 同形。
.ccPulse {
  display: inline-grid;
  flex-shrink: 0;
  place-items: center;
  width: 14px;
  height: 14px;

  &::before {
    content: "";
    width: 6px;
    height: 6px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrand);
    animation: ccPulse var(--uiDurationPulse) var(--uiEaseInOut) infinite;
  }
}

.ccSpinnerText {
  font-variant-numeric: tabular-nums;
}

@keyframes ccPulse {
  0%, 100% { transform: scale(1); opacity: 0.92; }
  50% { transform: scale(1.16); opacity: 1; }
}

@media (prefers-reduced-motion: reduce) {
  .ccPulse::before { animation: none; }
}

.ccOlder {
  align-self: center;
  padding: 2px var(--uiSpace10);
  border: none;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontCaption);
  cursor: pointer;
}

.ccQueued {
  display: flex;
  align-items: baseline;
  justify-content: flex-end;
  gap: var(--uiSpace8);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
}

.ccQueuedTag {
  flex-shrink: 0;
  padding: 0 var(--uiSpace6);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
}

.ccQueuedText {
  max-width: 70%;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.ccAwait,
.ccConflict {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
  padding: var(--uiSpace8) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiWarningTint, var(--uiFillSubtle));
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
}

.ccConflict {
  width: calc(100% - 48px);
  max-width: 660px;
  margin: 0 auto var(--uiSpace8);
}

.ccError {
  margin: 0;
  color: var(--uiDangerText);
  font-size: var(--uiFontBodySm);
}

// 输入浮岛：与 ACP 输入浮岛同一种观感（淡底板卡片 + 光云，展开时变宽变方）。
.ccComposer {
  position: relative;
  isolation: isolate;
  flex-shrink: 0;
  width: calc(100% - 48px);
  max-width: 560px;
  margin: var(--uiSpace8) auto 28px;
  border-radius: 21px;
  transition: max-width 240ms cubic-bezier(0.22, 1, 0.36, 1), border-radius 240ms cubic-bezier(0.22, 1, 0.36, 1);

  &.expanded {
    max-width: 660px;
    border-radius: 14px;
  }

  &.dragging .ccCard { background: var(--uiFillDefault); }
}

.ccGlow { z-index: 1; }

.ccCard {
  position: relative;
  z-index: 2;
  display: flex;
  flex-direction: column;
  border-radius: inherit;
  background: var(--uiBgSurface);

  @media (prefers-reduced-transparency: reduce), (forced-colors: active) {
    box-shadow: var(--uiShadowFloat);
  }
}

.ccChips {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace6);
  padding: 10px 12px 0;
}

.ccChip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 2px 8px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font-size: 11.5px;
}

.ccChipRemove {
  border: none;
  background: transparent;
  color: var(--uiTextTertiary);
  cursor: pointer;
}

.ccTextarea {
  width: 100%;
  min-height: 40px;
  max-height: 240px;
  padding: 10px 14px 4px;
  border: none;
  outline: none;
  resize: none;
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  &::placeholder { color: var(--uiTextTertiary); }
}

.ccBar {
  display: flex;
  align-items: center;
  gap: var(--uiSpace4);
  min-width: 0;
  padding: 4px 8px 8px;
}

.ccMeta {
  display: flex;
  align-items: center;
  gap: var(--uiSpace2);
  min-width: 0;
  overflow: hidden;
}

.ccMetaChip {
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  gap: 4px;
  height: 26px;
  padding: 0 var(--uiSpace6);
  border: none;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontLabel);
  white-space: nowrap;
  cursor: pointer;

  &:hover { background: var(--uiFillSubtle); color: var(--uiTextPrimary); }
  &.plain { cursor: default; &:hover { background: transparent; color: var(--uiTextSecondary); } }
}

.ccMetaLogo {
  width: 14px;
  height: 14px;
}

.ccSpacer { flex: 1; }

.ccIconBtn,
.ccSendBtn {
  display: inline-grid;
  flex-shrink: 0;
  place-items: center;
  width: 28px;
  height: 28px;
  border: none;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextSecondary);
  cursor: pointer;

  &:disabled { opacity: 0.45; cursor: default; }
}

.ccIconBtn:hover:not(:disabled) { background: var(--uiFillSubtle); color: var(--uiTextPrimary); }

.ccSendBtn {
  background: var(--uiBrand);
  color: var(--uiOnBrand, #fff);

  &.stop { background: var(--uiTextPrimary); color: var(--uiBgSurface); }
}
</style>
