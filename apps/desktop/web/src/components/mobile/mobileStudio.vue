<template>
  <section class="mobileStudio" aria-label="创作">
    <header class="mobileHeader">
      <button class="mobileIconButton" type="button" aria-label="返回会话列表" @click="emit('back')"><icon-chevron-left :size="26" /></button>
      <h1>创作</h1>
      <span class="headerSpacer" />
    </header>
    <div ref="timeline" class="studioScroll" :aria-busy="loading">
      <p v-if="error" class="mobileError" role="alert">{{ error }}<el-button text @click="load">重试</el-button></p>
      <transition-group tag="ol" name="studioArrive" class="studioTimeline" aria-live="polite">
        <li v-for="item in items" :key="item.requestId" class="studioEntry" :data-state="item.state">
          <p class="studioPrompt">{{ item.prompt }}</p>
          <div class="studioResult">
            <p v-if="!item.assets.length" class="studioStatus" :role="item.state === 'failed' || item.state === 'unknown' ? 'alert' : 'status'">{{ item.message || stateText[item.state] }}</p>
            <figure v-for="asset in item.assets" :key="asset.path" class="studioAsset">
              <workspaceMedia :path="asset.path" :directory="directory" />
              <el-button text size="small" :loading="saving === asset.path" @click="save(asset)">保存到手机</el-button>
            </figure>
          </div>
        </li>
      </transition-group>
    </div>
    <form class="studioComposer" @submit.prevent="send">
      <div class="composerRow">
        <div class="modeRow" role="group" aria-label="生成类型">
          <button v-for="option in modeOptions" :key="option.value" type="button" class="modeChip" :class="{ on: mode === option.value }" :aria-pressed="mode === option.value" :disabled="sending" @click="mode = option.value">
            <component :is="option.icon" :size="16" aria-hidden="true" />{{ option.label }}
          </button>
        </div>
        <el-select v-model="modelId" class="modelSelect" placeholder="选择模型" aria-label="模型" :disabled="sending || !modelChoices.length" noDataText="暂无可用模型">
          <el-option v-for="model in modelChoices" :key="model.modelId" :label="model.label" :value="model.modelId" />
        </el-select>
      </div>
      <div class="inputBar">
        <textarea ref="input" v-model="prompt" class="promptInput" rows="1" maxlength="32000" :placeholder="placeholders[mode]" aria-label="描述" :disabled="sending" @input="fitInput" />
        <el-button class="sendButton" type="primary" circle nativeType="submit" :loading="sending" :disabled="!prompt.trim() || !modelId" aria-label="开始生成" title="开始生成">
          <icon-arrow-up v-if="!sending" :size="18" />
        </el-button>
      </div>
    </form>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import axios from "axios";
import { ElMessage } from "element-plus";
import { IconArrowUp, IconChevronLeft, IconMovie, IconMusic, IconPhoto } from "@tabler/icons-vue";
import workspaceMedia from "@/components/workspaceMedia.vue";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import saveFile from "@/lib/saveFile";

// 手机「创作」：在 Coda 工作区（~/.coda，directory 为其绝对路径）提交图片、视频、音乐异步任务，结果写入 assets/generated/。
// 任务在实际执行的设备上运行：手机本机由前台服务保活，连接电脑时在电脑上运行；提交后离开本页或切到后台都不影响生成。
const { directory } = defineProps<{ directory: string }>();
const emit = defineEmits<{ back: [] }>();

type Mode = "image" | "video" | "music";
type State = "queued" | "running" | "succeeded" | "failed" | "cancelled" | "unknown";
type GeneratedMedia = { path: string; mimeType: string; mediaType: "image" | "video" | "audio" };
type TaskResult = { code: number; data: unknown; message: string };
type MediaModel = { modelId: string; label: string; type: "image" | "video" | "audio"; music?: { operations: string[]; simpleMode?: boolean; customOnly?: boolean } };
type TaskRecord = { requestId: string; state: State; kind?: "music"; mediaType: string; prompt?: string; result?: TaskResult; createdAt: number };
type Item = { requestId: string; music: boolean; prompt: string; state: State; createdAt: number; message?: string; assets: GeneratedMedia[] };

const stateText: Record<State, string> = { queued: "排队中…", running: "生成中…", succeeded: "已完成", failed: "生成失败", cancelled: "已取消", unknown: "结果待确认，请勿重复提交" };
const modeOptions: { label: string; value: Mode; icon: typeof IconPhoto }[] = [
  { label: "图片", value: "image", icon: IconPhoto }, { label: "视频", value: "video", icon: IconMovie }, { label: "音乐", value: "music", icon: IconMusic },
];
const placeholders: Record<Mode, string> = { image: "描述要生成的图片", video: "描述要生成的视频", music: "描述想要的音乐风格与内容" };
const headers = { "x-coda-desktop": "1", "x-coda-workspace": "1" };
const files = useWorkspaceFiles(() => directory);

const items = ref<Item[]>([]);
const models = ref<MediaModel[]>([]);
const mode = ref<Mode>("image");
const modelId = ref("");
const prompt = ref("");
const loading = ref(false);
const sending = ref(false);
const saving = ref("");
const error = ref("");
const timeline = ref<HTMLElement>();
const input = ref<HTMLTextAreaElement>();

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
async function scrollToEnd() {
  await nextTick();
  timeline.value?.scrollTo({ top: timeline.value.scrollHeight, behavior: "smooth" });
}

async function load() {
  loading.value = true;
  error.value = "";
  try {
    const [list, catalog] = await Promise.all([
      axios.get<{ data: TaskRecord[] }>("/api/ai/media/tasks/list", { params: { directory, limit: 50 }, headers }),
      axios.get<{ data: MediaModel[] }>("/api/ai/media/models", { headers }),
    ]);
    items.value = list.data.data.map(fromRecord).sort((left, right) => left.createdAt - right.createdAt);
    models.value = catalog.data.data;
    schedulePoll();
    void scrollToEnd();
  } catch (cause) {
    error.value = failure(cause, "无法读取创作记录");
  } finally {
    loading.value = false;
  }
}

// 进行中的任务每 3 秒查询一次，全部结束或离开本页后停止；页面在后台时跳过，回来后继续。只查询原任务，不重新提交。
let pollTimer: ReturnType<typeof setTimeout> | undefined;
let stopped = false;
const pending = (item: Item) => item.state === "queued" || item.state === "running";
function schedulePoll() {
  clearTimeout(pollTimer);
  if (!stopped && items.value.some(pending)) pollTimer = setTimeout(poll, 3000);
}
async function poll() {
  if (!document.hidden) {
    for (const music of [false, true]) {
      const taskIds = items.value.filter(item => pending(item) && item.music === music).map(item => item.requestId);
      if (!taskIds.length) continue;
      try {
        const { data } = await axios.post<{ data: { taskId: string; state?: State; result?: TaskResult }[] }>("/api/ai/media/tasks/status",
          { directory, taskIds, ...(music ? { kind: "music" } : {}) }, { headers });
        for (const status of data.data) {
          const item = items.value.find(entry => entry.requestId === status.taskId);
          if (item && status.state) upsert({ ...item, state: status.state, assets: resultAssets(status.result), message: resultMessage(status.result) });
        }
      } catch { /* 临时失败下一轮再查 */ }
    }
  }
  schedulePoll();
}
onBeforeUnmount(() => { stopped = true; clearTimeout(pollTimer); });

// 音乐用简单模式；模型只支持自定义创作时，以描述作为风格、截取开头作为标题生成纯音乐（与 Coda Cloud 一致）。
function musicInput(model: MediaModel, text: string) {
  return model.music?.simpleMode === false || model.music?.customOnly
    ? { op: "generate", modelId: model.modelId, mode: "custom", title: text.slice(0, 40), style: text.slice(0, 1000), instrumental: true }
    : { op: "generate", modelId: model.modelId, mode: "simple", prompt: text };
}

async function send() {
  const text = prompt.value.trim();
  const model = modelChoices.value.find(item => item.modelId === modelId.value);
  if (!text || !model || sending.value) return;
  sending.value = true;
  const requestId = crypto.randomUUID();
  const music = mode.value === "music";
  try {
    const body = music
      ? { directory, mediaType: "audio", taskId: requestId, requestId, kind: "music", input: musicInput(model, text) }
      : { directory, mediaType: mode.value, taskId: requestId, modelId: model.modelId, prompt: text };
    await axios.post("/api/ai/media/generate", body, { headers });
    upsert({ requestId, music, prompt: text, state: "running", createdAt: Date.now(), assets: [] });
    prompt.value = "";
    await nextTick();
    fitInput();
    schedulePoll();
    void scrollToEnd();
  } catch (cause) {
    ElMessage.error(failure(cause, "提交失败，请稍后重试"));
  } finally {
    sending.value = false;
  }
}

async function save(asset: GeneratedMedia) {
  if (saving.value) return;
  saving.value = asset.path;
  try {
    const name = asset.path.split("/").pop() || "generated";
    if (await saveFile(async () => new Blob([await files.read(asset.path)], { type: asset.mimeType }), name)) ElMessage.success("已保存");
  } catch (cause) {
    ElMessage.error(failure(cause, "保存失败"));
  } finally {
    saving.value = "";
  }
}

void load();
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
