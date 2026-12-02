<template>
  <div class="ffmpegPanel" :aria-busy="loading">
    <div class="settingRow">
      <div class="settingRowText">
        <span class="settingRowTitle">环境状态</span>
        <span v-if="status" class="settingRowDesc">版本 {{ status.version }} · {{ status.platform }} / {{ status.arch }} · {{ status.target }}</span>
        <code v-if="status?.directory" class="settingRowDesc toolPath">{{ status.directory }}</code>
      </div>
      <div class="settingRowControl">
        <span class="statusBadge" :data-tone="statusError ? 'danger' : busy || loading ? 'info' : ready ? 'success' : 'warning'">
          {{ statusError ? '检测失败' : busy ? phaseLabels[download.phase] : loading ? '检测中' : ready ? '已就绪' : '待配置' }}
        </span>
        <actionButton variant="secondary" size="medium" compactTouch :loading="loading" :disabled="saving || submitting" @click="refreshStatus">
          <icon-refresh v-if="!loading" :size="16" aria-hidden="true" />
          <span>重新检测</span>
        </actionButton>
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <span class="settingRowTitle">下载线路</span>
        <span class="settingRowDesc">
          <template v-if="status">{{ availableSourceCount }} 条可用线路。</template>
          <template v-if="selectedSource">
            下载较慢时，可取消后切换线路。
            <a class="sourceLink" :href="selectedSource.homepage" target="_blank" rel="noopener noreferrer">
              来源网站
              <icon-external-link :size="12" aria-hidden="true" />
            </a>
          </template>
        </span>
      </div>
      <div class="settingRowControl downloadActions">
        <selectBox
          :modelValue="config.source"
          class="sourceSelect"
          :disabled="!status || loading || saving || busy || submitting"
          filterable
          placeholder="选择下载线路"
          aria-label="FFmpeg 下载源"
          @change="source => updateConfig({ source: String(source) })">
          <selectGroup v-for="group in sourceGroups" :key="group.label" :label="group.label">
            <selectOption v-for="source in group.sources" :key="source.id" :label="source.label" :value="source.id">
              <span class="sourceOption">
                <span class="sourceLabel" :title="source.label">{{ source.label }}</span>
                <span class="sourceDescription" :title="source.description">{{ source.description }}</span>
              </span>
            </selectOption>
          </selectGroup>
        </selectBox>
        <actionButton :variant="!ready && !downloaded ? 'brand' : 'secondary'" size="medium" compactTouch :loading="submitting || busy" :disabled="!canDownload" @click="submitDownload('download')">
          <icon-download v-if="!(submitting || busy)" :size="16" aria-hidden="true" />
          <span>{{ busy ? phaseLabels[download.phase] : download.phase === 'error' ? '重试安装' : downloaded || download.phase === 'completed' ? '重新安装' : '下载并安装' }}</span>
        </actionButton>
        <actionButton v-if="busy && download.phase !== 'installing'" variant="secondary" size="medium" compactTouch :disabled="submitting" @click="submitDownload('cancel')">取消</actionButton>
      </div>
    </div>

    <div v-if="download.phase !== 'idle'" class="downloadProgress" aria-live="polite">
      <div class="progressHeader">
        <span>{{ phaseLabels[download.phase] }}<template v-if="busy && download.file && download.phase !== 'installing'"> · 组件 {{ download.file === 'ffprobe' ? '2' : '1' }}/2</template></span>
        <span v-if="download.received || download.total">{{ formatBytes(download.received) }}{{ download.total ? ` / ${formatBytes(download.total)}` : '' }}</span>
      </div>
      <progressBar
        :percentage="busy && !download.total ? 50 : percentage"
        :showText="!busy || !!download.total"
        :indeterminate="busy && !download.total"
        :status="download.phase === 'error' ? 'exception' : download.phase === 'completed' ? 'success' : undefined"
        aria-label="FFmpeg 下载进度" />
    </div>

    <inlineAlert v-if="statusError" :title="statusError" type="error" showIcon />
    <inlineAlert v-if="status && !status.supported" :title="isMobile && !isRemoteMobile ? '移动端暂不提供 FFmpeg 下载，未配置 FFmpeg 时无法执行依赖它的音视频处理。' : '当前平台暂不提供下载，请在高级设置中使用系统安装版。'" type="warning" showIcon />
    <inlineAlert v-if="config.mode === 'system'" title="当前使用系统安装版，可在高级设置中切换。" type="info" showIcon />
    <inlineAlert v-if="operationError || download.error" :title="operationError || download.error" type="error" showIcon />

    <disclosureSection class="advancedSettings" title="高级设置" borderless>
      <div class="settingRow">
        <div class="settingRowText">
          <span class="settingRowTitle">运行方式</span>
          <span class="settingRowDesc">{{ modeDescriptions[config.mode] }}</span>
        </div>
        <div class="settingRowControl">
          <selectBox class="modeSelect" :modelValue="config.mode" :disabled="loading || saving || busy || submitting" aria-label="FFmpeg 运行方式" @change="mode => updateConfig({ mode: mode as FfmpegConfig['mode'] })">
            <selectOption label="自动选择" value="auto" />
            <selectOption label="使用下载版" value="download" />
            <selectOption label="使用系统安装版" value="system" />
          </selectBox>
        </div>
      </div>
      <template v-if="status">
        <div v-for="name in toolNames" :key="name" class="settingRow">
          <div class="settingRowText">
            <span class="settingRowTitle">{{ name }}</span>
            <span v-if="status.tools[name].version" class="settingRowDesc">{{ status.tools[name].version }}</span>
            <code v-if="status.tools[name].path" class="settingRowDesc toolPath">{{ status.tools[name].path }}</code>
            <span v-if="status.tools[name].error" class="settingRowDesc toolError">{{ status.tools[name].error }}</span>
          </div>
          <div class="settingRowControl">
            <span class="settingTag">
              {{ status.tools[name].version ? (status.tools[name].origin === 'download' ? '下载版' : '系统安装版') : '不可用' }}
            </span>
          </div>
        </div>
      </template>
    </disclosureSection>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import axios from "axios";
import { toast } from "@/components/ui/toast";
import { isMobile, isRemoteMobile } from "@/lib/platform";
import { IconDownload, IconExternalLink, IconRefresh } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import disclosureSection from "@/components/ui/disclosureSection.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import progressBar from "@/components/ui/progressBar.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectGroup from "@/components/ui/selectGroup.vue";
import selectOption from "@/components/ui/selectOption.vue";
import { saveSettings, settings } from "@/stores/settings";

type FfmpegConfig = { mode: "auto" | "download" | "system"; source: string };
type DownloadState = { phase: "idle" | "downloading" | "verifying" | "installing" | "completed" | "error" | "cancelled"; file?: string; received: number; total?: number; error?: string };
type ToolStatus = { path: string | null; version: string | null; error: string | null; origin: "download" | "system" | null };
type FfmpegStatus = {
  platform: string; arch: string; target: string; supported: boolean; directory: string; version: string;
  sources: { id: FfmpegConfig["source"]; label: string; description: string; available: boolean; homepage: string }[];
  config: FfmpegConfig; tools: { ffmpeg: ToolStatus; ffprobe: ToolStatus }; download: DownloadState;
};

const props = withDefaults(defineProps<{ visible?: boolean; downloadOnOpen?: boolean }>(), { visible: true, downloadOnOpen: false });
const headers = { "x-coda-workspace": "1" };
const toolNames = ["ffmpeg", "ffprobe"] as const;
const modeDescriptions = {
  auto: "优先使用已下载的版本；未下载时，从当前 Coda Bot 服务的系统 PATH 查找。",
  download: "仅使用此页面下载的版本。",
  system: "仅从当前 Coda Bot 服务的系统 PATH 查找 FFmpeg 与 ffprobe。",
};
const phaseLabels = { idle: "等待下载", downloading: "正在下载", verifying: "正在校验", installing: "正在安装", completed: "下载完成", error: "下载失败", cancelled: "已取消" };
const config = computed<FfmpegConfig>(() => {
  const raw = settings.value.ffmpeg;
  const value = raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Partial<FfmpegConfig> : {};
  return {
    mode: value.mode === "download" || value.mode === "system" ? value.mode : "auto",
    source: [value.source, status.value?.config.source].find(id => status.value?.sources.some(source => source.id === id && source.available))
      ?? status.value?.sources.find(source => source.available)?.id ?? "",
  };
});
const status = ref<FfmpegStatus>();
const ready = computed(() => toolNames.every(name => !!status.value?.tools[name].version));
const downloaded = computed(() => toolNames.some(name => status.value?.tools[name].origin === "download"));
const selectedSource = computed(() => status.value?.sources.find(source => source.id === config.value.source));
const availableSourceCount = computed(() => status.value?.sources.filter(source => source.available).length ?? 0);
const sourceGroups = computed(() => {
  const sources = status.value?.sources ?? [];
  return [
    { label: "常用线路", sources: sources.filter(source => source.available && ["npmmirror", "github"].includes(source.id)) },
    { label: "更多加速线路", sources: sources.filter(source => source.available && !["npmmirror", "github"].includes(source.id)) },
  ].filter(group => group.sources.length);
});
const download = ref<DownloadState>({ phase: "idle", received: 0 });
const statusError = ref("");
const operationError = ref("");
const loading = ref(false);
const saving = ref(false);
const submitting = ref(false);
const busy = computed(() => ["downloading", "verifying", "installing"].includes(download.value.phase));
const canDownload = computed(() => status.value?.supported && status.value.sources.some(source => source.id === config.value.source && source.available) && !loading.value && !saving.value && !busy.value && !submitting.value);
const percentage = computed(() => download.value.phase === "completed" ? 100 : download.value.total ? Math.min(100, Math.round(download.value.received / download.value.total * 100)) : 0);
let timer: ReturnType<typeof setTimeout> | undefined;
let readController = new AbortController();

function errorMessage(error: unknown) {
  return axios.isAxiosError<{ message?: string }>(error) ? error.response?.data?.message || error.message : error instanceof Error ? error.message : "操作失败";
}

function formatBytes(bytes: number) {
  return bytes >= 1024 * 1024 ? `${(bytes / 1024 / 1024).toFixed(1)} MB` : `${(bytes / 1024).toFixed(1)} KB`;
}

function stopReading() {
  clearTimeout(timer);
  readController.abort();
}

function pollProgress() {
  clearTimeout(timer);
  if (!props.visible || readController.signal.aborted || !busy.value) return;
  const signal = readController.signal;
  timer = setTimeout(async () => {
    try {
      const { data } = await axios.get<{ code: number; data: DownloadState; message?: string }>("/api/ffmpeg/progress", { headers, signal });
      if (signal.aborted) return;
      if (data.code !== 200) throw new Error(data.message || "读取下载进度失败");
      download.value = data.data;
      if (busy.value) pollProgress();
      else await refreshStatus();
    } catch (error) {
      if (!signal.aborted) operationError.value = `${errorMessage(error)}，请刷新查看下载状态。`;
    }
  }, 1000);
}

async function refreshStatus() {
  stopReading();
  readController = new AbortController();
  const signal = readController.signal;
  loading.value = true;
  statusError.value = "";
  operationError.value = "";
  try {
    const { data } = await axios.get<{ code: number; data: FfmpegStatus; message?: string }>("/api/ffmpeg/status", { headers, signal });
    if (signal.aborted) return;
    if (data.code !== 200) throw new Error(data.message || "读取 FFmpeg 状态失败");
    status.value = data.data;
    download.value = data.data.download;
    pollProgress();
    return true;
  } catch (error) {
    if (!signal.aborted) statusError.value = errorMessage(error);
    return false;
  } finally {
    if (!signal.aborted) loading.value = false;
  }
}

async function updateConfig(patch: Partial<FfmpegConfig>) {
  saving.value = true;
  try {
    await saveSettings(current => {
      const value = current.ffmpeg;
      return { ffmpeg: { ...(value && typeof value === "object" && !Array.isArray(value) ? value : {}), ...patch } };
    });
    return props.visible && !readController.signal.aborted ? await refreshStatus() : false;
  } catch (error) {
    toast.error(errorMessage(error));
    return false;
  } finally {
    saving.value = false;
  }
}

async function submitDownload(action: "download" | "cancel") {
  if (submitting.value || action === "download" && !canDownload.value) return;
  stopReading();
  readController = new AbortController();
  submitting.value = true;
  operationError.value = "";
  try {
    const { data } = await axios.post<{ code: number; data: DownloadState; message?: string }>(`/api/ffmpeg/${action}`, action === "download" ? { source: config.value.source } : {}, { headers });
    if (data.code !== 200) throw new Error(data.message || "操作失败");
    download.value = data.data;
    if (props.visible && !readController.signal.aborted) {
      if (busy.value) pollProgress();
      else await refreshStatus();
    }
  } catch (error) {
    const message = errorMessage(error);
    if (props.visible && !readController.signal.aborted) await refreshStatus();
    operationError.value = message;
  } finally {
    submitting.value = false;
  }
}

watch(() => props.visible, async visible => {
  if (!visible) return stopReading();
  if (!await refreshStatus() || !props.downloadOnOpen || status.value?.tools.ffmpeg.version) return;
  if (config.value.mode === "system" && !await updateConfig({ mode: "auto" })) return;
  if (props.visible && !readController.signal.aborted && !status.value?.tools.ffmpeg.version && !busy.value) await submitDownload("download");
}, { immediate: true });
onBeforeUnmount(stopReading);
</script>

<style lang="scss" scoped>
.sourceOption {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  justify-content: space-between;
  gap: var(--uiSpace4) var(--uiSpace12);
  white-space: normal;

  .sourceLabel {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .sourceDescription {
    min-width: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    font-weight: 400;
    line-height: var(--uiLineLabel);
    overflow-wrap: anywhere;
  }
}

.ffmpegPanel {
  min-width: 0;

  .statusBadge {
    display: inline-flex;
    align-items: center;
    padding: var(--uiSpace2) var(--uiSpace8);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    font-weight: 500;
    line-height: var(--uiLineCaption);
    white-space: nowrap;

    &[data-tone="success"] {
      background: var(--uiSuccessTint);
      color: var(--uiSuccessText);
    }

    &[data-tone="warning"] {
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
    }

    &[data-tone="danger"] {
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }

    &[data-tone="info"] {
      background: var(--uiInfoTint);
      color: var(--uiInfoText);
    }
  }

  .sourceLink {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace2);
    padding-inline: var(--uiSpace2);
    border-radius: var(--uiRadiusSm);
    color: var(--uiBrandText);
    text-decoration: none;

    &:hover {
      text-decoration: underline;
    }

    &:focus-visible {
      outline: 0;
      background: var(--uiBrandTintStrong);
      text-decoration: underline;
    }
  }

  .downloadActions {
    flex: 1 1 260px;

    .sourceSelect {
      flex: 1 1 180px;
      min-width: 0;
    }
  }

  .modeSelect {
    width: 180px;
    max-width: 100%;
  }

  .toolPath {
    font-family: var(--uiFontMono);
    overflow-wrap: anywhere;
    user-select: text;
  }

  .toolError {
    color: var(--uiDangerText);
  }

  .downloadProgress {
    margin: var(--uiSpace8) 0 var(--uiSpace12);

    .progressHeader {
      display: flex;
      align-items: center;
      justify-content: space-between;
      flex-wrap: wrap;
      gap: var(--uiSpace8);
      margin-bottom: var(--uiSpace8);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
    }
  }

  .advancedSettings {
    margin-top: var(--uiSpace4);
  }

  .inlineAlert {
    margin: var(--uiSpace12) 0;
  }
}
</style>
