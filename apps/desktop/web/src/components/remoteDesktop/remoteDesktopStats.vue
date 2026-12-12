<template>
  <aside class="statsPanel" role="region" aria-label="远程桌面连接统计">
    <div class="statsHeader">
      <div class="statsTitleGroup">
        <icon-activity class="statsIcon" :size="16" aria-hidden="true" />
        <span class="statsTitle">连接统计</span>
      </div>
      <actionButton iconOnly size="compact" aria-label="关闭统计浮层" title="关闭统计浮层" @click="emit('close')">
        <icon-x :size="14" aria-hidden="true" />
      </actionButton>
    </div>

    <dl class="statsGrid">
      <div class="statsItem">
        <dt>媒体路径</dt>
        <dd>{{ formatMediaPathLabel(stats.mediaPath) }}</dd>
      </div>
      <div class="statsItem">
        <dt>视频编码</dt>
        <dd>{{ encoderLabel }}</dd>
      </div>
      <div v-if="stats.codec" class="statsItem">
        <dt>视频格式</dt>
        <dd>{{ stats.codec }}</dd>
      </div>
      <div v-if="stats.gpuInput !== null" class="statsItem">
        <dt>帧传递</dt>
        <dd>{{ stats.gpuInput ? "原生表面 · 无 CPU 回读" : "CPU 像素缓冲" }}</dd>
      </div>
      <div class="statsItem">
        <dt>采集方式</dt>
        <dd>{{ stats.captureBackend || "—" }}</dd>
      </div>
      <div class="statsItem">
        <dt>画面分辨率</dt>
        <dd class="numeric">{{ resolutionLabel }}</dd>
      </div>
      <div class="statsItem">
        <dt>上屏帧率</dt>
        <dd class="numeric">{{ formatFps(stats.displayFps) }}</dd>
      </div>
      <div class="statsItem">
        <dt>宿主机编码帧率</dt>
        <dd class="numeric">{{ formatFps(stats.hostFps) }}</dd>
      </div>
      <div class="statsItem">
        <dt>往返延迟（RTT）</dt>
        <dd class="numeric">{{ formatMs(stats.rttMs) }}</dd>
      </div>
      <div class="statsItem">
        <dt>丢包率</dt>
        <dd class="numeric">{{ formatPercent(stats.packetLossPct) }}</dd>
      </div>
      <div class="statsItem">
        <dt>实时码率</dt>
        <dd class="numeric">{{ formatBitrate(stats.bitrateBps) }}</dd>
      </div>
      <template v-if="stats.policy">
        <div class="statsItem">
          <dt>目标码率</dt>
          <dd class="numeric">{{ formatBitrate(stats.policy.targetBps) }}</dd>
        </div>
        <div class="statsItem">
          <dt>帧率上限</dt>
          <dd class="numeric">{{ stats.policy.fpsLimit }} fps</dd>
        </div>
        <div class="statsItem">
          <dt>画质调节</dt>
          <dd>{{ policyLabel }}</dd>
        </div>
      </template>
      <div class="statsItem">
        <dt>解码耗时</dt>
        <dd class="numeric">{{ formatDurationMs(stats.decodeMs) }}</dd>
      </div>
      <div class="statsItem">
        <dt>编码耗时</dt>
        <dd class="numeric">{{ formatDurationMs(stats.encodeMs) }}</dd>
      </div>
      <div v-if="stats.relayBytes !== null" class="statsItem">
        <dt>中转流量</dt>
        <dd class="numeric">{{ formatRelayBytesLabel(stats.relayBytes) }}</dd>
      </div>
      <div v-if="stats.estimatedLatencyMs !== null" class="statsItem">
        <dt>端到端延迟估算</dt>
        <dd class="numeric">约 {{ Math.round(stats.estimatedLatencyMs) }} ms</dd>
      </div>
    </dl>

    <p class="statsFootnote">
      <template v-if="stats.estimatedLatencyMs !== null">
        延迟估算基于 abs-capture-time，估算仅供参考，验收以拍屏计时法为准。
      </template>
      <template v-else>
        当前链路未提供 abs-capture-time 同步时间戳，延迟验收以拍屏计时法为准。
      </template>
    </p>
  </aside>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconActivity, IconX } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import { formatMediaPathLabel, formatRelayBytesLabel, type MediaPath, type VideoPolicy } from "./remoteDesktopApi";

export type RemoteDesktopStatsData = {
  mediaPath: MediaPath | null;
  encoder: string;
  codec: string;
  gpuInput: boolean | null;
  hardwareEncode: boolean | null;
  captureBackend: string;
  width: number;
  height: number;
  displayFps: number | null;
  hostFps: number | null;
  rttMs: number | null;
  packetLossPct: number | null;
  bitrateBps: number | null;
  policy: VideoPolicy | null;
  decodeMs: number | null;
  encodeMs: number | null;
  relayBytes: number | null;
  estimatedLatencyMs: number | null;
  absCaptureTimeSupported: boolean;
  iceState: string;
};

const props = defineProps<{
  stats: RemoteDesktopStatsData;
}>();

const emit = defineEmits<{
  close: [];
}>();

const policyLabel = computed(() => {
  const policy = props.stats.policy;
  if (!policy) return "—";
  if (!policy.bitrateApplied) return "仅调节帧率";
  return ({
    normal: "自动",
    network: "网络拥塞",
    encoder: "编码负载高",
    decoder: "解码负载高",
    recovering: "逐步恢复",
    relay: "官方中转限速",
  } as const)[policy.reason] ?? "自动";
});

const encoderLabel = computed(() => {
  if (!props.stats.encoder) return "—";
  if (props.stats.hardwareEncode === true) return `${props.stats.encoder}（硬编）`;
  if (props.stats.hardwareEncode === false) return `${props.stats.encoder}（软编）`;
  return props.stats.encoder;
});

const resolutionLabel = computed(() => {
  if (props.stats.width > 0 && props.stats.height > 0) {
    return `${props.stats.width} × ${props.stats.height}`;
  }
  return "—";
});

function formatFps(value: number | null): string {
  if (value === null || !Number.isFinite(value)) return "—";
  return `${value.toFixed(1)} fps`;
}

function formatMs(value: number | null): string {
  if (value === null || !Number.isFinite(value)) return "—";
  return `${Math.round(value)} ms`;
}

function formatDurationMs(value: number | null): string {
  if (value === null || !Number.isFinite(value)) return "—";
  return `${value.toFixed(1)} ms`;
}

function formatPercent(value: number | null): string {
  if (value === null || !Number.isFinite(value)) return "—";
  return `${value.toFixed(2)}%`;
}

function formatBitrate(bps: number | null): string {
  if (bps === null || !Number.isFinite(bps) || bps < 0) return "—";
  if (bps >= 1_000_000) return `${(bps / 1_000_000).toFixed(2)} Mbps`;
  if (bps >= 1_000) return `${Math.round(bps / 1_000)} kbps`;
  return `${Math.round(bps)} bps`;
}
</script>

<style lang="scss" scoped>
.statsPanel {
  width: min(300px, calc(100vw - 32px));
  max-height: calc(100dvh - 96px);
  overflow-y: auto;
  padding: var(--uiSpace16);
  border-radius: var(--uiRadiusLg);
  background: var(--uiGlassMenu);
  box-shadow: var(--uiShadowFloat);
  color: var(--uiTextPrimary);
  -webkit-backdrop-filter: blur(20px) saturate(160%);
  backdrop-filter: blur(20px) saturate(160%);

  @media (prefers-reduced-transparency: reduce) {
    background: var(--uiBgElevated);
    -webkit-backdrop-filter: none;
    backdrop-filter: none;
  }

  .statsHeader {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    margin-bottom: var(--uiSpace12);

    .statsTitleGroup {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      min-width: 0;

      .statsIcon {
        flex-shrink: 0;
        color: var(--uiBrand);
      }

      .statsTitle {
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBodySm);
        font-weight: 600;
        line-height: var(--uiLineBodySm);
      }
    }
  }

  .statsGrid {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    margin: 0;

    .statsItem {
      display: flex;
      align-items: baseline;
      justify-content: space-between;
      gap: var(--uiSpace12);
      padding: var(--uiSpace2) 0;
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);

      dt {
        color: var(--uiTextTertiary);
        flex-shrink: 0;
      }

      dd {
        margin: 0;
        color: var(--uiTextPrimary);
        font-weight: 500;
        text-align: right;
        overflow-wrap: anywhere;

        &.numeric {
          font-family: var(--uiFontMono);
          font-variant-numeric: tabular-nums;
        }
      }
    }
  }

  .statsFootnote {
    margin: var(--uiSpace12) 0 0;
    padding-top: var(--uiSpace8);
    border-top: 1px solid var(--uiBorderSubtle);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
  }
}
</style>
