<template>
  <section ref="studioRoot" class="mobileStudio" aria-label="创作">
    <header class="mobileHeader">
      <button class="mobileIconButton" type="button" aria-label="返回会话列表" :disabled="leaving" :aria-busy="leaving" @click="requestLeave"><icon-chevron-left :size="26" /></button>
      <button class="sessionTitle" type="button" aria-haspopup="dialog" :disabled="!sessions" :aria-label="`当前创作会话：${activeSession?.name ?? '创作'}，点击切换或管理会话`" @click="sessionsVisible = true">
        <strong>{{ activeSession?.name ?? "创作" }}</strong><icon-chevron-down :size="18" aria-hidden="true" />
      </button>
      <button class="mobileIconButton" type="button" aria-label="新建创作会话" :disabled="!sessions || sessionLocked" :aria-busy="sessionSaving" @click="createSession"><icon-plus :size="26" /></button>
    </header>
    <div ref="timeline" class="studioScroll" :aria-busy="loading" @scroll.passive="onTimelineScroll">
      <p v-if="error || storageError || sessionError || modelError || localStateError" class="mobileError" role="alert">{{ error || storageError || sessionError || modelError || localStateError }}<actionButton size="medium" compactTouch :disabled="loading || sending || !!querying || sessionSaving" @click="reloadAll">重新查询</actionButton></p>
      <!-- 打开或切换会话时一次铺好，不逐条播放到达动画；之后新提交的任务才有到达动画。 -->
      <transition-group tag="ol" :name="arrive ? 'studioArrive' : 'studioStill'" class="studioTimeline" aria-live="polite">
        <li v-for="item in visibleItems" :key="item.requestId" class="studioEntry" :data-state="item.state">
          <p class="studioPrompt">{{ item.prompt }}</p>
          <div class="studioResult">
            <p v-if="!item.assets.length" class="studioStatus" :role="item.state === 'failed' || item.state === 'unknown' ? 'alert' : 'status'">{{ item.message || stateText[item.state] }}</p>
            <div v-if="item.state === 'unknown'" class="studioActions" role="group" aria-label="处理原任务">
              <actionButton variant="secondary" size="medium" :loading="querying === item.requestId" :disabled="loading || sending || !!querying" @click="queryTask(item)">查询原任务</actionButton>
              <actionButton v-if="item.music" variant="secondary" size="medium" :disabled="loading || sending || !!querying" @click="queryTask(item, true)">恢复原任务</actionButton>
            </div>
            <figure v-for="asset in item.assets" :key="asset.path" class="studioAsset">
              <workspaceMedia :path="asset.path" :directory="directory" />
              <actionButton compactTouch :loading="saving === asset.path" @click="save(asset)">保存到手机</actionButton>
            </figure>
          </div>
        </li>
      </transition-group>
    </div>
    <form class="studioComposer" @submit.prevent="send">
      <p v-if="!loading && !sending && unresolved" class="studioNotice" role="status">原任务待确认，相同内容请先查询或恢复；其他内容可继续生成。</p>
      <div class="composerRow">
        <div class="modeRow" role="group" aria-label="生成类型">
          <button v-for="option in modeOptions" :key="option.value" type="button" class="modeChip" :class="{ on: mode === option.value }" :aria-pressed="mode === option.value" :disabled="sending" @click="selectMode(option.value)">
            <component :is="option.icon" :size="16" aria-hidden="true" />{{ option.label }}
          </button>
        </div>
        <selectBox ref="modelSelect" v-model="modelId" class="modelSelect" popperClass="mobileStudioModelPopper" placeholder="选择模型" aria-label="模型" placement="top-end" :fallbackPlacements="['top-end', 'bottom-end']" :disabled="sending || !modelChoices.length" noDataText="暂无可用模型" @change="onModelChange" @visibleChange="onSelectVisibleChange">
          <selectOption v-for="model in modelChoices" :key="model.modelId" :label="model.label" :value="model.modelId" />
        </selectBox>
      </div>
      <div class="inputBar">
        <textarea ref="input" v-model="prompt" class="promptInput" rows="1" maxlength="8000" :placeholder="placeholders[mode]" aria-label="描述" :disabled="sending || leaving || sessionSaving || !draftReady" @input="onPromptInput" />
        <actionButton class="sendButton" variant="brand" size="medium" iconOnly nativeType="submit" :loading="sending" :disabled="!ready || loading || !!querying || !!storageError || !prompt.trim() || !modelId" aria-label="开始生成" title="开始生成">
          <icon-arrow-up :size="18" aria-hidden="true" />
        </actionButton>
      </div>
    </form>

    <modalDialog
      v-model="noticeVisible"
      class="studioNoticeDialog"
      width="420px"
      alignCenter
      :beforeClose="onNoticeBeforeClose">
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="brand"><icon-sparkles aria-hidden="true" /></span>
        <span :id="titleId" :class="titleClass">创作记录保存说明</span>
      </template>
      <div class="studioNoticeDialogBody">
        <p>本机创作的会话记录、未发送草稿与生成的图片、视频、音乐均保存在应用本地存储中，关闭页面或覆盖更新应用不会清空。</p>
        <p>卸载应用或清除应用存储数据会删除本地创作内容，重要作品请点击「保存到手机」导出备份。连接电脑创作时，生成记录与素材保存在所连接电脑的工作区，未发送草稿保存在手机本机。</p>
      </div>
      <template #footer>
        <actionButton variant="ink" size="medium" :loading="confirmingNotice" @click="confirmNotice">我知道了</actionButton>
      </template>
    </modalDialog>

    <modalDialog v-model="sessionsVisible" class="studioSessionsDialog" width="420px">
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge"><icon-stack2 aria-hidden="true" /></span>
        <span :id="titleId" :class="titleClass">创作会话</span>
      </template>
      <ul class="sessionList" aria-label="全部创作会话">
        <li v-for="session in sortedSessions" :key="session.id" class="sessionItem">
          <button type="button" class="sessionPick" :aria-current="session.id === sessions?.activeId" :disabled="sessionLocked" @click="selectSession(session.id)">
            <span class="sessionText"><strong>{{ session.name }}</strong><small>{{ session.entries.length }} 条 · {{ timeLabel(session.updatedAt) }}</small></span>
            <icon-check v-if="session.id === sessions?.activeId" :size="20" aria-hidden="true" />
          </button>
          <button type="button" class="sessionAction" :aria-label="`重命名「${session.name}」`" :disabled="sessionLocked" @click="renameSession(session)"><icon-pencil :size="20" /></button>
          <button type="button" class="sessionAction isDanger" :aria-label="`删除「${session.name}」`" :disabled="sessionLocked" @click="removeSession(session)"><icon-trash :size="20" /></button>
        </li>
      </ul>
      <template #footer>
        <actionButton variant="ink" size="medium" :disabled="sessionLocked" :loading="sessionSaving" @click="createSession">新建会话</actionButton>
      </template>
    </modalDialog>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import axios from "axios";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { toast } from "@/components/ui/toast";
import { IconArrowUp, IconCheck, IconChevronDown, IconChevronLeft, IconMovie, IconMusic, IconPencil, IconPhoto, IconPlus, IconSparkles, IconStack2, IconTrash } from "@tabler/icons-vue";
import { musicInputSchema, resolveMusicVersionTier } from "@coda/music";
import { imageGenerationSchema, videoGenerationSchema } from "@coda/media/validation";
import workspaceMedia from "@/components/workspaceMedia.vue";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import type { TextSnapshot } from "@/lib/workspaceFiles";
import saveFile from "@/lib/saveFile";
import { mobileConnection, refreshMobileConnection } from "@/lib/mobile";
import {
  isTerminal, newSession, nextSessionName, updateStudioSessions,
  type GeneratedMedia, type StudioEntry, type StudioSessions, type StudioState as State,
} from "./studioSessions";
import {
  flushStudioLocalKeepalive,
  nextStudioRev,
  queueStudioLocalPatch,
  readStudioLocalState,
  syncStudioLocalState,
  type StudioMode as Mode,
  type StudioLocalPatch,
} from "./studioLocalState";

// 手机「创作」：在 Coda 工作区（~/.coda，directory 为其绝对路径）提交图片、视频、音乐异步任务，结果写入 assets/generated/。
// 任务在实际执行的设备上运行：手机本机由前台服务保活，连接电脑时在电脑上运行；提交后离开本页或切到后台都不影响生成。
// 生成记录按创作会话分组（studioSessions.ts）；每次生成都是独立请求，不继承上下文，本地保存未发送草稿及上次选择的类型与模型。
const { directory, focusTask } = defineProps<{ directory: string; focusTask?: string }>();
const emit = defineEmits<{ back: [] }>();

type TaskResult = { code: number; data: unknown; message: string };
type MediaModel = { modelId: string; label: string; type: "image" | "video" | "audio"; music?: { operations: string[]; simpleMode?: boolean; customOnly?: boolean; sources?: { max?: number } } };
type TaskRecord = { requestId: string; state: State; kind?: "music"; mediaType: string; prompt?: string; result?: TaskResult; createdAt: number };
type Item = StudioEntry;
type MusicInput = { op: "generate"; modelId: string; mode: "simple"; prompt: string }
  | { op: "generate"; modelId: string; mode: "custom"; title: string; style: string; instrumental: true };
type Submission = { requestId: string; state: "submitting" | "queued" | "running" | "unknown"; mode: Mode; modelId: string; prompt: string; input?: MusicInput; createdAt: number };
type Context = { revision: number; directory: string; backend: string; projectId: string };
type Journal = { records: Submission[]; snapshot?: TextSnapshot };
type TaskStatus = { taskId: string; state?: State | "recovering"; result?: TaskResult };

const stateText: Record<State, string> = { submitting: "提交中…", queued: "排队中…", running: "生成中…", succeeded: "已完成", failed: "生成失败", cancelled: "已取消", unknown: "结果待确认，请勿重复提交" };
const modeOptions: { label: string; value: Mode; icon: typeof IconPhoto }[] = [
  { label: "图片", value: "image", icon: IconPhoto }, { label: "视频", value: "video", icon: IconMovie }, { label: "音乐", value: "music", icon: IconMusic },
];
const placeholders: Record<Mode, string> = { image: "描述要生成的图片", video: "描述要生成的视频", music: "描述想要的歌曲主题、风格或情绪" };
const headers = { "x-coda-desktop": "1", "x-coda-workspace": "1" };
const journalPath = "shared/mobileStudioRequests.json";
const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
// ACT: 首次建立会话时最多迁入 5000 条历史任务；更多时需改为分批导入。
const maxHistory = 5000;

const items = ref<Item[]>([]);
const sessions = shallowRef<StudioSessions>();
const sessionsVisible = ref(false);
const sessionSaving = ref(false);
const sessionError = ref("");
const arrive = ref(false);
const models = ref<MediaModel[]>([]);
const mode = ref<Mode>("image");
const modelId = ref("");
const prompt = ref("");
const loading = ref(false);
const sending = ref(false);
const saving = ref("");
const error = ref("");
const storageError = ref("");
const modelError = ref("");
const localStateError = ref("");
const ready = ref(false);
const querying = ref("");
const leaving = ref(false);
const noticeVisible = ref(false);
const confirmingNotice = ref(false);
const localStateReady = ref(false);
const boundDraftKeyRef = ref("");
const savedModels = ref<Partial<Record<Mode, string>>>({});
const studioRoot = ref<HTMLElement>();
const modelSelect = ref<InstanceType<typeof selectBox>>();
const timeline = ref<HTMLElement>();
const input = ref<HTMLTextAreaElement>();
const activeSession = computed(() => sessions.value?.sessions.find(session => session.id === sessions.value!.activeId));
const sortedSessions = computed(() => [...(sessions.value?.sessions ?? [])].sort((left, right) => right.updatedAt - left.updatedAt));
// 会话记录不可用时按原样显示全部记录，生成照常可用。
const visibleItems = computed(() => {
  const session = activeSession.value;
  if (!session) return items.value;
  const ids = new Set(session.entries.map(entry => entry.requestId));
  return items.value.filter(item => ids.has(item.requestId));
});
const sessionLocked = computed(() => loading.value || sending.value || sessionSaving.value);
const unresolved = computed(() => visibleItems.value.some(item => item.state === "unknown" || item.state === "submitting"));
// 接力的传输地址会在 LAN/Relay 间变化，身份只用设备 ID；直连还绑定配对证书核对码。
const backend = computed(() => {
  const connection = mobileConnection.value;
  if (connection.mode === "local") return "local";
  if (connection.kind === "relay") return connection.deviceId ? JSON.stringify(["relay", connection.deviceId]) : "";
  return connection.url ? JSON.stringify(["direct", connection.url, connection.pairedConnection?.shortFingerprint ?? ""]) : "";
});
let revision = 0;
let context: Context | undefined;
let stopped = false;
// 完成通知带来的任务 ID 只在首次加载时用来切换会话，之后重新查询不再覆盖主人的选择。
let focusPending = true;
let pollTimer: ReturnType<typeof setTimeout> | undefined;
let draftTimer: ReturnType<typeof setTimeout> | undefined;
let popperFrame = 0;
let stopPopperTrack: (() => void) | undefined;
let modeManuallyChanged = false;
let modelManuallyPicked = false;
let localModeRev = 0;
const localModelRevs: Partial<Record<Mode, number>> = {};
let boundDraftKey = "";
let dirtyDraftKey = "";
let activeDraftSavePromise: Promise<unknown> | undefined;
const localDrafts = new Map<string, string>();
const localDraftRevs = new Map<string, number>();
const draftReady = computed(() => localStateReady.value && Boolean(boundDraftKeyRef.value));

function computeDraftKey(scope: Context | undefined, sessionId: string | undefined): string {
  if (!scope || !scope.backend || !scope.projectId || !sessionId) return "";
  return JSON.stringify([scope.backend, scope.projectId, sessionId]);
}

function takeDirtyDraftPatch(): StudioLocalPatch | undefined {
  clearTimeout(draftTimer);
  draftTimer = undefined;
  if (!dirtyDraftKey) return undefined;
  const key = dirtyDraftKey;
  dirtyDraftKey = "";
  const value = localDrafts.get(key) ?? "";
  const rev = localDraftRevs.get(key) ?? nextStudioRev();
  localDraftRevs.set(key, rev);
  return { drafts: { [key]: { value: value || null, rev } } };
}

function enqueuePendingDraft(keepalive = false): Promise<unknown> | undefined {
  const patch = takeDirtyDraftPatch();
  if (!patch) return activeDraftSavePromise;
  const savingTask = queueStudioLocalPatch(patch, keepalive)
    .then(result => {
      if (!stopped) localStateError.value = "";
      return result;
    })
    .catch(cause => {
      if (!stopped) localStateError.value = failure(cause, "创作草稿保存失败");
      throw cause;
    })
    .finally(() => {
      if (activeDraftSavePromise === savingTask) activeDraftSavePromise = undefined;
    });
  activeDraftSavePromise = savingTask;
  return savingTask;
}

function flushDraftKeepalive() {
  flushStudioLocalKeepalive(takeDirtyDraftPatch());
}

function scheduleDraftSave(key: string, text: string) {
  if (!key) return;
  const rev = nextStudioRev();
  localDraftRevs.set(key, rev);
  if (text) localDrafts.set(key, text);
  else localDrafts.delete(key);
  dirtyDraftKey = key;
  localStateError.value = "";
  clearTimeout(draftTimer);
  draftTimer = setTimeout(() => {
    void enqueuePendingDraft(false)?.catch(() => {});
  }, 300);
}

function bindActiveDraft() {
  if (!localStateReady.value) return;
  const nextKey = computeDraftKey(context, sessions.value?.activeId);
  if (!nextKey) {
    boundDraftKey = "";
    boundDraftKeyRef.value = "";
    return;
  }
  if (!nextKey || nextKey === boundDraftKey) return;
  if (boundDraftKey && dirtyDraftKey === boundDraftKey) {
    void enqueuePendingDraft(false)?.catch(() => {});
  }
  boundDraftKey = nextKey;
  boundDraftKeyRef.value = nextKey;
  prompt.value = localDrafts.get(nextKey) ?? "";
  void nextTick(() => {
    if (!stopped) fitInput();
  });
}

async function loadLocalStudioState() {
  try {
    const state = await readStudioLocalState();
    if (stopped) return;
    localStateError.value = "";
    const nextSavedModels: Partial<Record<Mode, string>> = { ...savedModels.value };
    for (const itemMode of ["image", "video", "music"] as const) {
      const serverModelRev = state.modelRevs[itemMode] ?? 0;
      if (serverModelRev >= (localModelRevs[itemMode] ?? 0)) {
        localModelRevs[itemMode] = serverModelRev;
        if (state.models[itemMode]) nextSavedModels[itemMode] = state.models[itemMode];
        else delete nextSavedModels[itemMode];
      }
    }
    savedModels.value = nextSavedModels;
    // 仅在服务端修订号不旧于本页当前编辑版本时更新，防止重读请求晚到时覆盖读取期间的新输入。
    const allDraftKeys = new Set([...Object.keys(state.drafts), ...Object.keys(state.draftRevs)]);
    for (const key of allDraftKeys) {
      const serverRev = state.draftRevs[key] ?? 0;
      const localRev = localDraftRevs.get(key) ?? -1;
      if (serverRev >= localRev) {
        localDraftRevs.set(key, serverRev);
        const val = state.drafts[key];
        if (val) localDrafts.set(key, val);
        else localDrafts.delete(key);
        if (key === boundDraftKey && dirtyDraftKey !== key) {
          prompt.value = val ?? "";
          void nextTick(() => { if (!stopped) fitInput(); });
        }
      }
    }
    if (!modeManuallyChanged && state.mode && state.modeRev >= localModeRev) {
      localModeRev = state.modeRev;
      mode.value = state.mode;
    }
    syncModelChoice();
    localStateReady.value = true;
    if (!state.noticeAccepted) {
      noticeVisible.value = true;
    }
    bindActiveDraft();
  } catch (cause) {
    if (!stopped) {
      localStateError.value = failure(cause, "无法读取创作页本地状态");
    }
  }
}

async function confirmNotice(): Promise<boolean> {
  if (confirmingNotice.value) return false;
  confirmingNotice.value = true;
  try {
    await queueStudioLocalPatch({ noticeAccepted: true });
    localStateError.value = "";
    noticeVisible.value = false;
    return true;
  } catch (cause) {
    toast.error(failure(cause, "保存确认状态失败，请重试"));
    return false;
  } finally {
    confirmingNotice.value = false;
  }
}

function onNoticeBeforeClose(done: () => void) {
  void confirmNotice().then(ok => {
    if (ok) done();
  });
}

function selectMode(nextMode: Mode) {
  if (mode.value === nextMode) return;
  modeManuallyChanged = true;
  modelManuallyPicked = false;
  mode.value = nextMode;
  syncModelChoice();
  const rev = nextStudioRev();
  localModeRev = rev;
  const currentModel = modelId.value;
  if (currentModel) localModelRevs[nextMode] = rev;
  void queueStudioLocalPatch({
    mode: { value: nextMode, rev },
    ...(currentModel ? { models: { [nextMode]: { value: currentModel, rev } } } : {}),
  }).catch(cause => {
    if (!stopped) localStateError.value = failure(cause, "保存创作偏好失败");
  });
}

function onModelChange(value: unknown) {
  if (typeof value !== "string" || !value) return;
  modelManuallyPicked = true;
  const rev = nextStudioRev();
  localModeRev = rev;
  localModelRevs[mode.value] = rev;
  savedModels.value = { ...savedModels.value, [mode.value]: value };
  void queueStudioLocalPatch({
    mode: { value: mode.value, rev },
    models: { [mode.value]: { value, rev } },
  }).catch(cause => {
    if (!stopped) localStateError.value = failure(cause, "保存模型选择失败");
  });
}

function onPromptInput() {
  fitInput();
  if (boundDraftKey) {
    scheduleDraftSave(boundDraftKey, prompt.value);
  }
}

async function requestLeave(): Promise<boolean> {
  if (leaving.value) return false;
  leaving.value = true;
  try {
    await syncStudioLocalState(takeDirtyDraftPatch());
    localStateError.value = "";
    emit("back");
    return true;
  } catch (cause) {
    localStateError.value = failure(cause, "创作草稿保存失败");
    toast.error(failure(cause, "创作草稿尚未保存成功，请重试"));
    return false;
  } finally {
    leaving.value = false;
  }
}

function reloadAll() {
  if (!localStateReady.value || localStateError.value) {
    void loadLocalStudioState();
  }
  void load();
}

function handlePageVisibility() {
  if (document.hidden) flushDraftKeepalive();
}
function handlePageHide() {
  flushDraftKeepalive();
}

defineExpose({ requestLeave });

function syncSelectPopper() {
  if (popperFrame) return;
  popperFrame = requestAnimationFrame(() => {
    popperFrame = 0;
    modelSelect.value?.updatePosition();
  });
}

function onSelectVisibleChange(visible: boolean) {
  stopPopperTrack?.();
  stopPopperTrack = undefined;
  if (!visible) return;
  const observer = studioRoot.value ? new ResizeObserver(syncSelectPopper) : undefined;
  if (studioRoot.value) observer?.observe(studioRoot.value);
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
    observer?.disconnect();
    window.removeEventListener("coda:viewport-resize", syncSelectPopper);
    window.removeEventListener("resize", syncSelectPopper);
    document.removeEventListener("scroll", syncSelectPopper, true);
    window.visualViewport?.removeEventListener("resize", syncSelectPopper);
    window.visualViewport?.removeEventListener("scroll", syncSelectPopper);
  };
}
const current = (scope: Context) => !stopped && scope.revision === revision && scope.directory === directory && scope.backend === backend.value;
const terminal = (state: State): state is "succeeded" | "failed" | "cancelled" => state === "succeeded" || state === "failed" || state === "cancelled";

async function botState() {
  const { data } = await axios.get<{ code: number; data: { directory?: unknown; projectId?: unknown } }>("/api/bot/state", { headers, timeout: 15000 });
  if (data.code !== 200 || typeof data.data?.directory !== "string" || typeof data.data.projectId !== "string" || !uuid.test(data.data.projectId)) {
    throw new Error("无法确认 Coda 工作区身份，请重新查询");
  }
  return { directory: data.data.directory, projectId: data.data.projectId };
}
async function verifyWorkspace(scope: Context) {
  if (!current(scope)) return false;
  const state = await botState();
  if (!current(scope)) return false;
  if (state.directory === scope.directory && state.projectId === scope.projectId) return true;
  void enqueuePendingDraft(false)?.catch(() => {});
  boundDraftKey = "";
  boundDraftKeyRef.value = "";
  context = undefined;
  revision++;
  clearTimeout(pollTimer);
  loading.value = false;
  sending.value = false;
  querying.value = "";
  saving.value = "";
  ready.value = false;
  items.value = [];
  models.value = [];
  sessions.value = undefined;
  sessionSaving.value = false;
  error.value = "工作区身份已变化，请重新查询后操作";
  throw new Error(error.value);
}

function object(value: unknown) {
  return value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : undefined;
}
function hasKeys(value: Record<string, unknown>, keys: string[]) {
  return Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key));
}
function invalidJournal(): never {
  throw new Error("原任务日志格式或工作区身份无效，已保留原文件，勿重复提交");
}
function parseSubmission(value: unknown): Submission {
  const record = object(value);
  if (!record) return invalidJournal();
  const { requestId, state, mode, modelId, prompt, createdAt } = record;
  if (typeof requestId !== "string" || !uuid.test(requestId)
    || !(state === "submitting" || state === "queued" || state === "running" || state === "unknown")
    || !(mode === "image" || mode === "video" || mode === "music")
    || typeof modelId !== "string" || !modelId || modelId.length > 256
    || typeof prompt !== "string" || !prompt.trim() || prompt.length > 32000
    || typeof createdAt !== "number" || !Number.isSafeInteger(createdAt) || createdAt < 0
    || !hasKeys(record, ["requestId", "state", "mode", "modelId", "prompt", "createdAt", ...(mode === "music" ? ["input"] : [])])) return invalidJournal();
  let input: MusicInput | undefined;
  if (mode === "music") {
    const stored = object(record.input);
    if (!stored || !(stored.mode === "simple" || stored.mode === "custom")) return invalidJournal();
    input = stored.mode === "simple"
      ? { op: "generate", modelId, mode: "simple", prompt }
      : { op: "generate", modelId, mode: "custom", title: prompt.slice(0, 40), style: prompt.slice(0, 1000), instrumental: true };
    if (!hasKeys(stored, Object.keys(input)) || Object.entries(input).some(([key, value]) => stored[key] !== value)) return invalidJournal();
  }
  return { requestId, state, mode, modelId, prompt, createdAt, ...(input ? { input } : {}) };
}
// 日志留在实际执行的 Coda 后端，不受 Android 随机端口影响；只保存未终结任务，从不重发保存的输入。
async function submissions(scope: Context): Promise<Journal> {
  let snapshot: TextSnapshot;
  try { snapshot = await useWorkspaceFiles(scope.directory).readTextSnapshot(journalPath); }
  catch (cause) {
    if (axios.isAxiosError(cause) && cause.response?.status === 404) return { records: [] };
    throw cause;
  }
  const value = object(JSON.parse(snapshot.text));
  if (!value || !hasKeys(value, ["version", "projectId", "requests"]) || value.version !== 1 || value.projectId !== scope.projectId || !Array.isArray(value.requests)) return invalidJournal();
  const records = value.requests.map(parseSubmission);
  if (new Set(records.map(item => item.requestId)).size !== records.length) return invalidJournal();
  return { records, snapshot };
}
async function persist(scope: Context, update: (records: Submission[]) => Submission[]) {
  const { records, snapshot } = await submissions(scope);
  if (!current(scope)) return false;
  const next = update(records);
  if (JSON.stringify(next) === JSON.stringify(records)) return true;
  const text = `${JSON.stringify({ version: 1, projectId: scope.projectId, requests: next })}\n`;
  const files = useWorkspaceFiles(scope.directory);
  // 只新建用 exclusive；已有文件按读取时的修订号原子覆盖。冲突不重试、不覆盖他端新增请求。
  if (snapshot) await files.writeTextSnapshot(journalPath, text, snapshot);
  else await files.write(journalPath, text, true);
  return current(scope);
}

// 会话文件在本页内串行读写，避免轮询、提交与会话管理互相覆盖；他端同时修改时按修订号冲突报错。
let sessionWrites: Promise<unknown> = Promise.resolve();
function writeSessions(scope: Context, mutate: (data: StudioSessions | undefined) => StudioSessions | undefined | Promise<StudioSessions | undefined>) {
  const run = sessionWrites.then(() => updateStudioSessions(scope.directory, scope.projectId, mutate));
  sessionWrites = run.catch(() => {});
  return run;
}
function entryOf(item: Item): StudioEntry {
  return {
    requestId: item.requestId, music: item.music, prompt: item.prompt.slice(0, 32000), state: item.state, createdAt: item.createdAt,
    ...(item.message ? { message: item.message.slice(0, 2000) } : {}), assets: item.assets,
  };
}
const sameEntry = (left: StudioEntry, right: StudioEntry) => JSON.stringify(left) === JSON.stringify(right);
// 归属无法确认的记录进固定的默认会话（最早建立的那个），不随当前选择变化。
const defaultSession = (data: StudioSessions) => data.sessions.reduce((left, right) => right.createdAt < left.createdAt ? right : left);
// 新条目放进指定会话（已被删除时进默认会话）。
function addEntry(data: StudioSessions, sessionId: string | undefined, entry: StudioEntry): StudioSessions {
  const target = data.sessions.find(session => session.id === sessionId) ?? defaultSession(data);
  return { ...data, sessions: data.sessions.map(session => session.id !== target.id ? session
    : { ...session, updatedAt: Date.now(), entries: [...session.entries.filter(item => item.requestId !== entry.requestId), entry] }) };
}
function journalEntry(record: Submission): Item {
  return { requestId: record.requestId, music: record.mode === "music", prompt: record.prompt, state: "unknown", createdAt: record.createdAt, assets: [] };
}
// 把还不属于任何会话的记录归入默认会话：提交日志里的原请求（会话写入失败时留下的），以及上次同步之后任务表新出现的任务。
// 随会话删除的任务记在 removed 里跳过；同步水位越过它们之后从 removed 清掉，旧任务靠水位排除，不会被重新收回。
function attribute(data: StudioSessions, journal: Submission[], records: TaskRecord[]): StudioSessions {
  const assigned = new Set(data.sessions.flatMap(session => session.entries.map(entry => entry.requestId)));
  const removed = new Set(data.removed);
  const added: StudioEntry[] = [];
  for (const record of journal) {
    if (assigned.has(record.requestId) || removed.has(record.requestId)) continue;
    assigned.add(record.requestId);
    added.push(journalEntry(record));
  }
  for (const record of records) {
    if (assigned.has(record.requestId) || removed.has(record.requestId) || record.createdAt <= data.syncedAt) continue;
    assigned.add(record.requestId);
    added.push(entryOf(fromRecord(record)));
  }
  const syncedAt = records.reduce((latest, record) => Math.max(latest, record.createdAt), data.syncedAt);
  const seen = new Set(records.map(record => record.requestId));
  // 任务表里已见到、且提交日志里也没有了，才清掉删除标记；日志清理失败时标记留着，下次继续跳过并清理日志。
  const logged = new Set(journal.map(record => record.requestId));
  const kept = data.removed.filter(id => !seen.has(id) || logged.has(id));
  if (!added.length && syncedAt === data.syncedAt && kept.length === data.removed.length) return data;
  const target = defaultSession(data);
  return { ...data, syncedAt, removed: kept, sessions: data.sessions.map(session => session.id !== target.id || !added.length ? session
    : { ...session, updatedAt: Date.now(), entries: [...session.entries, ...added].sort((left, right) => left.createdAt - right.createdAt) }) };
}
async function listTasks(workspace: string, limit: number, offset: number) {
  const { data } = await axios.get<{ data: TaskRecord[] }>("/api/ai/media/tasks/list", { params: { directory: workspace, limit, offset }, headers, timeout: 15000 });
  return Array.isArray(data.data) ? data.data : [];
}
// 首次建立会话：分页读入全部历史任务，连同提交日志一起放进「创作 1」。
async function migrate(scope: Context, journal: Submission[]) {
  const records: TaskRecord[] = [];
  for (let offset = 0; offset < maxHistory; offset += 100) {
    const page = await listTasks(scope.directory, 100, offset);
    if (!current(scope)) throw new Error("执行设备或工作区已变化");
    records.push(...page);
    if (page.length < 100) break;
  }
  const session = newSession("创作 1");
  return attribute({ activeId: session.id, syncedAt: 0, removed: [], sessions: [session] }, journal, records);
}

// 先把状态快照写进会话，再更新提交日志：已结束的任务只有在快照存好后才从日志移除，
// 快照保存失败时日志保留原请求，下次打开仍按原 ID 查询（不重发）。随会话删除的任务结束后直接移除。
async function persistStates(scope: Context, updates: Item[]) {
  if (!updates.length || !current(scope)) return;
  const byId = new Map(updates.map(item => [item.requestId, item]));
  let saved = new Set<string>();
  const removed = new Set(sessions.value?.removed);
  if (sessions.value) {
    try {
      const next = await writeSessions(scope, data => {
        if (!data) return undefined;
        let changed = false;
        const result = { ...data, sessions: data.sessions.map(session => {
          let touched = false;
          const entries = session.entries.map(entry => {
            const item = byId.get(entry.requestId);
            if (!item) return entry;
            saved.add(entry.requestId);
            const snapshot = entryOf(item);
            if (sameEntry(entry, snapshot)) return entry;
            touched = true;
            return snapshot;
          });
          if (!touched) return session;
          changed = true;
          return { ...session, entries, updatedAt: Date.now() };
        }) };
        return changed ? result : data;
      });
      if (current(scope) && next) sessions.value = next;
    } catch {
      saved = new Set();
      if (current(scope)) sessionError.value = "创作会话保存失败或已被其他页面修改，请重新查询";
    }
  }
  if (!current(scope)) return;
  try {
    await persist(scope, records => records.flatMap(record => {
      const update = byId.get(record.requestId);
      if (!update) return [record];
      if (terminal(update.state)) return saved.has(record.requestId) || removed.has(record.requestId) ? [] : [record];
      return [{ ...record, state: update.state }];
    }));
  } catch {
    if (current(scope)) storageError.value = "原任务日志保存失败或已被其他页面修改，请重新查询，勿重复提交";
  }
}

// 音乐看 music 能力，图片与视频按媒体类型（不列音乐模型）。
const modelChoices = computed(() => models.value
  .filter(model => mode.value === "music" ? model.music?.operations.includes("generate") : model.type === mode.value && !model.music)
  .map(model => {
    if (mode.value !== "music") return model;
    const tier = resolveMusicVersionTier(model.modelId);
    return tier && !model.label.includes(tier.shortLabel) ? { ...model, label: `${model.label} · ${tier.shortLabel}` } : model;
  }));
function syncModelChoice(list = modelChoices.value) {
  if (modelManuallyPicked && list.some(model => model.modelId === modelId.value)) return;
  const preferred = savedModels.value[mode.value];
  if (preferred && list.some(model => model.modelId === preferred)) {
    modelId.value = preferred;
    return;
  }
  if (list.some(model => model.modelId === modelId.value)) return;
  modelId.value = list[0]?.modelId ?? "";
}
watch(modelChoices, list => syncModelChoice(list), { immediate: true });

function failure(cause: unknown, fallback: string) {
  return axios.isAxiosError<{ message?: string }>(cause) ? cause.response?.data?.message || fallback : cause instanceof Error ? cause.message : fallback;
}
// 普通媒体任务结果是素材数组，音乐任务是 { kind: "media", assets }。
function resultAssets(result?: TaskResult): GeneratedMedia[] {
  if (result?.code !== 200) return [];
  const data = result.data as GeneratedMedia[] | { kind?: string; assets?: GeneratedMedia[] } | null;
  return Array.isArray(data) ? data : data?.kind === "media" ? data.assets ?? [] : [];
}
function resultMessage(result?: TaskResult) {
  return result && result.code !== 200 ? result.message : undefined;
}
function fromRecord(record: TaskRecord): Item {
  return {
    requestId: record.requestId, music: record.kind === "music", prompt: record.prompt || (record.kind === "music" ? "音乐生成" : "媒体生成"),
    state: record.state, createdAt: record.createdAt, assets: resultAssets(record.result), message: resultMessage(record.result),
  };
}
function upsert(item: Item) {
  items.value = [...items.value.filter(entry => entry.requestId !== item.requestId), item].sort((left, right) => left.createdAt - right.createdAt);
}
// 输入框高度跟随内容，最多 6 行。
function fitInput() {
  const element = input.value;
  if (!element) return;
  element.style.height = "auto";
  element.style.height = `${Math.min(element.scrollHeight, 144)}px`;
}

// 贴底：打开、切换会话与新提交时滚到最底；图片加载撑高列表或键盘改变高度时继续贴底。
// 只有用户主动上滑（scrollTop 变小且离底超过 80px）才解除；内容变高不会触发 scroll，不会被误判为上滑。
let stick = true;
let lastScrollTop = 0;
let resizeObserver: ResizeObserver | undefined;
function scrollToBottom(smooth = false) {
  const element = timeline.value;
  if (element) element.scrollTo({ top: element.scrollHeight, behavior: smooth ? "smooth" : "auto" });
}
function stickToBottom(smooth = false) {
  stick = true;
  void nextTick(() => scrollToBottom(smooth));
}
function onTimelineScroll() {
  const element = timeline.value;
  if (!element) return;
  const top = element.scrollTop;
  if (element.scrollHeight - element.clientHeight - top <= 80) stick = true;
  else if (top < lastScrollTop - 1) stick = false;
  lastScrollTop = top;
}
// 打开或切换会话时一次铺好并贴底，之后的新条目才播放到达动画。
function settle() {
  arrive.value = false;
  stick = true;
  void nextTick(() => {
    scrollToBottom();
    requestAnimationFrame(() => { arrive.value = true; });
  });
}
watch(() => sessions.value?.activeId, (id, previous) => {
  if (id !== previous) {
    bindActiveDraft();
    settle();
  }
});
onMounted(() => {
  void loadLocalStudioState();
  document.addEventListener("visibilitychange", handlePageVisibility);
  window.addEventListener("pagehide", handlePageHide);
  const element = timeline.value;
  if (!element) return;
  resizeObserver = new ResizeObserver(() => { if (stick) scrollToBottom(); });
  resizeObserver.observe(element);
  const list = element.querySelector(".studioTimeline");
  if (list) resizeObserver.observe(list);
});

async function load() {
  if (stopped || loading.value || sending.value || querying.value || sessionSaving.value) return;
  const run = revision;
  const workspace = directory;
  loading.value = true;
  ready.value = false;
  error.value = "";
  sessionError.value = "";
  modelError.value = "";
  clearTimeout(pollTimer);
  try {
    const [, state] = await Promise.all([refreshMobileConnection(), botState()]);
    if (stopped || run !== revision) return;
    if (!backend.value) throw new Error("无法确认执行设备，请重新连接后查询");
    if (state.directory !== workspace) throw new Error("Coda 工作区已变化，请返回会话列表后重新打开创作");
    const scope: Context = { revision: run, directory: workspace, backend: backend.value, projectId: state.projectId };
    context = scope;
    const catalogPromise = axios.get<{ data: MediaModel[] }>("/api/ai/media/models", { headers, timeout: 15000 }).then(
      response => ({ ok: true as const, data: response.data.data }),
      cause => ({ ok: false as const, cause }),
    );
    let saved: Submission[] = [];
    let storageOk = false;
    const [journalResult, list] = await Promise.all([
      submissions(scope).then(value => ({ ok: true as const, value })).catch(() => ({ ok: false as const })),
      listTasks(workspace, 50, 0),
    ]);
    if (!current(scope)) return;
    if (journalResult.ok) {
      saved = journalResult.value.records;
      storageOk = true;
      storageError.value = "";
    } else {
      storageError.value = "无法读取原任务日志，已停止生成提交";
    }
    // 会话记录读取失败时不阻止生成：按原样显示提交日志与最近任务，会话管理暂不可用。
    let data: StudioSessions | undefined;
    try {
      const focus = focusPending ? focusTask : undefined;
      data = await writeSessions(scope, async existing => {
        const next = existing ? attribute(existing, saved, list) : await migrate(scope, saved);
        // 从完成通知进入时切到该任务所在的会话。
        const target = focus ? next.sessions.find(session => session.entries.some(entry => entry.requestId === focus)) : undefined;
        return target && target.id !== next.activeId ? { ...next, activeId: target.id } : next;
      });
      focusPending = false;
    } catch (cause) {
      if (!current(scope)) return;
      sessionError.value = failure(cause, "创作会话读取失败，请重新查询");
    }
    if (!current(scope)) return;
    // 会话快照是历史记录；提交日志里的原请求先标为待确认，任务表的实时状态覆盖快照。
    const byId = new Map<string, Item>();
    for (const entry of data?.sessions.flatMap(session => session.entries) ?? []) byId.set(entry.requestId, { ...entry });
    for (const record of saved) {
      const known = byId.get(record.requestId);
      byId.set(record.requestId, { ...(known ?? journalEntry(record)), state: "unknown", message: undefined });
    }
    for (const record of list) {
      const known = byId.get(record.requestId);
      byId.set(record.requestId, { ...fromRecord(record), ...(known ? { prompt: known.prompt } : {}) });
    }
    sessions.value = data;
    bindActiveDraft();
    items.value = [...byId.values()].sort((left, right) => left.createdAt - right.createdAt);
    settle();
    if (storageOk) await persistStates(scope, items.value);
    if (!current(scope)) return;
    const catalog = await catalogPromise;
    if (!current(scope)) return;
    if (catalog.ok) {
      models.value = catalog.data;
      modelError.value = "";
      ready.value = true;
    } else {
      models.value = [];
      ready.value = false;
      modelError.value = failure(catalog.cause, "模型列表暂不可用，本地创作记录仍可查看与导出");
    }
    // unknown 只自动查一次；即使模型列表暂不可用也继续查询既有待确认任务状态。
    await queryStatuses(scope, items.value.filter(item => item.state === "unknown"))
      .catch(() => { /* 状态接口不可用时保留 unknown 供手动重试 */ });
  } catch (cause) {
    if (!stopped && run === revision) error.value = failure(cause, "无法读取创作记录");
  } finally {
    if (!stopped && run === revision) { loading.value = false; schedulePoll(); }
  }
}

// 进行中（含音乐提交中）每 3 秒轮询；unknown 只自动查一次，后续等待用户操作。
const pending = (item: Item) => item.state === "submitting" || item.state === "queued" || item.state === "running";
function schedulePoll() {
  clearTimeout(pollTimer);
  if (!stopped && items.value.some(pending)) pollTimer = setTimeout(poll, 3000);
}
async function queryStatuses(scope: Context, entries: Item[]) {
  if (!entries.length || !await verifyWorkspace(scope)) return;
  // 状态接口每次最多 100 个 ID；按音乐与其他媒体分开、再分批，只查询原 ID。
  const batches: { music: boolean; taskIds: string[] }[] = [];
  for (const music of [false, true]) {
    const ids = entries.filter(item => item.music === music).map(item => item.requestId);
    for (let start = 0; start < ids.length; start += 100) batches.push({ music, taskIds: ids.slice(start, start + 100) });
  }
  for (const { music, taskIds } of batches) {
    if (!current(scope)) return;
    const { data } = await axios.post<{ data: TaskStatus[] }>("/api/ai/media/tasks/status",
      { directory: scope.directory, taskIds, ...(music ? { kind: "music" } : {}) }, { headers, timeout: 15000 });
    if (!current(scope)) return;
    const updates: Item[] = [];
    for (const status of data.data) {
      const item = items.value.find(entry => entry.requestId === status.taskId);
      if (!item || !taskIds.includes(status.taskId)) continue;
      const state = status.state === "recovering" ? "running" : status.state && Object.hasOwn(stateText, status.state) ? status.state : "unknown";
      const next: Item = { ...item, state, assets: resultAssets(status.result), message: status.result?.code === 404
        ? "尚未查到原任务，结果待确认，请勿重复提交" : resultMessage(status.result) };
      upsert(next);
      updates.push(next);
    }
    await persistStates(scope, updates);
  }
}
async function poll() {
  const scope = context;
  if (!scope || !current(scope)) return;
  if (!document.hidden && !loading.value && !sending.value && !querying.value && !sessionSaving.value) {
    querying.value = "poll";
    try { await queryStatuses(scope, items.value.filter(pending)); }
    catch { /* 仅查询既有任务，临时失败留待下轮或用户手动查询。 */ }
    finally { if (current(scope)) querying.value = ""; }
  }
  if (current(scope)) schedulePoll();
}
// 音乐恢复入口只处理 unknown；服务端仍会核对原任务归属与上游标识，不重发输入。
async function queryTask(item: Item, recover = false) {
  const scope = context;
  if (!scope || !current(scope) || !items.value.some(entry => entry.requestId === item.requestId)
    || loading.value || sending.value || querying.value) return;
  if (recover && item.state !== "unknown") return;
  querying.value = item.requestId;
  clearTimeout(pollTimer);
  try {
    if (recover && item.music) {
      if (!await verifyWorkspace(scope)) return;
      await axios.post("/api/ai/media/tasks/recover", { directory: scope.directory, taskId: item.requestId }, { headers, timeout: 15000 });
      if (!current(scope)) return;
      const next: Item = { ...item, state: "running", message: undefined };
      upsert(next);
      await persistStates(scope, [next]);
    }
    await queryStatuses(scope, [item]);
  } catch (cause) {
    if (current(scope)) toast.error(failure(cause, "原任务暂时无法查询，请勿重复提交"));
  } finally {
    if (current(scope)) { querying.value = ""; schedulePoll(); }
  }
}
onBeforeUnmount(() => {
  flushDraftKeepalive();
  document.removeEventListener("visibilitychange", handlePageVisibility);
  window.removeEventListener("pagehide", handlePageHide);
  stopped = true;
  revision++;
  clearTimeout(pollTimer);
  stopPopperTrack?.();
  resizeObserver?.disconnect();
});

// 音乐用简单模式；模型只支持自定义创作时，以描述作为风格、截取开头作为标题生成纯音乐（与 Coda Cloud 一致）。
function musicInput(model: MediaModel, text: string): MusicInput {
  return model.music?.simpleMode === false || model.music?.customOnly || (model.music?.sources?.max ?? 0) > 0
    ? { op: "generate", modelId: model.modelId, mode: "custom", title: text.slice(0, 40), style: text.slice(0, 1000), instrumental: true }
    : { op: "generate", modelId: model.modelId, mode: "simple", prompt: text };
}

async function send() {
  const scope = context;
  const text = prompt.value.trim();
  const model = modelChoices.value.find(item => item.modelId === modelId.value);
  if (!scope || !current(scope) || !ready.value || loading.value || querying.value || sessionSaving.value || storageError.value || !text || !model || sending.value) return;
  // 结果归入提交时所在的会话；之后切换会话不影响归属。
  const sessionId = sessions.value?.activeId;
  const submittedDraftKey = computeDraftKey(scope, sessionId);
  sending.value = true;
  clearTimeout(pollTimer);
  let submitted: Item | undefined;
  try {
    await refreshMobileConnection();
    if (!current(scope) || !await verifyWorkspace(scope)) return;
    const requestId = crypto.randomUUID();
    const music = mode.value === "music";
    const snapshot: Submission = { requestId, state: "submitting", mode: mode.value, modelId: model.modelId,
      prompt: text, ...(music ? { input: musicInput(model, text) } : {}), createdAt: Date.now() };
    const validated = music ? musicInputSchema.safeParse(snapshot.input)
      : (snapshot.mode === "image" ? imageGenerationSchema : videoGenerationSchema).safeParse({ modelId: snapshot.modelId, prompt: snapshot.prompt });
    if (!validated.success) throw new Error(validated.error.issues[0]?.message || "请检查创作输入");
    let blocked: string | undefined;
    try {
      const saved = await persist(scope, records => {
        const duplicate = records.find(item => (item.state === "unknown" || item.state === "submitting")
          && item.mode === snapshot.mode && item.modelId === snapshot.modelId
          && (music ? JSON.stringify(item.input) === JSON.stringify(snapshot.input) : item.prompt.trim() === snapshot.prompt.trim()));
        if (duplicate) {
          blocked = duplicate.requestId;
          throw new Error("相同内容已有待确认的原任务");
        }
        return [...records, snapshot];
      });
      if (!saved || !current(scope)) return;
    } catch {
      if (!current(scope)) return;
      if (blocked) {
        const where = sessions.value?.sessions.find(session => session.entries.some(entry => entry.requestId === blocked))?.name;
        toast.warning(`相同内容已有待确认的原任务${where ? `（在「${where}」）` : ""}，请先查询或恢复原任务`);
      } else storageError.value = "原请求日志读取或保存失败（可能已被其他页面修改），未提交生成任务";
      return;
    }
    submitted = { requestId, music, prompt: text, state: "submitting", createdAt: snapshot.createdAt, assets: [] };
    upsert(submitted);
    stickToBottom(true);
    prompt.value = "";
    if (submittedDraftKey) {
      clearTimeout(draftTimer);
      draftTimer = undefined;
      if (dirtyDraftKey === submittedDraftKey) dirtyDraftKey = "";
      const clearRev = nextStudioRev();
      localDraftRevs.set(submittedDraftKey, clearRev);
      localDrafts.delete(submittedDraftKey);
      void queueStudioLocalPatch({ drafts: { [submittedDraftKey]: { value: null, rev: clearRev } } }).catch(() => {});
    }
    void nextTick(() => { if (current(scope)) fitInput(); });
    // 先在本页显示到当前会话；会话写入失败不阻止生成：提交日志已记下原请求，下次打开时按原 ID 查询并归入默认会话。
    if (sessions.value) {
      const entry = entryOf(submitted);
      sessions.value = addEntry(sessions.value, sessionId, entry);
      try {
        const next = await writeSessions(scope, data => data ? addEntry(data, sessionId, entry) : undefined);
        if (current(scope) && next) sessions.value = next;
      } catch {
        if (current(scope)) sessionError.value = "创作会话保存失败，本次结果会在重新查询后归入默认会话";
      }
      if (!current(scope)) return;
    }
    const body = music
      ? { directory: scope.directory, mediaType: "audio", taskId: requestId, requestId, kind: "music", input: snapshot.input }
      : { directory: scope.directory, mediaType: snapshot.mode, taskId: requestId, modelId: snapshot.modelId, prompt: snapshot.prompt };
    const { data } = await axios.post<{ code: number; data: { taskId?: string } }>("/api/ai/media/generate", body, { headers, timeout: 35000 });
    if (!current(scope)) return;
    if (data.code !== 200 || data.data?.taskId !== requestId) throw new Error("提交应答无法确认，请查询原任务");
    const running: Item = { ...submitted, state: "running" };
    upsert(running);
    await persistStates(scope, [running]);
  } catch (cause) {
    if (!current(scope)) return;
    if (submitted) {
      const evidence = axios.isAxiosError<{ data?: { requestId?: string; taskNotCreated?: boolean } }>(cause) ? cause.response?.data?.data : undefined;
      const notCreated = evidence?.taskNotCreated === true && evidence.requestId === submitted.requestId;
      const item: Item = { ...submitted, state: notCreated ? "failed" : "unknown",
        message: notCreated ? failure(cause, "任务未创建") : "提交应答未确认，请查询原任务，勿重复提交" };
      upsert(item);
      await persistStates(scope, [item]);
      if (!current(scope)) return;
      if (notCreated) {
        if (boundDraftKey === submittedDraftKey && !prompt.value) {
          prompt.value = text;
          void nextTick(() => { if (current(scope)) fitInput(); });
        }
        if (submittedDraftKey && !localDrafts.get(submittedDraftKey)) {
          scheduleDraftSave(submittedDraftKey, text);
        }
      }
      // 404 只表示本次没查到，不能证明未创建；这里只查询，绝不重发 generate。
      else await queryStatuses(scope, [item]).catch(() => {});
    } else {
      toast.error(failure(cause, "提交准备失败，未发送生成请求"));
    }
  } finally {
    if (current(scope)) { sending.value = false; schedulePoll(); }
  }
}

async function save(asset: GeneratedMedia) {
  const scope = context;
  if (!scope || !current(scope) || saving.value) return;
  saving.value = asset.path;
  const files = useWorkspaceFiles(scope.directory);
  try {
    const name = asset.path.split("/").pop() || "generated";
    const saved = await saveFile(async () => {
      if (!current(scope)) throw new Error("执行设备或工作区已变化，请重新保存");
      return new Blob([await files.read(asset.path)], { type: asset.mimeType });
    }, name);
    if (current(scope) && saved) toast.success("已保存");
  } catch (cause) {
    if (current(scope)) toast.error(failure(cause, "保存失败"));
  } finally {
    if (current(scope)) saving.value = "";
  }
}

// 会话管理：切换、新建、重命名与删除都写回会话文件；删除只删分组，已生成的文件仍留在 Coda 工作区。
async function changeSessions(mutate: (data: StudioSessions) => StudioSessions, fallback: string, syncDraftBeforeChange = false) {
  const scope = context;
  if (!scope || !current(scope) || !sessions.value || sessionLocked.value) return false;
  sessionSaving.value = true;
  try {
    if (syncDraftBeforeChange) {
      await syncStudioLocalState(takeDirtyDraftPatch());
      if (!current(scope)) return false;
    }
    const next = await writeSessions(scope, data => data ? mutate(data) : undefined);
    if (!current(scope)) return false;
    if (!next) throw new Error("创作会话记录不存在，请重新查询");
    sessions.value = next;
    bindActiveDraft();
    return true;
  } catch (cause) {
    if (current(scope)) toast.error(failure(cause, fallback));
    return false;
  } finally {
    if (current(scope)) { sessionSaving.value = false; schedulePoll(); }
  }
}
async function selectSession(id: string) {
  if (id === sessions.value?.activeId || await changeSessions(data => data.sessions.some(session => session.id === id) ? { ...data, activeId: id } : data, "切换会话失败", true)) {
    sessionsVisible.value = false;
  }
}
async function createSession() {
  const created = await changeSessions(data => {
    const session = newSession(nextSessionName(data));
    return { ...data, activeId: session.id, sessions: [...data.sessions, session] };
  }, "新建会话失败", true);
  if (created) sessionsVisible.value = false;
}
async function renameSession(session: { id: string; name: string }) {
  let name: string;
  try {
    ({ value: name } = await confirmDialog.prompt("", "重命名会话", {
      inputValue: session.name, confirmButtonText: "保存", cancelButtonText: "取消",
      inputValidator: value => !!value.trim() && value.trim().length <= 40 || "请输入 1–40 个字符",
    }));
  } catch { return; }
  await changeSessions(data => ({ ...data, sessions: data.sessions.map(item => item.id === session.id ? { ...item, name: name.trim(), updatedAt: Date.now() } : item) }), "重命名失败");
}
async function removeSession(session: { id: string; name: string; entries: StudioEntry[] }) {
  const ids = new Set(session.entries.map(entry => entry.requestId));
  const running = () => new Error("这个会话还有进行中或待确认的任务，结束后再删除");
  if (items.value.some(item => ids.has(item.requestId) && !isTerminal(item.state))) {
    toast.warning(running().message);
    return;
  }
  try {
    await confirmDialog.confirm(`删除「${session.name}」？只删除这个会话的记录分组，已生成的文件仍保留在 Coda 工作区。`, "删除会话", {
      type: "warning", confirmButtonText: "删除", cancelButtonText: "取消",
    });
  } catch { return; }
  const scope = context;
  const removedDraftKey = computeDraftKey(scope, session.id);
  const deleted = await changeSessions(data => {
    const target = data.sessions.find(item => item.id === session.id);
    if (!target) return data;
    if (target.entries.some(entry => !isTerminal(entry.state))) throw running();
    const rest = data.sessions.filter(item => item.id !== session.id);
    if (!rest.length) rest.push(newSession(nextSessionName()));
    const activeId = data.activeId === session.id ? rest.reduce((left, right) => right.updatedAt > left.updatedAt ? right : left).id : data.activeId;
    // 只记可能被重新收回的近期任务：早于水位的旧任务本就不会收回。条目时间可能来自手机时钟，按一天留余量。
    // ACT: 下次归档在最近任务里见到即清掉；删除后又产生 50 条以上新任务时，少量 ID 会一直留着，体量很小。
    const recent = target.entries.filter(entry => entry.createdAt > data.syncedAt - 86_400_000).map(entry => entry.requestId);
    const removed = [...new Set([...data.removed, ...recent])];
    return { ...data, activeId, removed, sessions: rest };
  }, "删除会话失败", true);
  if (deleted && removedDraftKey) {
    if (dirtyDraftKey === removedDraftKey) {
      clearTimeout(draftTimer);
      draftTimer = undefined;
      dirtyDraftKey = "";
    }
    const removeRev = nextStudioRev();
    localDraftRevs.set(removedDraftKey, removeRev);
    localDrafts.delete(removedDraftKey);
    await syncStudioLocalState({ drafts: { [removedDraftKey]: { value: null, rev: removeRev } } }).catch(cause => {
      if (scope && current(scope)) localStateError.value = failure(cause, "清理已删除会话草稿失败");
    });
  }
}
function timeLabel(value: number) {
  const date = new Date(value);
  return date.toDateString() === new Date().toDateString()
    ? date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }) : `${date.getMonth() + 1}/${date.getDate()}`;
}

watch(() => [directory, backend.value], () => {
  void enqueuePendingDraft(false)?.catch(() => {});
  boundDraftKey = "";
  boundDraftKeyRef.value = "";
  revision++;
  clearTimeout(pollTimer);
  context = undefined;
  ready.value = false;
  loading.value = false;
  sending.value = false;
  querying.value = "";
  saving.value = "";
  error.value = "";
  storageError.value = "";
  modelError.value = "";
  items.value = [];
  models.value = [];
  sessions.value = undefined;
  sessionsVisible.value = false;
  sessionSaving.value = false;
  sessionError.value = "";
  prompt.value = "";
  void load();
}, { immediate: true, flush: "sync" });
</script>

<style scoped lang="scss">
.mobileStudio {
  .sessionTitle {
    display: inline-flex;
    flex: 1;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace4);
    min-width: 0;
    min-height: 44px;
    padding: 0 var(--uiSpace12);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

    strong { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: var(--uiFontTitle); font-weight: 600; }
    > svg { flex-shrink: 0; color: var(--uiTextTertiary); }
    &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
    &:active:not(:disabled) { background: var(--uiFillSubtle); transform: scale(0.97); }
    &:disabled { opacity: 0.4; cursor: not-allowed; }
  }

  .studioScroll {
    flex: 1;
    min-height: 0;
    padding: 0 var(--uiSpace16) var(--uiSpace16);
    overflow-y: auto;
    overscroll-behavior: contain;
    scrollbar-width: none;

    &::-webkit-scrollbar { display: none; }
  }

  .studioTimeline {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace24);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .studioEntry {
    display: grid;
    gap: var(--uiSpace12);

    .studioPrompt {
      justify-self: end;
      max-width: 88%;
      margin: 0;
      padding: var(--uiSpace12) var(--uiSpace16);
      border-radius: var(--uiRadiusMd);
      background: var(--uiInkFill);
      color: var(--uiTextOnInk);
      font-size: var(--uiFontTitle);
      line-height: 1.65;
      white-space: pre-wrap;
      overflow-wrap: anywhere;
    }

    .studioResult {
      display: grid;
      gap: var(--uiSpace12);
      max-width: 94%;
    }

    .studioStatus {
      justify-self: start;
      margin: 0;
      padding: var(--uiSpace12) var(--uiSpace16);
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBody);
    }

    &[data-state="failed"] .studioStatus, &[data-state="unknown"] .studioStatus { color: var(--uiDangerText); }

    .studioActions {
      display: flex;
      flex-wrap: wrap;
      gap: var(--uiSpace8);

      .actionButton { min-height: 44px; }
    }

    .studioAsset {
      display: grid;
      justify-items: start;
      gap: var(--uiSpace4);
      margin: 0;

      :deep(.workspaceMedia) img, :deep(.workspaceMedia) video { border-radius: var(--uiRadiusMd); }
      :deep(.workspaceMedia) audio { width: min(100%, 360px); }
    }
  }

  // 新任务按 §9.3 到达：位移走弹簧，透明度走 OutExpo，避免过冲。
  .studioArrive-enter-active {
    transition: transform var(--uiDurationSpringGentle) var(--uiSpringGentle), opacity var(--uiDurationSlow) var(--uiEaseOutExpo);
  }

  .studioArrive-enter-from {
    opacity: 0;
    transform: translate3d(0, 16px, 0) scale(0.98);
  }

  .studioComposer {
    display: grid;
    flex-shrink: 0;
    gap: var(--uiSpace8);
    padding: var(--uiSpace8) var(--uiSpace16) max(var(--uiSpace12), env(safe-area-inset-bottom));

    .studioNotice {
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBody);
    }

    .composerRow {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      min-width: 0;
    }

    .modeRow {
      display: flex;
      flex-shrink: 0;
      gap: var(--uiSpace6);
    }

    .modeChip {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      min-height: 44px;
      padding: 0 var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBgElevated);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
      color: var(--uiTextSecondary);
      font: inherit;
      font-size: var(--uiFontBody);
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);

      &.on { background: var(--uiBrandTint); color: var(--uiBrandText); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
      &:active:not(:disabled) { transform: scale(0.94); transition-duration: var(--uiDurationInstant); }
      &:disabled { cursor: not-allowed; opacity: 0.4; }
    }

    .modelSelect {
      flex: 1;
      min-width: 0;

      :deep(.selectTrigger) { min-height: 44px; border-radius: var(--uiRadiusFull); background: var(--uiBgElevated); box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat); }
    }

    .inputBar {
      display: flex;
      align-items: flex-end;
      gap: var(--uiSpace8);
      padding: var(--uiSpace6) var(--uiSpace6) var(--uiSpace6) var(--uiSpace16);
      border-radius: var(--uiRadiusLg);
      background: var(--uiBgElevated);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
      transition: box-shadow var(--uiDurationBase) var(--uiEaseStandard);

      &:focus-within { box-shadow: var(--uiSurfaceRim), var(--uiShadowNode); }
    }

    .promptInput {
      flex: 1;
      min-width: 0;
      max-height: 144px;
      padding: 10px 0;
      border: 0;
      outline: none;
      resize: none;
      background: transparent;
      color: var(--uiTextPrimary);
      caret-color: var(--uiBrand);
      font: inherit;
      font-size: var(--uiFontTitle);
      line-height: 24px;

      &::placeholder { color: var(--uiTextTertiary); }
    }

    .sendButton.actionButton { flex-shrink: 0; width: 44px; height: 44px; }
  }
}
</style>

<style lang="scss">
// 会话列表弹层传送到 body，不能用 scoped 样式。
.modalDialogPanel.studioNoticeDialog {
  .studioNoticeDialogBody {
    display: grid;
    gap: var(--uiSpace8);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBody);
    line-height: var(--uiLineBody);
    text-align: start;

    p { margin: 0; }
  }
}

.modalDialogPanel.studioSessionsDialog {
  .sessionList {
    display: grid;
    gap: var(--uiSpace4);
    max-height: min(420px, calc(var(--appHeight, 100vh) * 0.55));
    margin: 0;
    padding: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
    list-style: none;
    scrollbar-width: none;

    &::-webkit-scrollbar { display: none; }
  }

  .sessionItem { display: flex; align-items: center; gap: var(--uiSpace4); }

  .sessionPick, .sessionAction {
    border: 0;
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

    &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
    &:active:not(:disabled) { background: var(--uiFillSubtle); transform: scale(0.98); }
    &:disabled { opacity: 0.4; cursor: not-allowed; }
  }

  .sessionPick {
    display: flex;
    flex: 1;
    align-items: center;
    gap: var(--uiSpace12);
    min-width: 0;
    min-height: 56px;
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    text-align: start;

    &[aria-current="true"] { background: var(--uiBrandTint); }
    > svg { flex-shrink: 0; color: var(--uiBrand); }

    .sessionText {
      display: flex;
      flex: 1;
      flex-direction: column;
      gap: 2px;
      min-width: 0;

      strong { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-weight: 500; }
      small { color: var(--uiTextTertiary); font-size: var(--uiFontLabel); }
    }
  }

  .sessionAction {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    justify-content: center;
    width: 44px;
    height: 44px;
    padding: 0;
    border-radius: var(--uiRadiusFull);
    color: var(--uiTextSecondary);

    &.isDanger { color: var(--uiDangerIcon); }
  }
}
</style>
