<template>
  <section class="musicSources">
    <p v-if="capabilities?.sources.max && !features.sourceUpload && !features.workSources" class="sourceHint" role="status">当前账号或模型服务暂未开放来源音频上传。</p>
    <div v-if="features.sourceUpload || features.workSources || features.bilibiliAudio" class="sourceToolbar">
      <label v-if="features.sourceUpload" class="sourceActionBtn" :class="{ disabled: disabled || busy }">
        <span>上传音频</span>
        <input type="file" accept="audio/mpeg,audio/wav,audio/flac,audio/mp4,audio/aac,audio/ogg,audio/opus,.mp3,.wav,.flac,.m4a,.aac,.ogg,.opus" hidden :disabled="disabled || busy" @change="uploadFile" />
      </label>
      <button v-if="features.workSources" type="button" class="sourceActionBtn" :disabled="disabled || busy" @click="loadWorks">读取本人作品</button>
      <div v-if="features.bilibiliAudio" class="bilibiliInline">
        <input v-model="bilibiliInput" placeholder="输入 B 站链接或 BV 号…" aria-label="B站链接或视频编号" :disabled="disabled || busy" />
        <button type="button" class="sourceActionBtn" :disabled="disabled || busy || !bilibiliInput.trim()" @click="resolve">解析</button>
      </div>
    </div>
    <div v-if="features.bilibiliAudio && video" class="sourceItemRow">
      <span class="sourceItemText">{{ video.title }}（{{ video.id }}，第 {{ video.page }} 页，{{ video.durationSeconds }} 秒）</span>
      <div class="sourceItemActions">
        <button type="button" class="primaryMiniBtn" :disabled="disabled || busy" @click="extract">确认提取</button>
      </div>
    </div>
    <div v-if="features.sourceUpload && uploads.length" class="sourceList">
      <div v-for="item in uploads" :key="item.requestId" class="sourceItemRow">
        <span class="sourceItemText">
          <strong>{{ item.name || item.requestId }}</strong>
          <span class="sourceMeta">{{ stateLabel(item.state) }}</span>
          <span v-if="item.expiresAt" class="sourceMeta">有效期至 {{ new Date(item.expiresAt).toLocaleString() }}</span>
          <span v-if="item.error" class="sourceErrorInline">{{ item.error }}</span>
        </span>
        <div class="sourceItemActions">
          <button type="button" :disabled="disabled || busy" @click="query(item.requestId)">查询原上传</button>
          <button v-if="features.bilibiliAudio && item.bilibili && item.state === 'unknown'" type="button" :disabled="disabled || busy" @click="continueExtract(item)">继续原提取</button>
          <button v-if="item.state === 'awaiting_content'" type="button" :disabled="disabled || busy" @click="continueUpload(item.requestId)">继续上传</button>
          <button v-if="item.state === 'ready' && item.uploadId" type="button" class="primaryMiniBtn" :disabled="disabled || busy" @click="select({ kind: 'upload', uploadId: item.uploadId })">选择</button>
          <button type="button" class="dangerMiniBtn" :disabled="disabled || busy" @click="remove(item.requestId)">
            <icon-trash :size="12" aria-hidden="true" />
            <span>删除上传</span>
          </button>
        </div>
      </div>
    </div>
    <div v-if="features.workSources && works.length" class="sourceList">
      <div v-for="work in works" :key="`${work.taskId}:${work.clip}`" class="sourceItemRow">
        <span class="sourceItemText">{{ work.title || work.taskId }}</span>
        <div class="sourceItemActions">
          <button type="button" class="primaryMiniBtn" :disabled="disabled || busy" @click="select({ kind: 'work', taskId: work.taskId, clip: work.clip })">选择</button>
        </div>
      </div>
    </div>
    <div v-if="sources.length" class="selectedSourceList">
      <div v-for="(source, index) in sources" :key="index" class="selectedSourceChip">
        <span>{{ sourceLabel(source) }}</span>
        <button type="button" :disabled="disabled || busy" @click="emit('update:sources', sources.filter((_, i) => i !== index))">移除选择</button>
      </div>
    </div>
    <p v-if="error" class="sourceErrorBox" role="alert">{{ error }}</p>
  </section>
</template>
<script setup lang="ts">
import { onScopeDispose, ref, watch } from "vue";
import { IconTrash } from "@tabler/icons-vue";
import type { MusicSource, MusicModelCapabilities } from "@coda/music";

type MusicUpload = { name?: string; requestId: string; uploadId?: string; state: "unknown" | "awaiting_content" | "processing" | "ready" | "failed" | "deleted" | "expired"; bytes: number; mimeType?: string; durationMs?: number; expiresAt?: number; error?: string };
type UploadRecord = MusicUpload & { bilibili?: { id: string; page: number } };
type Work = { taskId: string; clip: number; title?: string };
type Video = { id: string; page: number; title: string; durationSeconds: number };
const props = defineProps<{ sources: MusicSource[]; capabilities?: MusicModelCapabilities; disabled?: boolean; features: { bilibiliAudio: boolean; sourceUpload: boolean; workSources: boolean }; contextKey: string; request: (action: string, input?: Record<string, unknown>) => Promise<unknown>; upload: (file: File, requestId: string) => Promise<MusicUpload> }>();
const emit = defineEmits<{ "update:sources": [value: MusicSource[]] }>();
const uploads = ref<UploadRecord[]>([]);
const works = ref<Work[]>([]);
const video = ref<Video>();
const bilibiliInput = ref("");
const error = ref("");
const busy = ref(false);
let revision = 0;
function storageKey() { return `coda.musicUploads:${props.contextKey}`; }
function save() { localStorage.setItem(storageKey(), JSON.stringify(uploads.value)); }
watch(() => props.contextKey, () => {
  revision++; busy.value = false; works.value = []; video.value = undefined; error.value = "";
  try {
    const value = JSON.parse(localStorage.getItem(storageKey()) || "[]");
    uploads.value = Array.isArray(value) ? value.filter(item => item && typeof item.requestId === "string").map(item => {
      const source = item.bilibili;
      if (source && (typeof source.id !== "string" || source.id.length < 1 || source.id.length > 22 || !Number.isInteger(source.page) || source.page < 1 || source.page > 1000)) {
        const { bilibili: _bilibili, ...rest } = item;
        return rest;
      }
      return item;
    }) : [];
  } catch { uploads.value = []; }
}, { immediate: true, flush: "sync" });
onScopeDispose(() => { revision++; });
async function run(fn: (current: () => boolean) => Promise<void>) {
  if (busy.value || props.disabled) return;
  const currentRevision = revision;
  const current = () => revision === currentRevision;
  busy.value = true; error.value = "";
  try { await fn(current); } catch (cause) { if (current()) error.value = cause instanceof Error ? cause.message : String(cause); }
  finally { if (current()) busy.value = false; }
}
const maxSourceUploadBytes = 20 * 1024 * 1024;
const maxSourceUploadSeconds = 600;
function stateLabel(state: MusicUpload["state"]) {
  return ({ unknown: "待确认", awaiting_content: "待上传", processing: "处理中", ready: "已就绪", failed: "失败", deleted: "已删除", expired: "已过期" })[state] ?? state;
}
function sourceLabel(source: MusicSource) {
  if (source.kind !== "upload") return `${source.taskId} / ${source.clip}`;
  return uploads.value.find(item => item.uploadId === source.uploadId)?.name || source.uploadId;
}
async function checkLocalAudioFile(file: File): Promise<void> {
  if (!file.size) throw new Error("不能上传空音频文件");
  if (file.size > maxSourceUploadBytes) throw new Error("来源音频大小不能超过 20 MiB");
  const objectUrl = URL.createObjectURL(file);
  try {
    const seconds = await new Promise<number | undefined>(resolve => {
      const audio = document.createElement("audio");
      const finish = (value?: number) => {
        clearTimeout(timer);
        audio.onloadedmetadata = null;
        audio.onerror = null;
        audio.removeAttribute("src");
        audio.load();
        resolve(value);
      };
      const timer = setTimeout(() => finish(undefined), 5000);
      audio.preload = "metadata";
      audio.onloadedmetadata = () => finish(Number.isFinite(audio.duration) && audio.duration > 0 ? audio.duration : undefined);
      audio.onerror = () => finish(undefined);
      audio.src = objectUrl;
    });
    if (seconds !== undefined && seconds > maxSourceUploadSeconds) {
      throw new Error("来源音频时长不能超过 600 秒（10 分钟）");
    }
  } finally {
    URL.revokeObjectURL(objectUrl);
  }
}
function update(item: UploadRecord) { const previous = uploads.value.find(row => row.requestId === item.requestId); uploads.value = [...uploads.value.filter(row => row.requestId !== item.requestId), { ...item, bilibili: item.bilibili ?? previous?.bilibili }]; save(); }
function select(source: MusicSource) {
  const cap = props.capabilities?.sources;
  if (!cap || (source.kind === "upload" ? !cap.upload : !cap.work)) { error.value = source.kind === "work" ? "当前通道不支持历史作品引用" : "当前模型暂不支持上传音频来源"; return; }
  if (props.sources.some(item => item.kind !== source.kind)) { error.value = "不能混合不同类型的来源音频"; return; }
  if (props.sources.length >= cap.max) { error.value = `来源数量已达当前模型上限（最多 ${cap.max} 份）`; return; }
  if (props.sources.some(item => JSON.stringify(item) === JSON.stringify(source))) { error.value = "来源已选择"; return; }
  emit("update:sources", [...props.sources, source]);
}
function uploadFile(event: Event) { const input = event.target as HTMLInputElement; const file = input.files?.[0]; input.value = ""; if (!file) return; void run(async current => { await checkLocalAudioFile(file); if (!current()) return; const requestId = crypto.randomUUID(); update({ requestId, name: file.name, state: "unknown", bytes: file.size }); const item = await props.upload(file, requestId); if (!current()) return; update(item); if (item.state === "awaiting_content") { const result = await props.request("uploads/content", { requestId }) as MusicUpload; if (current()) update(result); } }); }
function query(requestId: string) { void run(async current => { const result = await props.request("uploads/status", { requestId }) as MusicUpload; if (current()) update(result); }); }
function continueUpload(requestId: string) { void run(async current => { const result = await props.request("uploads/content", { requestId }) as MusicUpload; if (current()) update(result); }); }
function remove(requestId: string) { void run(async current => { const result = await props.request("uploads/remove", { requestId }) as MusicUpload; if (!current()) return; update(result); if (result.state === "deleted" && result.uploadId) emit("update:sources", props.sources.filter(source => source.kind !== "upload" || source.uploadId !== result.uploadId)); }); }
function loadWorks() { void run(async current => { const result = await props.request("works") as { works: Work[] }; if (current()) works.value = Array.isArray(result?.works) ? result.works : []; }); }
function resolve() { void run(async current => { const result = await props.request("bilibili/resolve", { input: bilibiliInput.value }) as Video; if (current()) video.value = result; }); }
function extract() { void run(async current => { if (!video.value) return; const requestId = crypto.randomUUID(); const bilibili = { id: video.value.id, page: video.value.page }; update({ requestId, name: video.value.title, state: "unknown", bytes: 0, bilibili }); const result = await props.request("bilibili/extract", { requestId, ...bilibili }) as MusicUpload; if (current()) update(result); }); }
function continueExtract(item: UploadRecord) { void run(async current => { if (!item.bilibili || item.state !== "unknown") return; const result = await props.request("bilibili/extract", { requestId: item.requestId, ...item.bilibili }) as MusicUpload; if (current()) update(result); }); }
watch(bilibiliInput, () => { video.value = undefined; });
</script>
<style scoped lang="scss">
.musicSources {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  font-size: var(--uiFontLabel);

  button,
  input {
    font: inherit;
  }

  .sourceHint {
    margin: 0;
    color: var(--uiTextSecondary);
  }

  .sourceToolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
  }

  .sourceActionBtn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    height: 30px;
    padding: 0 12px;
    border: 0;
    border-radius: var(--uiRadiusFull);
    color: var(--uiTextPrimary);
    background: var(--uiFillDefault);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    user-select: none;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover:not(:disabled):not(.disabled) {
      background: var(--uiFillStrong);
    }

    &:focus-visible:not(:disabled):not(.disabled) {
      outline: none;
      background: var(--uiBrandContainer);
    }

    &:disabled,
    &.disabled {
      cursor: not-allowed;
      opacity: 0.4;
    }
  }

  .bilibiliInline {
    display: flex;
    flex: 1 1 220px;
    align-items: center;
    gap: var(--uiSpace6);
    min-width: 0;

    input {
      flex: 1;
      min-width: 0;
      height: 30px;
      padding: 0 12px;
      border: 0;
      border-radius: var(--uiRadiusControl);
      color: var(--uiTextPrimary);
      background: var(--uiFillDefault);
      caret-color: var(--uiBrand);
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

      &::placeholder {
        color: var(--uiTextTertiary);
      }

      &:hover:not(:disabled) {
        background: var(--uiFillStrong);
      }

      &:focus,
      &:focus-visible {
        outline: none;
        background: var(--uiBgElevated);
        box-shadow: none;
      }
    }
  }

  .sourceList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
  }

  .sourceItemRow {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    padding: 8px 10px;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .sourceItemText {
      display: inline-flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace6);
      flex: 1;
      min-width: 0;
      overflow-wrap: anywhere;

      strong {
        font-weight: 500;
      }

      .sourceMeta {
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
      }

      .sourceErrorInline {
        color: var(--uiDangerText);
        font-size: var(--uiFontCaption);
      }
    }

    .sourceItemActions {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace4);

      button {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        height: 24px;
        padding: 0 10px;
        border: 0;
        border-radius: var(--uiRadiusFull);
        color: var(--uiTextSecondary);
        background: var(--uiFillDefault);
        font-size: var(--uiFontCaption);
        font-weight: 500;
        white-space: nowrap;
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover:not(:disabled) {
          color: var(--uiTextPrimary);
          background: var(--uiFillStrong);
        }

        &:focus-visible:not(:disabled) {
          outline: none;
          background: var(--uiBrandContainer);
          color: var(--uiTextPrimary);
        }

        &.primaryMiniBtn {
          color: var(--uiTextOnInk);
          background: var(--uiInkFill);

          &:hover:not(:disabled) {
            color: var(--uiTextOnInk);
            background: color-mix(in srgb, var(--uiInkFill) 92%, var(--uiTextOnInk));
          }

          &:active:not(:disabled),
          &:focus-visible:not(:disabled) {
            color: var(--uiTextOnInk);
            background: var(--uiInkFillPressed);
          }
        }

        &.dangerMiniBtn {
          color: var(--uiDangerText);
          background: var(--uiDangerTint);

          svg {
            color: var(--uiDangerIcon);
          }

          &:hover:not(:disabled),
          &:focus-visible:not(:disabled) {
            color: var(--uiDangerText);
            background: var(--uiDangerTintHover);
          }
        }

        &:disabled {
          cursor: not-allowed;
          opacity: 0.4;
        }
      }
    }
  }

  .selectedSourceList {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace6);
  }

  .selectedSourceChip {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace8);
    padding: 4px 6px 4px 10px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrandTint);
    color: var(--uiBrandText);
    font-size: var(--uiFontCaption);
    font-weight: 500;

    button {
      padding: 2px 8px;
      border: 0;
      border-radius: var(--uiRadiusFull);
      color: var(--uiBrandText);
      background: var(--uiBgElevated);
      font-size: var(--uiFontCaption);
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:focus-visible:not(:disabled) {
        outline: none;
        background: var(--uiBrandContainer);
      }

      &:disabled {
        cursor: not-allowed;
        opacity: 0.4;
      }
    }
  }

  .sourceErrorBox {
    margin: 0;
    padding: 6px 10px;
    border-radius: var(--uiRadiusSm);
    color: var(--uiDangerText);
    background: var(--uiDangerTint);
  }
}
</style>
