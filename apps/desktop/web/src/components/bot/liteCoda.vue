<template>
  <section class="liteCoda" aria-label="Coda Cloud">
    <ol ref="timeline" class="timeline" aria-live="polite" :aria-busy="loading" @scroll="onTimelineScroll">
      <li v-if="error" class="notice" role="alert">{{ error }} <actionButton compactTouch @click="load">重试</actionButton></li>
      <li v-else-if="!loading && !items.length" class="notice intro">
        <botAvatar neutral size="var(--heroSize)" />
        <p>{{ availableModeOptions.length > 1 ? "我是 Coda Cloud，可以陪你聊天，也能生成图片、视频和音乐。生成结果保留 24 小时，请及时下载。" : "我是 Coda Cloud，可以随时陪你对话。" }}</p>
      </li>
      <li v-for="item in items" :key="item.requestId" class="entry">
        <div class="chatEntry user"><p class="chatDetail">{{ item.prompt }}</p></div>
        <div class="chatEntry" :data-state="item.state">
          <div class="chatDetail">
            <template v-if="item.kind === 'chat'">
              <p v-if="item.reply" class="replyText">{{ item.reply }}</p>
              <p v-else class="status">{{ item.message || stateText[item.state] }}</p>
            </template>
            <template v-else>
              <imageGenCard
                v-if="!item.assets.length && item.mediaType === 'image' && (item.state === 'queued' || item.state === 'running')"
                :status="item.state === 'queued' ? '排队中，准备生成图片' : '正在生成图片'"
                maxWidth="360px" />
              <p v-else-if="!item.assets.length" class="status">{{ item.message || stateText[item.state] }}</p>
              <figure v-for="asset in item.assets" :key="asset.path" class="asset">
                <chatImage
                  v-if="asset.mediaType === 'image'"
                  class="cloudAssetImage"
                  :src="assetUrl(asset.path)"
                  alt="生成的图片"
                  :allowAiEdit="false" />
                <video v-else-if="asset.mediaType === 'video'" :src="assetUrl(asset.path)" controls preload="metadata" />
                <audio v-else :src="assetUrl(asset.path)" controls preload="metadata" />
                <a :href="assetUrl(asset.path, true)" download>下载</a>
              </figure>
            </template>
          </div>
        </div>
      </li>
    </ol>
    <form class="composer" @submit.prevent="send">
      <div v-if="availableModeOptions.length > 1" class="modeRow">
        <button v-for="option in availableModeOptions" :key="option.value" type="button" class="modeChip" :class="{ on: mode === option.value }" :aria-pressed="mode === option.value" :disabled="sending" @click="mode = option.value">
          <component :is="option.icon" :size="14" aria-hidden="true" />{{ option.label }}
        </button>
      </div>
      <div class="inputBar">
        <selectBox v-model="modelId" class="modelSelect" filterable defaultFirstOption :filterMethod="onModelFilter" placeholder="搜索模型" aria-label="模型" :disabled="sending || !modelChoices.length" :noDataText="modelQuery.trim() ? '没有匹配的模型' : '暂无可用模型'" noMatchText="没有匹配的模型" :teleported="false" @keydown.esc.capture="modelQuery = ''" @visibleChange="onModelVisibleChange">
          <selectOption v-for="model in filteredModelChoices" :key="model.modelId" :label="model.label" :value="model.modelId" />
        </selectBox>
        <textarea
          ref="input"
          v-model="prompt"
          class="promptInput"
          rows="1"
          maxlength="32000"
          :placeholder="placeholder"
          aria-label="输入内容"
          :disabled="sending"
          @input="fitInput"
          @focus="onInputFocus"
          @click="onInputClick"
          @keydown.enter.exact.prevent="send" />
        <actionButton class="sendButton" variant="ink" iconOnly size="medium" compactTouch nativeType="submit" :loading="sending" :disabled="!prompt.trim() || !modelId || chatRunning" aria-label="发送" title="发送">
          <icon-arrow-up :size="16" aria-hidden="true" />
        </actionButton>
      </div>
    </form>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import axios from "axios";
import { IconArrowUp, IconMessageCircle, IconMovie, IconMusic, IconPhoto } from "@tabler/icons-vue";
import { resolveMusicVersionTier } from "@coda/music";
import actionButton from "@/components/ui/actionButton.vue";
import imageGenCard from "@/components/ui/imageGenCard.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import { toast } from "@/components/ui/toast";
import { paneContext } from "@/lib/paneContext";
import { isMobile } from "@/lib/platform";
import { filterAndRankModels } from "@/lib/modelSearch";
import { keyboardOpen, touchInput } from "@/lib/viewport";
import botAvatar from "./botAvatar.vue";
import chatImage from "./chatImage.vue";

// 线上 Web 的 Coda Cloud：跑在服务器上，只用登录账号有权益的模型；文本对话走 /api/cloud/chat，图片、视频、音乐走异步任务 /api/cloud/tasks。
// 每个账号只有一个会话（服务端固定工程），不读写本地文件夹，也没有 Agent 工具。
type Mode = "chat" | "image" | "video" | "music";
type State = "queued" | "running" | "succeeded" | "failed" | "cancelled" | "unknown";
type Item = { kind: "chat" | "task"; requestId: string; prompt: string; state: State; createdAt: number; mediaType?: "image" | "video" | "audio"; reply?: string; message?: string; assets: GeneratedMedia[] };
type TextModel = { modelId: string; label: string };
// 只取用到的字段；完整结构见 @coda/media/types（前端未依赖该包）。
type GeneratedMedia = { path: string; mimeType: string; mediaType: "image" | "video" | "audio" };
type MediaModel = TextModel & { type: "image" | "video" | "audio"; protocol?: string; music?: { operations: string[]; simpleMode?: boolean; customOnly?: boolean; sources?: { max?: number } } };
type TaskView = { requestId: string; state: State; mediaType?: "image" | "video" | "audio"; prompt?: string; createdAt: number; result?: { code: number; data: unknown; message: string } };
type ChatView = { requestId: string; state: State; prompt: string; reply?: string; message?: string; createdAt: number };

const stateText: Record<State, string> = { queued: "排队中…", running: "生成中…", succeeded: "已完成", failed: "生成失败", cancelled: "已取消", unknown: "结果待确认，请勿重复提交" };
const modeOptions: { label: string; value: Mode; icon: typeof IconPhoto }[] = [
  { label: "对话", value: "chat", icon: IconMessageCircle }, { label: "图片", value: "image", icon: IconPhoto },
  { label: "视频", value: "video", icon: IconMovie }, { label: "音乐", value: "music", icon: IconMusic },
];
const placeholders: Record<Mode, string> = { chat: "给 Coda Cloud 发消息", image: "描述要生成的图片", video: "描述要生成的视频", music: "描述想要的歌曲主题、风格或情绪" };

const projectId = ref("");
const items = ref<Item[]>([]);
const textModels = ref<TextModel[]>([]);
const mediaModels = ref<MediaModel[]>([]);
const mode = ref<Mode>("chat");
const modelId = ref("");
const modelQuery = ref("");
const prompt = ref("");
const loading = ref(false);
const sending = ref(false);
const error = ref("");
const timeline = ref<HTMLElement>();
const input = ref<HTMLTextAreaElement>();
// 输入框高度跟随内容，最多 8 行。
function fitInput() {
  const element = input.value;
  if (!element) return;
  element.style.height = "auto";
  element.style.height = `${Math.min(element.scrollHeight, 192)}px`;
}
const placeholder = computed(() => placeholders[mode.value]);
const chatRunning = computed(() => mode.value === "chat" && items.value.some(item => item.kind === "chat" && item.state === "running"));
function formatMusicModelLabel(model: TextModel) {
  const tier = resolveMusicVersionTier(model.modelId);
  return tier && !model.label.includes(tier.shortLabel) ? `${model.label} · ${tier.shortLabel}` : model.label;
}
const availableModeOptions = computed(() => modeOptions.filter(option => {
  if (option.value === "chat") return true;
  if (option.value === "music") {
    return mediaModels.value.some(model => model.protocol === "newApiMusicAsync" && model.music?.operations.includes("generate"));
  }
  return mediaModels.value.some(model => model.type === option.value);
}));
watch(availableModeOptions, list => {
  if (!list.some(option => option.value === mode.value)) mode.value = "chat";
}, { immediate: true });
const modelChoices = computed<TextModel[]>(() => mode.value === "chat" ? textModels.value
  : mediaModels.value
    .filter(model => mode.value === "music" ? model.protocol === "newApiMusicAsync" && model.music?.operations.includes("generate") : model.type === mode.value)
    .map(model => mode.value === "music" ? { ...model, label: formatMusicModelLabel(model) } : model));
const filteredModelChoices = computed<TextModel[]>(() => {
  if (!modelQuery.value.trim()) return modelChoices.value;
  return filterAndRankModels([{ id: "cloud", label: "", models: modelChoices.value }], modelQuery.value).map(entry => entry.model);
});
function onModelFilter(query: string) { modelQuery.value = query; }
function onModelVisibleChange(visible: boolean) { if (!visible) modelQuery.value = ""; }
watch(modelChoices, list => { if (!list.some(model => model.modelId === modelId.value)) modelId.value = list[0]?.modelId ?? ""; }, { immediate: true });

function failure(cause: unknown, fallback: string) {
  return axios.isAxiosError<{ message?: string }>(cause) ? cause.response?.data?.message || fallback : cause instanceof Error ? cause.message : fallback;
}
function assetUrl(id: string, download = false) {
  const query = new URLSearchParams({ projectId: projectId.value, id, ...(download ? { download: "1" } : {}) });
  return `/api/cloud/assets/read?${query}`;
}
// 普通媒体任务结果是素材数组，音乐任务是 { kind: "media", assets }。
function taskAssets(result: TaskView["result"]): GeneratedMedia[] {
  if (result?.code !== 200) return [];
  const data = result.data as GeneratedMedia[] | { kind?: string; assets?: GeneratedMedia[] } | null;
  return Array.isArray(data) ? data : data?.kind === "media" ? data.assets ?? [] : [];
}
function fromTask(task: TaskView): Item {
  return { kind: "task", requestId: task.requestId, prompt: task.prompt ?? "音乐生成", state: task.state, createdAt: task.createdAt, mediaType: task.mediaType, assets: taskAssets(task.result),
    message: task.result && task.result.code !== 200 ? task.result.message : undefined };
}
function fromChat(turn: ChatView): Item {
  return { kind: "chat", requestId: turn.requestId, prompt: turn.prompt, state: turn.state, createdAt: turn.createdAt, reply: turn.reply, message: turn.message, assets: [] };
}
function upsert(item: Item) {
  items.value = [...items.value.filter(entry => entry.requestId !== item.requestId), item].sort((left, right) => left.createdAt - right.createdAt);
}
let atBottom = true;
function syncTimelineBottom() {
  const element = timeline.value;
  if (element) element.scrollTop = element.scrollHeight;
}
function onTimelineScroll() {
  const element = timeline.value;
  if (element?.clientHeight) atBottom = element.scrollTop + element.clientHeight >= element.scrollHeight - 48;
}
function onViewportResize() {
  if (atBottom) syncTimelineBottom();
}
function onInputFocus() {
  if (isMobile || touchInput.value) { atBottom = true; syncTimelineBottom(); }
}
function onInputClick() {
  if ((isMobile || touchInput.value) && !keyboardOpen.value) { atBottom = true; syncTimelineBottom(); }
}
watch(keyboardOpen, open => {
  if (open && document.activeElement === input.value) { atBottom = true; syncTimelineBottom(); }
});
async function scrollToEnd() {
  atBottom = true;
  await nextTick();
  syncTimelineBottom();
}

async function load() {
  loading.value = true;
  error.value = "";
  try {
    const { data: session } = await axios.post<{ data: { projectId: string } }>("/api/cloud/lite/session");
    projectId.value = session.data.projectId;
    const params = { projectId: projectId.value, limit: 100 };
    const [chats, tasks, text, media] = await Promise.all([
      axios.get<{ data: ChatView[] }>("/api/cloud/chat/list", { params }),
      axios.get<{ data: TaskView[] }>("/api/cloud/tasks/list", { params }),
      axios.get<{ data: TextModel[] }>("/api/cloud/chat/models"),
      axios.get<{ data: MediaModel[] }>("/api/cloud/media/models"),
    ]);
    textModels.value = text.data.data;
    mediaModels.value = media.data.data;
    items.value = [...chats.data.data.map(fromChat), ...tasks.data.data.map(fromTask)].sort((left, right) => left.createdAt - right.createdAt);
    schedulePoll();
    void scrollToEnd();
  } catch (cause) {
    error.value = failure(cause, "Coda Cloud 暂时不可用，请稍后重试");
  } finally {
    loading.value = false;
  }
}

// 进行中的对话与任务每 3 秒查询一次，全部结束后停止。
let pollTimer: ReturnType<typeof setTimeout> | undefined;
let stopped = false;
const pending = (item: Item) => item.state === "queued" || item.state === "running";
function schedulePoll() {
  clearTimeout(pollTimer);
  if (!stopped && items.value.some(pending)) pollTimer = setTimeout(poll, 3000);
}
async function poll() {
  const params = { projectId: projectId.value };
  try {
    for (const item of items.value.filter(entry => pending(entry) && entry.kind === "chat")) {
      const { data } = await axios.get<{ data: ChatView }>("/api/cloud/chat/status", { params: { ...params, requestId: item.requestId } });
      upsert(fromChat(data.data));
    }
    const taskIds = items.value.filter(entry => pending(entry) && entry.kind === "task").map(entry => entry.requestId);
    if (taskIds.length) {
      const { data } = await axios.post<{ data: { taskId: string; state?: State; result?: TaskView["result"] }[] }>("/api/cloud/tasks/status", { ...params, requestIds: taskIds });
      for (const status of data.data) {
        const item = items.value.find(entry => entry.requestId === status.taskId);
        if (item && status.state) upsert({ ...item, state: status.state, assets: taskAssets(status.result), message: status.result && status.result.code !== 200 ? status.result.message : undefined });
      }
    }
    if (atBottom) void scrollToEnd();
  } catch { /* 临时失败下一轮再查，不重新提交 */ }
  schedulePoll();
}
onMounted(() => window.addEventListener("coda:viewport-resize", onViewportResize));
// 拖动分隔条改变分区高度时没有视口事件，时间线同样要贴住底部。
const pane = paneContext("bot");
watch(() => pane.size(), onViewportResize);
onBeforeUnmount(() => {
  stopped = true;
  clearTimeout(pollTimer);
  window.removeEventListener("coda:viewport-resize", onViewportResize);
});

// 音乐用简单模式；模型只支持自定义创作时，以描述作为风格、截取开头作为标题生成纯音乐。
function musicInput(model: MediaModel, text: string) {
  const custom = model.music?.simpleMode === false || model.music?.customOnly || (model.music?.sources?.max ?? 0) > 0;
  return custom
    ? { op: "generate", modelId: model.modelId, mode: "custom", title: text.slice(0, 40), style: text.slice(0, 1000), instrumental: true }
    : { op: "generate", modelId: model.modelId, mode: "simple", prompt: text };
}

async function send() {
  const text = prompt.value.trim();
  if (!text || !modelId.value || sending.value || chatRunning.value) return;
  sending.value = true;
  const requestId = crypto.randomUUID();
  try {
    if (mode.value === "chat") {
      const { data } = await axios.post<{ data: ChatView }>("/api/cloud/chat/send", { projectId: projectId.value, requestId, modelId: modelId.value, prompt: text });
      upsert(fromChat(data.data));
    } else {
      const model = mediaModels.value.find(item => item.modelId === modelId.value);
      if (!model) throw new Error("请选择模型");
      const body = mode.value === "music"
        ? { projectId: projectId.value, requestId, mediaType: "audio", kind: "music", modelId: model.modelId, input: musicInput(model, text) }
        : { projectId: projectId.value, requestId, mediaType: mode.value, modelId: model.modelId, input: { prompt: text } };
      const { data } = await axios.post<{ data: TaskView }>("/api/cloud/tasks/generate", body);
      upsert({ ...fromTask(data.data), mediaType: data.data.mediaType ?? (mode.value === "music" ? "audio" : mode.value), prompt: text });
    }
    prompt.value = "";
    await nextTick();
    fitInput();
    schedulePoll();
    void scrollToEnd();
  } catch (cause) {
    toast.error(failure(cause, "发送失败，请稍后重试"));
  } finally {
    sending.value = false;
  }
}

void load();
</script>

<style scoped lang="scss">
// 版式与桌面端 Coda 对话一致：820px 居中一栏，用户消息靠右气泡，回复平铺，底部一横条输入框。
.liteCoda {
  --heroSize: 116px;
  display: flex;
  flex-direction: column;
  box-sizing: border-box;
  width: 100%;
  height: 100%;
  min-height: 0;
  padding-top: var(--windowInsetTop);

  .timeline {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: var(--uiSpace16);
    align-self: center;
    box-sizing: border-box;
    width: min(100%, 820px);
    min-height: 0;
    margin: 0;
    padding: var(--uiSpace24) var(--uiSpace12);
    overflow-y: auto;
    scrollbar-width: none;
    list-style: none;
    font-size: var(--uiFontBody);

    &::-webkit-scrollbar { display: none; }

    .notice {
      margin: auto;
      color: var(--uiTextSecondary);
      text-align: center;

      &.intro {
        display: flex;
        flex-direction: column;
        align-items: center;
        gap: var(--uiSpace16);

        p { max-width: 420px; margin: 0; line-height: var(--uiLineBody); }
      }
    }

    .entry {
      display: grid;
      gap: var(--uiSpace12);
    }

    .chatEntry {
      display: flex;
      min-width: 0;

      .chatDetail {
        display: grid;
        gap: var(--uiSpace8);
        min-width: 0;
        margin: 0;
      }

      &.user {
        justify-content: flex-end;

        .chatDetail {
          max-width: 85%;
          padding: var(--uiSpace8) var(--uiSpace12);
          border-radius: var(--uiRadiusMd);
          background: var(--uiFillDefault);
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
          white-space: pre-wrap;
          overflow-wrap: anywhere;
        }
      }

      .replyText { margin: 0; line-height: var(--uiLineBody); white-space: pre-wrap; overflow-wrap: anywhere; }
      .status { margin: 0; color: var(--uiTextSecondary); font-size: var(--uiFontLabel); }
      &[data-state="failed"] .status, &[data-state="unknown"] .status { color: var(--uiDangerText); }

      .asset {
        display: grid;
        justify-items: start;
        gap: var(--uiSpace4);
        margin: 0;

        img, :deep(.cloudAssetImage), video { max-width: min(480px, 100%); border-radius: var(--uiRadiusMd); }
        audio { width: min(480px, 100%); }
        a {
          color: var(--uiTextPrimary);
          font-size: var(--uiFontCaption);
          text-decoration: underline;
          text-decoration-color: color-mix(in srgb, currentColor 35%, transparent);
          text-underline-offset: 3px;
        }
      }
    }
  }

  .composer {
    display: grid;
    gap: var(--uiSpace8);
    align-self: center;
    box-sizing: border-box;
    width: min(100%, 820px);
    padding: 0 var(--uiSpace12) var(--uiSpace8);

    .modeRow {
      display: flex;
      flex-wrap: wrap;
      gap: var(--uiSpace6);

      .modeChip {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        padding: var(--uiSpace4) var(--uiSpace12);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillSubtle);
        color: var(--uiTextSecondary);
        font: inherit;
        font-size: var(--uiFontLabel);
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
        &.on { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
        &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
        &:disabled { cursor: not-allowed; opacity: 0.6; }
      }
    }

    .inputBar {
      display: flex;
      align-items: flex-end;
      gap: var(--uiSpace8);
      padding: var(--uiSpace8);
      border-radius: var(--uiRadiusLg);
      background: var(--uiFillDefault);

      .modelSelect {
        flex-shrink: 0;
        width: 168px;

        :deep(.selectTrigger) { border-radius: var(--uiRadiusFull); background: var(--uiBgCanvas); box-shadow: none; }
      }

      .promptInput {
        flex: 1;
        min-width: 0;
        max-height: 192px;
        padding: 6px 0;
        border: 0;
        outline: none;
        resize: none;
        background: transparent;
        color: var(--uiTextPrimary);
        font: inherit;
        font-size: var(--uiFontBodySm);
        line-height: 20px;

        &::placeholder { color: var(--uiTextTertiary); }
      }

      .sendButton { flex-shrink: 0; }
    }
  }

  // 窄布局：不分屏时看视口，分屏时看分区宽度（codaPane 容器查询）。
  @media (max-width: 760px) {
    :where(:root:not(.moduleSplit)) & {
      --heroSize: 90px;

      .composer .inputBar .modelSelect { width: 120px; }
    }
  }

  @container codaPane (max-width: 760px) {
    --heroSize: 90px;

    .composer .inputBar .modelSelect { width: 120px; }
  }
}
</style>
