<template>
  <section ref="studioRoot" class="mobileStudio" aria-label="创作">
    <header class="mobileHeader">
      <button class="mobileIconButton" type="button" aria-label="返回会话列表" @click="emit('back')"><icon-chevron-left :size="26" /></button>
      <h1>创作</h1>
      <span class="headerSpacer" />
    </header>
    <div ref="timeline" class="studioScroll" :aria-busy="loading">
      <p v-if="error || storageError" class="mobileError" role="alert">{{ error || storageError }}<el-button text :disabled="loading || sending || !!querying" @click="load">重新查询</el-button></p>
      <transition-group tag="ol" name="studioArrive" class="studioTimeline" aria-live="polite">
        <li v-for="item in items" :key="item.requestId" class="studioEntry" :data-state="item.state">
          <p class="studioPrompt">{{ item.prompt }}</p>
          <div class="studioResult">
            <p v-if="!item.assets.length" class="studioStatus" :role="item.state === 'failed' || item.state === 'unknown' ? 'alert' : 'status'">{{ item.message || stateText[item.state] }}</p>
            <div v-if="item.state === 'unknown'" class="studioActions" role="group" aria-label="处理原任务">
              <el-button :loading="querying === item.requestId" :disabled="loading || sending || !!querying" :aria-busy="querying === item.requestId" @click="queryTask(item)">查询原任务</el-button>
              <el-button v-if="item.music" :disabled="loading || sending || !!querying" @click="queryTask(item, true)">恢复原任务</el-button>
            </div>
            <figure v-for="asset in item.assets" :key="asset.path" class="studioAsset">
              <workspaceMedia :path="asset.path" :directory="directory" />
              <el-button text size="small" :loading="saving === asset.path" @click="save(asset)">保存到手机</el-button>
            </figure>
          </div>
        </li>
      </transition-group>
    </div>
    <form class="studioComposer" @submit.prevent="send">
      <p v-if="!loading && !sending && unresolved" class="studioNotice" role="status">原任务待确认，相同内容请先查询或恢复；其他内容可继续生成。</p>
      <div class="composerRow">
        <div class="modeRow" role="group" aria-label="生成类型">
          <button v-for="option in modeOptions" :key="option.value" type="button" class="modeChip" :class="{ on: mode === option.value }" :aria-pressed="mode === option.value" :disabled="sending" @click="mode = option.value">
            <component :is="option.icon" :size="16" aria-hidden="true" />{{ option.label }}
          </button>
        </div>
        <el-select ref="modelSelect" v-model="modelId" class="modelSelect" popperClass="mobileStudioModelPopper" placeholder="选择模型" aria-label="模型" placement="top-end" :fallbackPlacements="['top-end', 'bottom-end']" :disabled="sending || !modelChoices.length" noDataText="暂无可用模型" @visibleChange="onSelectVisibleChange">
          <el-option v-for="model in modelChoices" :key="model.modelId" :label="model.label" :value="model.modelId" />
        </el-select>
      </div>
      <div class="inputBar">
        <textarea ref="input" v-model="prompt" class="promptInput" rows="1" maxlength="32000" :placeholder="placeholders[mode]" aria-label="描述" :disabled="sending" @input="fitInput" />
        <el-button class="sendButton" type="primary" circle nativeType="submit" :loading="sending" :disabled="!ready || loading || !!querying || !!storageError || !prompt.trim() || !modelId" :aria-busy="sending" aria-label="开始生成" title="开始生成">
          <icon-arrow-up v-if="!sending" :size="18" />
        </el-button>
      </div>
    </form>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import axios from "axios";
import { ElMessage, type ElSelect } from "element-plus";
import { IconArrowUp, IconChevronLeft, IconMovie, IconMusic, IconPhoto } from "@tabler/icons-vue";
import { musicInputSchema } from "@coda/music";
import { imageGenerationSchema, videoGenerationSchema } from "@coda/media/validation";
import workspaceMedia from "@/components/workspaceMedia.vue";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import type { TextSnapshot } from "@/lib/workspaceFiles";
import saveFile from "@/lib/saveFile";
import { mobileConnection, refreshMobileConnection } from "@/lib/mobile";

// 手机「创作」：在 Coda 工作区（~/.coda，directory 为其绝对路径）提交图片、视频、音乐异步任务，结果写入 assets/generated/。
// 任务在实际执行的设备上运行：手机本机由前台服务保活，连接电脑时在电脑上运行；提交后离开本页或切到后台都不影响生成。
const { directory } = defineProps<{ directory: string }>();
const emit = defineEmits<{ back: [] }>();

type Mode = "image" | "video" | "music";
type State = "submitting" | "queued" | "running" | "succeeded" | "failed" | "cancelled" | "unknown";
type GeneratedMedia = { path: string; mimeType: string; mediaType: "image" | "video" | "audio" };
type TaskResult = { code: number; data: unknown; message: string };
type MediaModel = { modelId: string; label: string; type: "image" | "video" | "audio"; music?: { operations: string[]; simpleMode?: boolean; customOnly?: boolean } };
type TaskRecord = { requestId: string; state: State; kind?: "music"; mediaType: string; prompt?: string; result?: TaskResult; createdAt: number };
type Item = { requestId: string; music: boolean; prompt: string; state: State; createdAt: number; message?: string; assets: GeneratedMedia[] };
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
const placeholders: Record<Mode, string> = { image: "描述要生成的图片", video: "描述要生成的视频", music: "描述想要的音乐风格与内容" };
const headers = { "x-coda-desktop": "1", "x-coda-workspace": "1" };
const journalPath = "shared/mobileStudioRequests.json";
const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

const items = ref<Item[]>([]);
const models = ref<MediaModel[]>([]);
const mode = ref<Mode>("image");
const modelId = ref("");
const prompt = ref("");
const loading = ref(false);
const sending = ref(false);
const saving = ref("");
const error = ref("");
const storageError = ref("");
const ready = ref(false);
const querying = ref("");
const studioRoot = ref<HTMLElement>();
const modelSelect = ref<InstanceType<typeof ElSelect>>();
const timeline = ref<HTMLElement>();
const input = ref<HTMLTextAreaElement>();
const unresolved = computed(() => items.value.some(item => item.state === "unknown" || item.state === "submitting"));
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
let pollTimer: ReturnType<typeof setTimeout> | undefined;
let popperFrame = 0;
let stopPopperTrack: (() => void) | undefined;

function syncSelectPopper() {
  if (popperFrame) return;
  popperFrame = requestAnimationFrame(() => {
    popperFrame = 0;
    modelSelect.value?.tooltipRef?.updatePopper?.();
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
async function persistStates(scope: Context, updates: Pick<Item, "requestId" | "state">[]) {
  if (!updates.length || !current(scope)) return;
  const states = new Map(updates.map(item => [item.requestId, item.state]));
  try {
    await persist(scope, records => records.flatMap(item => {
      const state = states.get(item.requestId);
      if (!state) return [item];
      return terminal(state) ? [] : [{ ...item, state }];
    }));
  } catch {
    if (current(scope)) storageError.value = "原任务日志保存失败或已被其他页面修改，请重新查询，勿重复提交";
  }
}

// 音乐看 music 能力，图片与视频按媒体类型（不列音乐模型）。
const modelChoices = computed(() => models.value.filter(model => mode.value === "music"
  ? model.music?.operations.includes("generate") : model.type === mode.value && !model.music));
watch(modelChoices, list => { if (!list.some(model => model.modelId === modelId.value)) modelId.value = list[0]?.modelId ?? ""; }, { immediate: true });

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
async function scrollToEnd(scope: Context) {
  await nextTick();
  if (current(scope)) timeline.value?.scrollTo({ top: timeline.value.scrollHeight, behavior: "smooth" });
}

async function load() {
  if (stopped || loading.value || sending.value || querying.value) return;
  const run = revision;
  const workspace = directory;
  loading.value = true;
  ready.value = false;
  error.value = "";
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
      axios.get<{ data: TaskRecord[] }>("/api/ai/media/tasks/list", { params: { directory: workspace, limit: 50 }, headers, timeout: 15000 }),
    ]);
    if (!current(scope)) return;
    if (journalResult.ok) {
      saved = journalResult.value.records;
      storageOk = true;
      storageError.value = "";
    } else {
      storageError.value = "无法读取原任务日志，已停止生成提交";
    }
    items.value = saved.map((item): Item => ({ requestId: item.requestId, music: item.mode === "music",
      prompt: item.prompt, state: "unknown", createdAt: item.createdAt, assets: [] }));
    for (const record of list.data.data) upsert(fromRecord(record));
    if (current(scope)) void scrollToEnd(scope);
    if (storageOk) await persistStates(scope, items.value);
    if (!current(scope)) return;
    const catalog = await catalogPromise;
    if (!current(scope)) return;
    if (!catalog.ok) throw catalog.cause;
    models.value = catalog.data;
    ready.value = true;
    // unknown 只自动查一次；视频由状态接口恢复既有任务，音乐只查状态，恢复须用户显式操作。
    await queryStatuses(scope, items.value.filter(item => item.state === "unknown"));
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
  for (const music of [false, true]) {
    if (!current(scope)) return;
    const taskIds = entries.filter(item => item.music === music).map(item => item.requestId);
    if (!taskIds.length) continue;
    const { data } = await axios.post<{ data: TaskStatus[] }>("/api/ai/media/tasks/status",
      { directory: scope.directory, taskIds, ...(music ? { kind: "music" } : {}) }, { headers, timeout: 15000 });
    if (!current(scope)) return;
    const updates: Pick<Item, "requestId" | "state">[] = [];
    for (const status of data.data) {
      const item = items.value.find(entry => entry.requestId === status.taskId);
      if (!item || !taskIds.includes(status.taskId)) continue;
      const state = status.state === "recovering" ? "running" : status.state && Object.hasOwn(stateText, status.state) ? status.state : "unknown";
      upsert({ ...item, state, assets: resultAssets(status.result), message: status.result?.code === 404
        ? "尚未查到原任务，结果待确认，请勿重复提交" : resultMessage(status.result) });
      updates.push({ requestId: item.requestId, state });
    }
    await persistStates(scope, updates);
  }
}
async function poll() {
  const scope = context;
  if (!scope || !current(scope)) return;
  if (!document.hidden && !loading.value && !sending.value && !querying.value) {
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
      upsert({ ...item, state: "running", message: undefined });
      await persistStates(scope, [{ requestId: item.requestId, state: "running" }]);
    }
    await queryStatuses(scope, [item]);
  } catch (cause) {
    if (current(scope)) ElMessage.error(failure(cause, "原任务暂时无法查询，请勿重复提交"));
  } finally {
    if (current(scope)) { querying.value = ""; schedulePoll(); }
  }
}
onBeforeUnmount(() => { stopped = true; revision++; clearTimeout(pollTimer); stopPopperTrack?.(); });

// 音乐用简单模式；模型只支持自定义创作时，以描述作为风格、截取开头作为标题生成纯音乐（与 Coda Cloud 一致）。
function musicInput(model: MediaModel, text: string): MusicInput {
  return model.music?.simpleMode === false || model.music?.customOnly
    ? { op: "generate", modelId: model.modelId, mode: "custom", title: text.slice(0, 40), style: text.slice(0, 1000), instrumental: true }
    : { op: "generate", modelId: model.modelId, mode: "simple", prompt: text };
}

async function send() {
  const scope = context;
  const text = prompt.value.trim();
  const model = modelChoices.value.find(item => item.modelId === modelId.value);
  if (!scope || !current(scope) || !ready.value || loading.value || querying.value || storageError.value || !text || !model || sending.value) return;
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
    let blocked = false;
    try {
      const saved = await persist(scope, records => {
        if (records.some(item => (item.state === "unknown" || item.state === "submitting")
          && item.mode === snapshot.mode && item.modelId === snapshot.modelId
          && (music ? JSON.stringify(item.input) === JSON.stringify(snapshot.input) : item.prompt.trim() === snapshot.prompt.trim()))) {
          blocked = true;
          throw new Error("相同内容已有待确认的原任务");
        }
        return [...records, snapshot];
      });
      if (!saved || !current(scope)) return;
    } catch {
      if (!current(scope)) return;
      if (blocked) ElMessage.warning("相同内容已有待确认的原任务，请先查询或恢复原任务");
      else storageError.value = "原请求日志读取或保存失败（可能已被其他页面修改），未提交生成任务";
      return;
    }
    submitted = { requestId, music, prompt: text, state: "submitting", createdAt: snapshot.createdAt, assets: [] };
    upsert(submitted);
    prompt.value = "";
    void nextTick(() => { if (current(scope)) fitInput(); });
    const body = music
      ? { directory: scope.directory, mediaType: "audio", taskId: requestId, requestId, kind: "music", input: snapshot.input }
      : { directory: scope.directory, mediaType: snapshot.mode, taskId: requestId, modelId: snapshot.modelId, prompt: snapshot.prompt };
    const { data } = await axios.post<{ code: number; data: { taskId?: string } }>("/api/ai/media/generate", body, { headers, timeout: 35000 });
    if (!current(scope)) return;
    if (data.code !== 200 || data.data?.taskId !== requestId) throw new Error("提交应答无法确认，请查询原任务");
    upsert({ ...submitted, state: "running" });
    await persistStates(scope, [{ requestId, state: "running" }]);
    if (current(scope)) void scrollToEnd(scope);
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
      if (notCreated) prompt.value = text;
      // 404 只表示本次没查到，不能证明未创建；这里只查询，绝不重发 generate。
      else await queryStatuses(scope, [item]).catch(() => {});
    } else {
      ElMessage.error(failure(cause, "提交准备失败，未发送生成请求"));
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
    if (current(scope) && saved) ElMessage.success("已保存");
  } catch (cause) {
    if (current(scope)) ElMessage.error(failure(cause, "保存失败"));
  } finally {
    if (current(scope)) saving.value = "";
  }
}

watch(() => [directory, backend.value], () => {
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
  items.value = [];
  models.value = [];
  prompt.value = "";
  void load();
}, { immediate: true, flush: "sync" });
</script>

<style scoped lang="scss">
.mobileStudio {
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
      border-radius: var(--uiRadiusLg);
      background: var(--uiBrandFill);
      color: var(--uiTextOnBrand);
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
      border-radius: var(--uiRadiusLg);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBody);
    }

    &[data-state="failed"] .studioStatus, &[data-state="unknown"] .studioStatus { color: var(--uiDangerText); }

    .studioActions {
      display: flex;
      flex-wrap: wrap;
      gap: var(--uiSpace8);

      :deep(.el-button) { min-height: 44px; margin: 0; }
    }

    .studioAsset {
      display: grid;
      justify-items: start;
      gap: var(--uiSpace4);
      margin: 0;

      :deep(.workspaceMedia) img, :deep(.workspaceMedia) video { border-radius: var(--uiRadiusLg); }
      :deep(.workspaceMedia) audio { width: min(100%, 360px); }
    }
  }

  // 新任务按 §9.3 到达：位移走弹簧，透明度走 OutExpo，避免过冲。
  .studioArrive-enter-active {
    transition: transform var(--uiDurationSpring) var(--uiEaseSpring), opacity var(--uiDurationSlow) var(--uiEaseOutExpo);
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
      box-shadow: var(--uiShadowFloat);
      color: var(--uiTextSecondary);
      font: inherit;
      font-size: var(--uiFontBody);
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationSlow) var(--uiEaseSpring);

      &.on { background: var(--uiBrandTint); color: var(--uiBrandText); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
      &:active:not(:disabled) { transform: scale(0.94); transition-duration: var(--uiDurationInstant); }
      &:disabled { cursor: not-allowed; opacity: 0.4; }
    }

    .modelSelect {
      flex: 1;
      min-width: 0;

      :deep(.el-select__wrapper) { min-height: 44px; border-radius: var(--uiRadiusFull); background: var(--uiBgElevated); box-shadow: var(--uiShadowFloat); }
    }

    .inputBar {
      display: flex;
      align-items: flex-end;
      gap: var(--uiSpace8);
      padding: var(--uiSpace6) var(--uiSpace6) var(--uiSpace6) var(--uiSpace16);
      border-radius: var(--uiRadiusLg);
      background: var(--uiBgElevated);
      box-shadow: var(--uiShadowFloat);
      transition: box-shadow var(--uiDurationBase) var(--uiEaseStandard);

      &:focus-within { box-shadow: var(--uiShadowNode); }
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

    .sendButton { flex-shrink: 0; width: 44px; height: 44px; }
  }
}
</style>
