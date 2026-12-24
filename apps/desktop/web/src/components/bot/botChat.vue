<template>
  <section ref="root" class="botChat" :aria-label="`与 ${bot.name} 对话`" @wheel.capture="handleChatWheel">
    <div class="chatBody" @click="openMember" @contextmenu="onChatContextMenu">
      <chatFind v-if="finding && active" ref="finder" :messages="searchMessages" :room="!!bot.members" @select="locateResult" @close="closeFind" />
      <groupRoomChat
        v-if="bot.members"
        ref="groupView"
        :bot="bot"
        :active="active"
        :initialSession="session ?? null" />
      <conversation
        v-else-if="session"
        ref="view"
        :active="active"
        :initialSession="session"
        :sessionFile="bot.file"
        :disabled="false"
        :placeholder="inputPlaceholder"
        :intro="intro"
        @modelSaved="onModelSaved"
        @settled="onSettled"
        @reconnect="recoveryReads = 3"
        @retryIntro="generateIntro" />
      <div v-else-if="error" class="chatNotice" role="alert">
        <p>{{ error }}</p>
        <actionButton variant="secondary" size="medium" compactTouch @click="load">重试</actionButton>
      </div>
      <div v-else class="chatNotice" aria-busy="true" aria-label="正在打开" />
    </div>
    <button
      v-if="bot.preset === 'fish' && !isMobile"
      type="button"
      class="fishPetShortcut floatButton"
      :class="{ on: overlayRunning }"
      :disabled="togglingOverlay"
      :aria-busy="togglingOverlay"
      :aria-pressed="overlayRunning"
      :aria-label="overlayRunning ? '收起大肥鱼桌宠' : '打开大肥鱼桌宠'"
      :title="overlayRunning ? '收起大肥鱼桌宠' : '打开大肥鱼桌宠'"
      @click="toggleFishPetOverlay">
      <icon-fish :size="20" aria-hidden="true" />
      <span v-if="overlayRunning" class="activeDot" aria-hidden="true" />
    </button>
    <dropdownMenu v-if="bot.members" ref="memberMenu" trigger="contextmenu" virtualTriggering :virtualRef="memberAnchor" placement="bottom-start" :menuLabel="menuMember?.name" @command="runMemberCommand">
      <template #dropdown>
        <template v-if="menuMember">
          <dropdownItem command="mention" :icon="IconAt">@{{ menuMember.name }}</dropdownItem>
          <dropdownItem command="detail" :icon="IconInfoCircle">详情</dropdownItem>
        </template>
      </template>
    </dropdownMenu>
    <dropdownMenu ref="fileMenu" trigger="contextmenu" virtualTriggering :virtualRef="fileAnchor" placement="bottom-start" menuLabel="文件操作" @command="runFileCommand">
      <template #dropdown>
        <template v-if="menuFile">
          <dropdownItem command="copyName" :icon="IconCopy">复制文件名</dropdownItem>
          <dropdownItem command="copyPath" :icon="IconCopy">复制绝对路径</dropdownItem>
          <dropdownItem v-if="hostCapabilities.revealFile" command="revealFile" :icon="IconFolderOpen">在文件夹中打开</dropdownItem>
        </template>
      </template>
    </dropdownMenu>
  </section>
</template>

<script lang="ts">
import { clientApi } from "@coda/contracts/clientApi";
const introTimeoutMs = 30_000;
let introQueue: Promise<void> = Promise.resolve();

// 全局串行化开场白流式请求，避免连续新建或切换多个空会话时占满本机 HTTP/1.1 同源连接池。
function runIntroSerial<T>(signal: AbortSignal, task: () => Promise<T>): Promise<T> {
  const previous = introQueue;
  let release!: () => void;
  const slot = new Promise<void>(resolve => { release = resolve; });
  introQueue = previous.then(() => slot, () => slot);
  return new Promise<T>((resolve, reject) => {
    if (signal.aborted) {
      release();
      reject(signal.reason);
      return;
    }
    let started = false;
    const onAbort = () => {
      if (!started) {
        release();
        reject(signal.reason);
      }
    };
    signal.addEventListener("abort", onAbort, { once: true });
    previous.finally(() => {
      signal.removeEventListener("abort", onAbort);
      if (signal.aborted) {
        release();
        reject(signal.reason);
        return;
      }
      started = true;
      task().then(resolve, reject).finally(release);
    });
  });
}
</script>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, provide, ref, shallowRef, watch } from "vue";
import { IconAt, IconCopy, IconFish, IconFolderOpen, IconInfoCircle } from "@tabler/icons-vue";
import { toast } from "@/components/ui/toast";
import { parseBotIntro } from "@coda/bot";
import { locale } from "@coda/i18n/vue";
import { readAgentEvents } from "@/components/agent/replyStream";
import { parseCustomModelKey } from "@coda/contracts/customModel";
import { magpieDefaultModel, modelChoices, resolveModelChoice } from "@/stores/settings";
import { hostCapabilities } from "@/lib/host";
import { isMobile, isRemoteConnection } from "@/lib/platform";
import { isSpeechSupported } from "@/lib/speechInput";
import { mobileConnection } from "@/lib/mobile";
import { copyDialogFileName, copyDialogFilePath, readFileDataset, resolveDialogFile, revealDialogFile, workspaceDisplayName, type ResolvedDialogFile } from "@/lib/codaFiles";
import conversation from "@/components/agent/conversation.vue";
import actionButton from "@/components/ui/actionButton.vue";
import dropdownItem from "@/components/ui/dropdownItem.vue";
import dropdownMenu from "@/components/ui/dropdownMenu.vue";
import groupRoomChat from "./groupRoomChat.vue";
import chatFind from "./chatFind.vue";
import { useMenuCommand } from "@/lib/menuCommand";
import { agentScopeKey, useAgentScope } from "@/components/agent/scope";
import type { AgentConversation, AgentIntro } from "@/components/agent/types";
import { haptic } from "@/lib/haptics";
import { libraryOf } from "./botLibrary";
import { botLastModel, botRequest, errorMessage, findBot, isBotRunning, loadBots, type BotIntro, type BotSummary } from "./botState";

// 对话区只有消息与输入框；重命名在卡牌上就地进行。
const { bot, active } = defineProps<{ bot: BotSummary; active: boolean }>();
const emit = defineEmits<{ open: [file: string]; detail: [file: string] }>();
type DropdownMenuHandle = { handleOpen: () => void; handleClose: () => void };
const root = ref<HTMLElement>();
const memberMenu = ref<DropdownMenuHandle>();
const memberAnchor = shallowRef({ getBoundingClientRect: () => new DOMRect() });
const menuMember = shallowRef<BotSummary>();
const fileMenu = ref<DropdownMenuHandle>();
const fileAnchor = shallowRef({ getBoundingClientRect: () => new DOMRect() });
const menuFile = shallowRef<ResolvedDialogFile>();
const parentScope = useAgentScope();
provide(agentScopeKey, {
  kind: "bot",
  locatorHost: () => root.value,
  directory: () => parentScope.directory(),
  workspace: () => bot.workspace,
  storeId: () => bot.storeId,
  group: () => Boolean(bot.members),
  groupMembers: () => (bot.members ?? []).flatMap(memberFile => {
    const item = findBot(memberFile);
    return item && !item.members ? [{ file: item.file, name: item.name, storeId: item.storeId }] : [];
  }),
  command: prompt => parentScope.command?.(prompt) ?? false,
  previewDocument: file => parentScope.previewDocument?.(file, bot.file) ?? false,
});
const scope = parentScope;
const session = ref<AgentConversation>();
// 输入框没有麦克风按钮，支持语音识别时提示按住输入框说话：手机按住说话松开即发送，其他端按住转文字。
const holdHint = isSpeechSupported() ? isMobile ? "，按住说话" : "，按住转文字" : "";
const inputPlaceholder = computed(() =>
  bot.workspace ? `给 ${bot.name} 发消息${holdHint} · ${workspaceDisplayName(bot.workspace)}` : `给 ${bot.name} 发消息${holdHint}`,
);
const knownFiles = computed(() => {
  const list = bot.members ? (groupView.value?.currentMessages() ?? session.value?.messages) : session.value?.messages;
  return list ? libraryOf(list, scope.directory(), bot.storeId, bot.workspace) : [];
});
const error = ref("");
const view = ref<InstanceType<typeof conversation>>();
const groupView = ref<InstanceType<typeof groupRoomChat>>();
const finder = ref<InstanceType<typeof chatFind>>();
const finding = ref(false);
function handleChatWheel(event: WheelEvent) {
  const target = event.target;
  if (target instanceof Element && target.closest(".messageList, .contentRail, .amapSdkCanvas, .mapShell, .composerDock, input, textarea, [contenteditable='true']")) return;
  const scrollElement = view.value?.getScrollElement?.();
  if (!scrollElement || !event.deltaY || scrollElement.scrollHeight <= scrollElement.clientHeight) return;
  event.preventDefault();
  scrollElement.scrollTop += event.deltaY;
}
const searchMessages = computed(() => finding.value && active
  ? (bot.members ? groupView.value?.currentMessages() : view.value?.searchMessages()) ?? []
  : []);

function locateResult(id: string) {
  if (active && finding.value) (bot.members ? groupView.value : view.value)?.locateResult(id);
}
function openFind() {
  if (!active || !session.value || root.value?.closest("[inert]")) return;
  // modalDialog 关闭后默认保留在 DOM 中，只有仍在显示的模态框需要独占焦点。
  if (Array.from(document.querySelectorAll('[aria-modal="true"]')).some(panel => panel.getClientRects().length > 0)) return;
  finding.value = true;
  finder.value?.focus();
}
function closeFind() {
  finding.value = false;
  if (active) view.value?.focusInput();
}
useMenuCommand("bot.find", openFind);
watch(() => active, visible => {
  if (!visible && finding.value) {
    finding.value = false;
    (bot.members ? groupView.value : view.value)?.locateResult("");
  }
});
const introState = ref<AgentIntro>({});
const introDirty = ref(false);
// 本页正在生成或刚生成的开场（含改名后重新生成）优先，其次是已保存的；后台改名待重生成时不回退旧开场。
const intro = computed<AgentIntro | undefined>(() => {
  const value = introState.value.greeting || introState.value.loading || introState.value.error
    ? introState.value
    : introDirty.value ? undefined : bot.intro;
  return isMobile && bot.isDefault && value ? { ...value, suggestions: [] } : value;
});
// ACT: 启动推荐与页面新建的例行任务用会话最近一次选的模型（每轮结束后随会话刷新），新会话沿用主人上次选的，都没有时取第一个可用模型；以后可改为跟随输入框的选择。
const activeSessionModelId = computed(() => {
  const id = session.value?.modelId;
  if (!id) return undefined;
  if (modelChoices.value.length > 0) {
    return resolveModelChoice(id, modelChoices.value)?.modelId;
  }
  return parseCustomModelKey(id)?.providerId === "magpie" && !magpieDefaultModel.value ? undefined : id;
});
const modelId = computed(() => activeSessionModelId.value
  || (botLastModel.value?.modelId ? resolveModelChoice(botLastModel.value.modelId, modelChoices.value)?.modelId : undefined)
  || modelChoices.value[0]?.modelId);
let seenModified = bot.modified;
let refreshing = false;

function readSession() {
  return botRequest<AgentConversation>("get", clientApi.agentGet.path, { directory: scope.directory(), sessionFile: bot.file });
}

async function load() {
  error.value = "";
  try {
    seenModified = bot.modified;
    session.value = await readSession();
  } catch (err) {
    error.value = errorMessage(err, "读取对话失败");
  }
}
void load();

type IntroEvent = { type: "text"; delta: string; message?: string } | ({ type: "intro"; message?: string } & BotIntro);
let introController: AbortController | undefined;

function cancelIntro() {
  const current = introController;
  introController = undefined;
  if (current) current.abort();
  if (introState.value.loading) introState.value = {};
}

// 开场白流式返回：边收边按行解析，招呼和推荐写到哪显示到哪；收到校验后的结果才算完成，推荐按钮在此之前不可点。
async function generateIntro() {
  // 群聊界面不展示开场推荐，不为它调用模型。
  if (!active || bot.members) return;
  // 本地配对连接不能生成开场白；同账号接力（含线上 Web 接力）等同电脑本机。连接类型未读到时按配对连接处理。
  if (isRemoteConnection && mobileConnection.value.kind !== "relay") return;
  const model = modelId.value;
  if (!model || introState.value.loading) return;
  introState.value = { loading: true };
  const controller = new AbortController();
  const timeoutSignal = AbortSignal.timeout(introTimeoutMs);
  const signal = AbortSignal.any([controller.signal, timeoutSignal]);
  introController = controller;
  try {
    await runIntroSerial(signal, async () => {
      const response = await fetch("/api/bot/intro", {
        method: "POST",
        headers: { "Accept-Language": locale.value, "Content-Type": "application/json", "x-coda-workspace": "1" },
        body: JSON.stringify({ file: bot.file, modelId: model }),
        signal,
      });
      let text = "";
      for await (const event of readAgentEvents<IntroEvent>(response, signal)) {
        if (introController !== controller) return;
        if (event.type === "text") {
          text += event.delta;
          introState.value = { loading: true, ...parseBotIntro(text) };
        } else if (event.type === "intro") {
          introDirty.value = false;
          introState.value = { greeting: event.greeting, suggestions: event.suggestions };
        }
      }
    });
    if (introController !== controller) return;
    if (introState.value.loading) throw new Error("没有收到开场推荐，请重试");
    introController = undefined;
    await loadBots();
  } catch (err) {
    if (introController !== controller) return;
    introController = undefined;
    if (controller.signal.aborted) {
      introState.value = {};
      return;
    }
    introState.value = {
      error: timeoutSignal.aborted ? "准备开场推荐超时，请重试" : errorMessage(err, "没能准备开场推荐"),
    };
  }
}
onBeforeUnmount(cancelIntro);

const hasConversationMessages = computed(() =>
  Boolean(session.value?.messages.length || view.value?.hasMessages() || bot.preview || isBotRunning(bot)),
);

// 切走会话或主人已直接发出首条消息时，立即中止排队中或生成中的开场白请求，释放连接与队列。
watch(() => !active || hasConversationMessages.value, shouldCancel => {
  if (shouldCancel) {
    if (hasConversationMessages.value) introDirty.value = false;
    cancelIntro();
  }
});

// 仅在当前可见激活时按需生成一次开场推荐；模型列表晚到或切回未完成卡片时自动接续。
watch(() => [active, session.value, modelId.value, introDirty.value, hasConversationMessages.value] as const, ([isActive, current, model, dirty, started]) => {
  if (
    isActive
    && current
    && !started
    && !bot.isDefault
    && !bot.preset
    && model
    && (dirty || !bot.intro)
    && !introState.value.loading
    && !introState.value.error
    && !introState.value.greeting
  ) {
    void generateIntro();
  }
}, { immediate: true });

// 换上服务端的最新会话：成功换上后才记为已看到读取前的版本，会话的模型等信息一并更新。
async function sync() {
  if (!session.value || refreshing || view.value?.isBusy()) return;
  const modified = bot.modified;
  refreshing = true;
  try {
    const latest = await readSession();
    session.value = latest;
    if (view.value?.refresh(latest)) seenModified = modified;
    if (latest.name && latest.name !== bot.name) void loadBots();
  } catch {
    // ACT: 后台读取失败不打扰用户，下一轮继续；打开失败才提示。
  } finally {
    refreshing = false;
  }
}

// 模型偏好不是回合结算。只同步开场推荐使用的模型，后续历史变化沿用列表轮询。
function onModelSaved(modelId: string) {
  if (session.value) session.value.modelId = modelId;
}

async function onSettled() {
  await sync();
  void loadBots().catch(() => {});
}

// 其他 bot 转达、群聊交接和例行任务在后台写入会话：列表轮询发现变化或正在后台回复时读取最新内容；本页一轮对话结束后也读取一次。
watch(() => [bot.modified, bot.running, active] as const, ([modified, running, isActive]) => {
  if (!session.value && error.value && isActive) {
    void load();
    return;
  }
  // 群聊的新内容走群事件流；会话只在打开时读一次，用来合并旧群历史，不随列表轮询整份重读。
  if (bot.members) return;
  if (modified !== seenModified || running) void sync();
});

// 回复在后台运行（本页连接断开后续上，或由其他页面发起）时，打开的对话每 2 秒读取一次会话，进度接近实时；页面在后台时跳过。
const recoveryReads = ref(0);
let runningPoll: ReturnType<typeof setInterval> | undefined;
watch(() => active && !bot.members && (session.value?.running === true || recoveryReads.value > 0), polling => {
  clearInterval(runningPoll);
  runningPoll = polling ? setInterval(() => {
    if (document.hidden || refreshing || view.value?.isBusy()) return;
    if (recoveryReads.value > 0) recoveryReads.value--;
    void sync();
  }, 2000) : undefined;
}, { immediate: true });
onBeforeUnmount(() => clearInterval(runningPoll));

// 还没聊过时改了名、更换了角色人设或增补了群聊成员，开场推荐跟着最新设定重新准备；默认 Coda 与预设 Coda 的开场推荐是固定的，不重新生成。
// 必须用多源数组逐项比较：getter 返回新数组时，每次 loadBots() 换掉 bot 对象都会触发，生成完又重新生成，开场会一直循环。
watch([() => bot.name, () => bot.persona, () => bot.members?.join(",") ?? ""], () => {
  if (!bot.isDefault && !bot.preset && session.value && !hasConversationMessages.value) {
    introDirty.value = true;
    cancelIntro();
    introState.value = {};
    if (active) void generateIntro();
  }
});

// 群聊里成员消息的头像：左键进入和它的单聊，右键弹出菜单：@它让下一条消息只交给它，或查看它的详情。其他位置的右键保持系统菜单。
function clickedMember(event: MouseEvent) {
  if (!bot.members || !(event.target instanceof Element)) return undefined;
  const file = event.target.closest<HTMLElement>("[data-member-file]")?.dataset.memberFile;
  return file ? findBot(file) : undefined;
}

function openMember(event: MouseEvent) {
  const member = clickedMember(event);
  if (member) emit("open", member.file);
}

function clickedFile(event: MouseEvent): ResolvedDialogFile | undefined {
  if (!(event.target instanceof Element)) return undefined;
  const fromDataset = readFileDataset(event.target);
  if (fromDataset) return fromDataset;
  const inlineCode = event.target.closest("code");
  if (!inlineCode || inlineCode.closest("pre")) return undefined;
  const codeText = inlineCode.textContent?.trim() ?? "";
  if (!codeText || codeText.length > 512 || /\s/.test(codeText)) return undefined;
  const matchedKnown = knownFiles.value.find(item =>
    item.resolved && (
      item.resolved.absolutePath === codeText
      || item.displayPath === codeText
      || item.path === codeText
      || item.name === codeText
    ),
  );
  if (matchedKnown?.resolved) return matchedKnown.resolved;
  if (codeText.startsWith("/") || codeText.startsWith("~/") || /^[A-Za-z]:[\\/]/.test(codeText)) {
    const speakerFile = event.target.closest<HTMLElement>("[data-speaker-file]")?.dataset.speakerFile;
    const speakerBot = speakerFile ? findBot(speakerFile) : undefined;
    return resolveDialogFile(codeText, {
      directory: scope.directory(),
      workspace: speakerBot ? speakerBot.workspace : bot.workspace,
      storeId: speakerBot ? speakerBot.storeId : bot.storeId,
    });
  }
  return undefined;
}

async function onChatContextMenu(event: MouseEvent) {
  const member = clickedMember(event);
  if (member) {
    event.preventDefault();
    fileMenu.value?.handleClose();
    memberMenu.value?.handleClose();
    menuMember.value = member;
    haptic("long");
    // 键盘触发（坐标为 0）时对齐头像。
    const anchor = event.clientX || event.clientY ? new DOMRect(event.clientX, event.clientY, 0, 0) : (event.target as Element).getBoundingClientRect();
    memberAnchor.value = { getBoundingClientRect: () => anchor };
    await nextTick();
    memberMenu.value?.handleOpen();
    return;
  }
  const fileTarget = clickedFile(event);
  if (!fileTarget) return;
  event.preventDefault();
  memberMenu.value?.handleClose();
  fileMenu.value?.handleClose();
  menuFile.value = fileTarget;
  haptic("long");
  const anchor = event.clientX || event.clientY ? new DOMRect(event.clientX, event.clientY, 0, 0) : (event.target as Element).getBoundingClientRect();
  fileAnchor.value = { getBoundingClientRect: () => anchor };
  await nextTick();
  fileMenu.value?.handleOpen();
}

function runMemberCommand(command: unknown) {
  const member = menuMember.value;
  if (!member) return;
  if (command === "mention") groupView.value?.insertMention(member);
  else if (command === "detail") emit("detail", member.file);
}

async function runFileCommand(command: unknown) {
  const target = menuFile.value;
  if (!target) return;
  try {
    if (command === "copyName") await copyDialogFileName(target);
    else if (command === "copyPath") await copyDialogFilePath(target);
    else if (command === "revealFile") await revealDialogFile(target);
  } catch (err) {
    toast.error(errorMessage(err, "文件操作失败"));
  }
}

const overlayRunning = ref(false);
const togglingOverlay = ref(false);

async function syncFishPetStatus() {
  if (bot.preset !== "fish" || isMobile) return;
  try {
    const status = await botRequest<{ running?: boolean }>("post", "/api/tools/action", {
      name: "fishPet",
      action: "status",
      input: {},
    });
    overlayRunning.value = Boolean(status?.running);
  } catch {
    overlayRunning.value = false;
  }
}

async function toggleFishPetOverlay() {
  if (togglingOverlay.value) return;
  togglingOverlay.value = true;
  try {
    const next = await botRequest<{ running?: boolean }>("post", "/api/tools/action", {
      name: "fishPet",
      action: "toggle",
      input: {},
    });
    overlayRunning.value = Boolean(next?.running);
  } catch (err) {
    toast.error(errorMessage(err, "切换大肥鱼桌宠失败"));
  } finally {
    togglingOverlay.value = false;
  }
}

watch(() => active, isActive => {
  if (isActive && bot.preset === "fish") void syncFishPetStatus();
}, { immediate: true });

// 仅无后台运行、无待回答卡片、无待重生成开场且输入框无未发送草稿/附件/编辑态/失败气泡时才允许由外层按最近使用回收实例。
function canEvict(): boolean {
  if (bot.members) return !active && (groupView.value?.canEvict() ?? true);
  if (active || introDirty.value || isBotRunning(bot) || view.value?.hasPendingState() || session.value?.running) return false;
  if (session.value?.messages.some(msg => msg.parts?.some(part =>
    part.type === "tool" && part.tool.status === "running" && Boolean(part.tool.question && !part.tool.question.answered)
  ))) {
    return false;
  }
  const el = root.value;
  if (!el) return false;
  const draftText = el.querySelector<HTMLElement>('.senderEditor [role="textbox"]')?.textContent?.replace(/[\ufeff\u200b]/g, "").trim();
  if (draftText) return false;
  if (el.querySelector('.draftAttachments, [data-agent-mention], .editingBanner, .messageInput.voiceActive, .messageInput[aria-busy="true"]')) {
    return false;
  }
  return true;
}

const queuedStarterPrompt = ref<string>();
const queuedDraftPrompt = ref<string>();

function queueStarterPrompt(prompt: string) {
  const clean = prompt.trim();
  if (clean) queuedStarterPrompt.value = clean;
}

function queueDraftPrompt(prompt: string) {
  const clean = prompt.trim();
  if (clean) queuedDraftPrompt.value = clean;
}

watch(() => [active, session.value, view.value, modelId.value, queuedStarterPrompt.value] as const, async ([isActive, currentSession, conversationView, _model, prompt]) => {
  if (!isActive || !currentSession || !conversationView || !prompt) return;
  await nextTick();
  if (!active || queuedStarterPrompt.value !== prompt) return;
  queuedStarterPrompt.value = undefined;
  await conversationView.sendPrompt(prompt);
}, { immediate: true });

watch(() => [active, session.value, view.value, queuedDraftPrompt.value] as const, async ([isActive, currentSession, conversationView, prompt]) => {
  if (!isActive || !currentSession || !conversationView || !prompt) return;
  await nextTick();
  if (!active || queuedDraftPrompt.value !== prompt) return;
  queuedDraftPrompt.value = undefined;
  const applied = await conversationView.fillPrompt(prompt, { append: true });
  if (!applied) {
    toast.warning("当前输入框暂时锁定，未能填入资讯草稿，请完成当前操作后再试");
  }
}, { immediate: true });

async function appendDocumentDraft(prompt: string) {
  if (!active || !session.value || !view.value || bot.members) return false;
  return view.value.fillPrompt(prompt, { append: true });
}

defineExpose({ canEvict, queueStarterPrompt, queueDraftPrompt, appendDocumentDraft, openFind });
</script>

<style scoped lang="scss">
.botChat {
  // 对话定位条顶端让开右上角的用量胶囊（top 为 insetTop + 16、高 40）。
  --chatLocatorTop: calc(var(--windowInsetTop, 0px) + var(--uiSpace16) + 40px + var(--uiSpace12));
  display: flex;
  flex-direction: column;
  box-sizing: border-box;
  width: 100%;
  height: 100%;
  min-height: 0;
  // 顶部没有标题，只避开 macOS 的窗口拖动带；右侧竖向详情展开时平滑留出空间避免重叠。
  padding-top: var(--windowInsetTop);
  padding-inline-end: var(--chatRightReserve, 0px);
  transition: padding-inline-end var(--uiDurationSlow) var(--uiEaseOutExpo);

  // 窄布局：不分屏时看视口，分屏时看分区宽度（codaPane 容器查询）。
  @media (max-width: 960px) {
    :where(:root:not(.moduleSplit)) & { padding-left: max(var(--uiSpace16), var(--modeSwitchRailOffset, 0px)); }
  }

  @container codaPane (max-width: 960px) {
    padding-left: max(var(--uiSpace16), var(--modeSwitchRailOffset, 0px));
  }

  .chatBody {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-self: center;
    width: min(100%, 820px);
    min-height: 0;
    font-size: var(--uiFontBody);

    // 会话右侧不显示滚动条（仍可滚轮、触控和键盘滚动），也不预留滚动条的位置。
    :deep(.messageList) {
      scrollbar-width: none;
      scrollbar-gutter: auto;

      &::-webkit-scrollbar { display: none; }

      @media (max-width: 1080px) {
        :where(:root:not(.moduleSplit)) & { padding-top: calc(var(--uiSpace16) + 40px + var(--uiSpace8)); }
      }

      @container codaPane (max-width: 1080px) {
        padding-top: calc(var(--uiSpace16) + 40px + var(--uiSpace8));
      }
    }

    // bot 的回复正文是气泡（分段时每段独立弹出一个气泡）；工具状态行、任务卡和群成员消息保持各自样式。
    :deep(.chatEntry.assistant > .chatDetail > .messageContent > .messageMarkdown) {
      align-self: flex-start;
      box-sizing: border-box;
      max-width: 85%;
      padding: 10px 14px;
      border-radius: var(--uiRadiusMd);
      background: var(--uiChatBubbleAssistant, var(--uiFillSubtle));
      box-shadow: none;

      & + .messageMarkdown {
        margin-top: var(--uiSpace2);
      }
    }

    :deep(.messageContent .messageMarkdown),
    :deep(.messageContent .messageText) {
      font-size: var(--uiFontBody);
      line-height: var(--uiLineBody);
    }
  }

  .chatNotice {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace12);
    color: var(--uiTextSecondary);

    p { margin: 0; }
  }

  .fishPetShortcut {
    position: fixed;
    right: max(var(--uiSpace16), env(safe-area-inset-right));
    bottom: max(var(--uiSpace16), env(safe-area-inset-bottom));
    z-index: 2;

    &.on {
      color: var(--uiTextPrimary);
      background: var(--uiFillStrong);
    }

    .activeDot {
      position: absolute;
      top: 3px;
      inset-inline-end: 3px;
      width: 8px;
      height: 8px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiSuccessIcon);
    }
  }
}

</style>
