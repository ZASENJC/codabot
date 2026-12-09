<template>
  <modalDialog v-model="visible" class="workDialog" width="520px" alignCenter destroyOnClose>
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="info"><icon-movie aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">FFmpeg</span>
    </template>
    <inlineAlert class="installationHint" title="安装完成后，请重新发起刚才的操作。" type="info" showIcon />
    <ffmpeg v-if="visible" :downloadOnOpen="true" />
  </modalDialog>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from "vue";
import { IconMovie } from "@tabler/icons-vue";
import { isMobile, isRemoteMobile } from "@/lib/platform";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { toast } from "@/components/ui/toast";
import { settings } from "@/stores/settings";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import ffmpeg from "./panels/pluginMarket/ffmpeg.vue";

type FfmpegToolEntry = { version?: string | null };
type FfmpegStatusPayload = { code?: number; data?: { tools?: { ffmpeg?: FfmpegToolEntry; ffprobe?: FfmpegToolEntry } } };

const visible = ref(false);
let pending = false;
let disposed = false;
let events: EventSource | undefined;
let probeController: AbortController | undefined;

function closeStream() {
  events?.close();
  events = undefined;
}

function openStream() {
  if (disposed || events) return;
  const source = new EventSource("/api/ffmpeg/events");
  events = source;
  source.onmessage = async event => {
    let data: { type?: string };
    try { data = JSON.parse(event.data); }
    catch { return; }
    if (data?.type !== "required" || pending || visible.value) return;
    if (isMobile && !isRemoteMobile) {
      toast.warning("未检测到可用 FFmpeg，当前移动端版本暂不支持在应用内安装，这项音视频处理无法继续。");
      return;
    }
    pending = true;
    try {
      await confirmDialog.confirm("当前操作需要 FFmpeg，但尚未检测到可用版本。是否下载并安装？", "需要 FFmpeg", {
        confirmButtonText: "下载并安装", cancelButtonText: "暂不下载", closeOnClickModal: false,
      });
      if (events === source && source.readyState !== EventSource.CLOSED) visible.value = true;
    } catch {
      // 用户取消后保留当前操作的失败结果，不自动重新生成媒体。
    } finally {
      pending = false;
    }
  };
}

// FFmpeg 与 ffprobe 均已就绪时不再常驻打开 `/api/ffmpeg/events`，释放同源 HTTP/1.1 连接池槽位。
async function syncEventStream() {
  probeController?.abort();
  const controller = new AbortController();
  probeController = controller;
  try {
    const response = await fetch("/api/ffmpeg/status", { headers: { "x-coda-workspace": "1" }, signal: controller.signal });
    if (controller.signal.aborted || disposed) return;
    if (!response.ok) {
      openStream();
      return;
    }
    const payload = await response.json().catch(() => null) as FfmpegStatusPayload | null;
    if (controller.signal.aborted || disposed) return;
    const ready = Boolean(payload?.code === 200 && payload.data?.tools?.ffmpeg?.version && payload.data?.tools?.ffprobe?.version);
    if (ready) closeStream();
    else openStream();
  } catch {
    if (!controller.signal.aborted && !disposed) openStream();
  }
}

watch(visible, (open, prev) => {
  if (prev && !open) void syncEventStream();
});

watch(() => {
  const raw = settings.value.ffmpeg;
  return raw && typeof raw === "object" && !Array.isArray(raw) ? (raw as { mode?: string }).mode ?? "auto" : "auto";
}, () => {
  void syncEventStream();
}, { immediate: true });

onBeforeUnmount(() => {
  disposed = true;
  probeController?.abort();
  closeStream();
});
</script>

<style lang="scss" scoped>
.installationHint { margin-bottom: var(--uiSpace12); }
</style>
