<template>
  <div class="harnessProgressDock" :class="{ active: Boolean(status), isWide: Boolean(expanded) }">
    <div class="harnessProgressInner">
      <div class="harnessProgress" role="status">
        <component :is="pixelStatusIcon" v-if="pixelStatusIcon" :kind="displayKind" :active="Boolean(status)" />
        <component :is="spinnerIcon" v-else-if="status" class="fallbackSpin" :size="14" />
        <!-- 每换一句，旧的上移淡出、新的从下方弹入。文字上有循环动画，指明只等过渡，否则 Vue 会按循环动画的时长才移除。 -->
        <span class="progressTextSlot">
          <transition name="progressSwap" type="transition">
            <span v-if="status" :key="status.text" class="progressText">{{ status.text }}</span>
          </transition>
        </span>
        <span v-if="status && meta" class="progressMeta">{{ meta }}</span>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
// 中栏输入浮岛上方的像素风格状态进度行（本机 ACP 与远程 TUI 共用）：
// 复用宿主注入的 Coda Bot 同款 5×5 像素矩阵动画图标（pixelStatusIcon）与左向右扫光短语，
// 宽度与位置自适应跟随下方输入浮岛的展开/收起、多行增高及中栏尺寸变化，空闲时平滑收起不占空隙。
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useHost } from "../host";
import {
  formatElapsed,
  progressStepThreshold,
  progressTimeThresholdSec,
  type HarnessProgressStatus,
  type PixelStatusKind,
} from "./harnessProgress";
import { formatTps } from "./liveTps";

const props = defineProps<{
  status: HarnessProgressStatus | null;
  timing?: boolean;
  sessionKey?: string;
  toolCount?: number;
  turnStartedAt?: number;
  tps?: number | null;
  expanded?: boolean;
}>();

const {
  components: { pixelStatusIcon, spinnerIcon },
} = useHost();

const startedAt = ref(0);
const now = ref(0);
const lastKind = ref<PixelStatusKind>("thinking");
let timer: ReturnType<typeof setInterval> | undefined;

function stopTimer() {
  if (!timer) return;
  clearInterval(timer);
  timer = undefined;
}

function resolveStartBase(current: number): number {
  const candidate = props.turnStartedAt;
  if (candidate && candidate <= current && current - candidate < 12 * 3600_000) return candidate;
  return current;
}

watch(
  () => [Boolean(props.timing), props.sessionKey ?? ""] as const,
  ([active]) => {
    stopTimer();
    if (!active) {
      startedAt.value = 0;
      now.value = 0;
      return;
    }
    const current = Date.now();
    startedAt.value = resolveStartBase(current);
    now.value = current;
    timer = setInterval(() => {
      now.value = Date.now();
    }, 1000);
  },
  { immediate: true },
);

watch(
  () => props.turnStartedAt,
  candidate => {
    if (!props.timing || !candidate) return;
    const current = Date.now();
    if (candidate <= current && current - candidate < 12 * 3600_000) {
      startedAt.value = candidate;
    }
  },
);

onBeforeUnmount(stopTimer);

watch(
  () => props.status,
  value => {
    if (value) lastKind.value = value.kind;
  },
  { immediate: true },
);

const displayKind = computed<PixelStatusKind>(() => props.status?.kind ?? lastKind.value);
const elapsedSeconds = computed(() => (props.timing && startedAt.value ? Math.max(0, Math.floor((now.value - startedAt.value) / 1000)) : 0));
const isLongTask = computed(() => (props.toolCount ?? 0) >= progressStepThreshold || elapsedSeconds.value >= progressTimeThresholdSec);

const tpsText = computed(() => formatTps(props.tps));

const meta = computed(() => {
  const segments: string[] = [];
  if (props.timing && isLongTask.value) {
    const steps = props.toolCount ?? 0;
    const time = formatElapsed(Math.max(1, elapsedSeconds.value));
    segments.push(steps > 0 ? `第 ${steps} 步 · ${time}` : time);
  }
  if (tpsText.value) segments.push(tpsText.value);
  return segments.join(" · ");
});
</script>

<style scoped lang="scss">
// 与下方输入浮岛（composerStyle.scss）同步宽度（440px ↔ 660px）与缓动曲线，并随浮岛增高/收起自适应贴附于其上方。
.harnessProgressDock {
  position: relative;
  z-index: 2;
  display: grid;
  grid-template-rows: 0fr;
  flex-shrink: 0;
  box-sizing: border-box;
  width: calc(100% - 48px);
  max-width: 440px;
  margin: 0 auto;
  pointer-events: none;
  transition:
    max-width 220ms cubic-bezier(0.22, 1, 0.36, 1),
    grid-template-rows 180ms cubic-bezier(0.22, 1, 0.36, 1),
    margin 180ms cubic-bezier(0.22, 1, 0.36, 1);

  &.isWide {
    max-width: 660px;
    transition:
      max-width 250ms cubic-bezier(0.22, 1, 0.36, 1),
      grid-template-rows 180ms cubic-bezier(0.22, 1, 0.36, 1),
      margin 180ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  &.active {
    grid-template-rows: 1fr;
    margin: var(--uiSpace4) auto -8px;
  }

  .harnessProgressInner {
    min-height: 0;
    overflow: hidden;
  }

  .harnessProgress {
    position: relative;
    display: flex;
    align-items: center;
    justify-content: flex-start;
    gap: var(--uiSpace8);
    box-sizing: border-box;
    height: 28px;
    padding-inline: 14px;
    text-align: left;
    user-select: none;

    .fallbackSpin {
      flex-shrink: 0;
      color: var(--uiTextSecondary);
      animation: harnessProgressSpin 1s linear infinite;
    }

    .progressTextSlot {
      position: relative;
      display: flex;
      flex: 1;
      align-items: center;
      justify-content: flex-start;
      min-width: 0;
      height: 100%;
    }

    .progressText {
      display: block;
      min-width: 0;
      max-width: 100%;
      overflow: hidden;
      background: linear-gradient(
        90deg,
        var(--uiTextSecondary) 0%,
        var(--uiTextSecondary) 38%,
        var(--uiTextPrimary) 50%,
        var(--uiTextSecondary) 62%,
        var(--uiTextSecondary) 100%
      ) 100% 0 / 280% 100%;
      background-clip: text;
      color: transparent;
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      text-overflow: ellipsis;
      white-space: nowrap;
      animation: harnessProgressShade 2.2s var(--uiEaseStandard) infinite;
    }

    .progressMeta {
      flex-shrink: 0;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      font-variant-numeric: tabular-nums;
      white-space: nowrap;
    }
  }
}

.progressSwap-enter-active {
  transition:
    opacity var(--uiDurationBase) var(--uiEaseOutExpo),
    transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);
}

.progressSwap-leave-active {
  position: absolute;
  inset-inline-start: 0;
  max-width: 100%;
  transition:
    opacity var(--uiDurationFast) var(--uiEaseExit),
    transform var(--uiDurationBase) var(--uiEaseExit);
}

.progressSwap-enter-from {
  opacity: 0;
  transform: translateY(8px);
}

.progressSwap-leave-to {
  opacity: 0;
  transform: translateY(-8px);
}

@keyframes harnessProgressShade {
  0% { background-position: 100% 0; }
  62% { background-position: 0% 0; }
  100% { background-position: 0% 0; }
}

@keyframes harnessProgressSpin {
  from { transform: rotate(0deg); }
  to { transform: rotate(360deg); }
}

@media (prefers-reduced-motion: reduce) {
  .harnessProgressDock {
    transition: none;

    &.isWide {
      transition: none;
    }

    .harnessProgress {
      .fallbackSpin {
        animation: none;
      }

      .progressText {
        background: none;
        color: var(--uiTextSecondary);
        animation: none;
      }
    }
  }

  .progressSwap-enter-active,
  .progressSwap-leave-active {
    transition: none;
  }
}
</style>
