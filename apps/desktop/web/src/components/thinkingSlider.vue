<template>
  <popoverPanel
    v-if="options.length"
    ref="popoverRef"
    v-model:visible="open"
    :disabled="triggerDisabled"
    trigger="click"
    :placement="placement"
    :fallbackPlacements="['top-end', 'top-start', 'bottom', 'bottom-end', 'bottom-start']"
    :offset="24"
    :width="panelWidth"
    lockPosition
    :popperStyle="{ padding: '0', background: 'transparent', boxShadow: 'none', borderRadius: '9999px' }"
    popperClass="thinkingSliderPopper"
    panelLabel="思考强度">
    <template #reference>
      <button
        type="button"
        class="thinkingTrigger"
        :class="{
          isOpen: open,
          isExplicit: !loading && hasExplicitValue && currentOption.explicit && !isCurrentOff,
          isOff: !loading && isCurrentOff,
          isMax: !loading && isMaxLevel,
        }"
        :disabled="triggerDisabled"
        :aria-busy="loading || undefined"
        :aria-label="triggerAriaLabel"
        :title="triggerTitle">
        <span class="triggerLabel">{{ loading ? "思考 · 读取中…" : `思考 · ${currentOption.label}` }}</span>
      </button>
    </template>

    <div
      ref="trackRef"
      class="sliderCapsule"
      :class="{
        isMax: isMaxLevel,
        isDragging: dragging,
        isSpringing: springActive,
        isChromatic: chromaticPulse,
        isExplicit: currentOption.explicit && !isCurrentOff,
        isOff: isCurrentOff,
      }"
      :style="capsuleStyle"
      role="slider"
      tabindex="0"
      aria-label="思考强度"
      :aria-valuemin="0"
      :aria-valuemax="maxIndex"
      :aria-valuenow="activeIndex"
      :aria-valuetext="currentOption.label"
      :aria-disabled="triggerDisabled || undefined"
      @pointerdown="onTrackPointerDown"
      @pointermove="onTrackPointerMove"
      @pointerup="onTrackPointerUp"
      @pointercancel="onTrackPointerCancel"
      @lostpointercapture="onTrackLostCapture"
      @keydown="onTrackKeydown">
      <div
        class="capsuleFill"
        :class="{
          isExplicit: currentOption.explicit && !isCurrentOff,
          isOff: isCurrentOff,
        }"
        :style="{ width: fillWidthStyle }"
        aria-hidden="true" />

      <canvas
        ref="pixelCanvasRef"
        class="maxPixelCanvas"
        :class="{ isVisible: isMaxLevel }"
        aria-hidden="true" />

      <span
        class="capsuleThumb"
        :class="{
          isMax: isMaxLevel,
          isDragging: dragging,
        }"
        :style="thumbStyle"
        aria-hidden="true" />

      <div class="capsuleLabels" aria-hidden="true">
        <span
          v-for="(option, index) in options"
          :key="option.value || 'default'"
          class="capsuleStepText"
          :class="{
            isActive: index === activeIndex,
            isMaxActive: index === activeIndex && isMaxLevel,
            isMaxDimmed: isMaxLevel && index !== activeIndex,
            isChromatic: index === activeIndex && chromaticPulse,
          }">
          <span class="capsuleStepLabel">{{ option.label }}</span>
        </span>
      </div>
    </div>
  </popoverPanel>
  <button
    v-else-if="loading || lazyLoad"
    type="button"
    class="thinkingTrigger"
    :disabled="triggerDisabled"
    :aria-busy="loading || undefined"
    :aria-label="loading ? '正在读取思考强度' : '思考强度，点击读取并调节'"
    :title="loading ? '正在读取思考强度…' : '点击读取并调节思考强度'"
    @click="onLazyTriggerClick">
    <span class="triggerLabel">{{ loading ? "思考 · 读取中…" : "思考" }}</span>
  </button>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import type { FloatingPlacement } from "@/lib/floating";
import { reducedMotion } from "@/lib/reducedMotion";
import { buildThinkingOptions, fallbackThinkingIndex, type ThinkingSliderOption } from "@/lib/thinkingLevel";
import popoverPanel from "@/components/ui/popoverPanel.vue";

const props = withDefaults(defineProps<{
  levels?: readonly ThinkingLevel[];
  customOptions?: readonly ThinkingSliderOption[];
  allowDefault?: boolean;
  active?: boolean;
  disabled?: boolean;
  loading?: boolean;
  lazyLoad?: boolean;
  placement?: FloatingPlacement;
}>(), {
  levels: undefined,
  customOptions: undefined,
  allowDefault: false,
  active: true,
  disabled: false,
  loading: false,
  lazyLoad: false,
  placement: "top",
});

const modelValue = defineModel<string>({ default: "" });
const emit = defineEmits<{ commit: [value: string]; requestOptions: [] }>();

const popoverRef = ref<InstanceType<typeof popoverPanel>>();
const trackRef = ref<HTMLElement>();
const pixelCanvasRef = ref<HTMLCanvasElement>();
const open = ref(false);
const dragging = ref(false);
const springActive = ref(false);
const dampedRatio = ref<number | null>(null);
const thumbTension = ref(0);
const edgeSquish = ref(0);
const chromaticPulse = ref(false);

const triggerDisabled = computed(() => props.disabled || props.loading);
const options = computed<ThinkingSliderOption[]>(() =>
  props.customOptions !== undefined
    ? [...props.customOptions]
    : buildThinkingOptions(props.levels, props.allowDefault),
);
const optionCount = computed(() => Math.max(1, options.value.length));
const maxIndex = computed(() => Math.max(0, options.value.length - 1));

const matchedIndex = computed(() => options.value.findIndex(item => item.value === modelValue.value));
const hasExplicitValue = computed(() => matchedIndex.value >= 0);

const activeIndex = computed(() => {
  const list = options.value;
  if (!list.length) return 0;
  return matchedIndex.value >= 0 ? matchedIndex.value : fallbackThinkingIndex(list);
});

const currentOption = computed<ThinkingSliderOption>(() =>
  options.value[activeIndex.value] ?? { value: "medium", label: "中", explicit: true, isMax: false },
);

const isCurrentOff = computed(() => Boolean(currentOption.value.isOff || currentOption.value.value === "off"));
const isMaxLevel = computed(() => currentOption.value.isMax);

const panelWidth = computed(() => {
  const count = optionCount.value;
  const maxUnits = options.value.reduce((max, item) => {
    let units = 0;
    for (const ch of item.label) units += ch.charCodeAt(0) > 127 ? 2 : 1.15;
    return Math.max(max, units);
  }, 4);
  const stepWidth = Math.max(38, Math.ceil(maxUnits * 6.5 + 12));
  return Math.min(340, Math.max(108, count * stepWidth + 8));
});

const capsuleStyle = computed(() => ({
  "--stepCount": String(optionCount.value),
}));

const triggerTitle = computed(() =>
  props.loading ? "正在读取思考强度…" : `当前思考强度：${currentOption.value.label}（点击滑动调节）`,
);

const triggerAriaLabel = computed(() =>
  props.loading ? "正在读取思考强度" : `思考强度：${currentOption.value.label}，点击调节`,
);

function onLazyTriggerClick() {
  if (triggerDisabled.value) return;
  emit("requestOptions");
}

function openPanel() {
  if (!triggerDisabled.value && props.active && options.value.length > 0) {
    open.value = true;
  }
}

defineExpose({ openPanel });

const snappedRatio = computed(() => (maxIndex.value > 0 ? activeIndex.value / maxIndex.value : 0));
const visualRatio = computed(() => (dampedRatio.value !== null ? dampedRatio.value : snappedRatio.value));

const clampedFillRatio = computed(() => Math.max(0, Math.min(1, visualRatio.value)));

const thumbStyle = computed(() => {
  const left = maxIndex.value <= 0
    ? "var(--trackPad)"
    : `calc(var(--trackPad) + (100% - var(--trackPad) * 2 - var(--thumbW)) * ${visualRatio.value})`;
  const tension = thumbTension.value;
  const squish = edgeSquish.value;
  if (!dragging.value && tension <= 0.001 && squish <= 0.001) return { left };
  const pressScale = dragging.value ? 0.965 : 1;
  const sx = pressScale * (1 + tension * 0.065 - squish * 0.055);
  const sy = pressScale * (1 - tension * 0.032 + squish * 0.028);
  return { left, transform: `scale(${sx.toFixed(4)}, ${sy.toFixed(4)})` };
});

const fillWidthStyle = computed(() => {
  if (maxIndex.value <= 0) return "calc(100% - var(--fillInset) * 2)";
  return `calc(var(--thumbW) - (var(--fillInset) - var(--trackPad)) * 2 + (100% - var(--trackPad) * 2 - var(--thumbW)) * ${clampedFillRatio.value})`;
});

// ---------- 机械档位卡扣阻尼：卡在当前档位微拉蓄力 → 越界“咔哒”脱扣吸附下一档 ----------
let activePointerId: number | null = null;
let dragStartValue = "";
let lastDraggedValue = "";
let lockedDragIndex = 0;
let arrivalGuardDir = 0;
let arrivalEdgeStep = 0;
let chromaticTimer: ReturnType<typeof setTimeout> | undefined;

const breakawayThreshold = 0.58;
const stickyYieldSteps = 0.14;

let springRafId = 0;
let springLastMs = 0;
let springPos = 0;
let springVel = 0;
let springTarget = 0;
let snappingPulse = false;
let tensionTarget = 0;
let squishTarget = 0;

function stopSpringLoop() {
  if (springRafId) {
    cancelAnimationFrame(springRafId);
    springRafId = 0;
  }
  springActive.value = false;
  snappingPulse = false;
  springLastMs = 0;
}

function springStep(now: number) {
  const dt = springLastMs ? Math.min(0.032, Math.max(0.004, (now - springLastMs) / 1000)) : 1 / 60;
  springLastMs = now;

  // 卡在档位微拉时紧绷跟手（480/34）；脱扣换档或松手落槽时清脆“咔哒”微弹收束（540/26，ζ ≈ 0.56）。
  const useSnap = !dragging.value || snappingPulse;
  const stiffness = useSnap ? 540 : 480;
  const damping = useSnap ? 26 : 34;
  const accel = (springTarget - springPos) * stiffness - springVel * damping;
  springVel += accel * dt;
  springPos += springVel * dt;
  dampedRatio.value = springPos;

  if (snappingPulse && Math.abs(springTarget - springPos) < 0.015 && Math.abs(springVel) < 0.15) {
    snappingPulse = false;
  }

  // 档位紧绷拉伸张力与端点内壁微挤压平滑过渡（外框壳体保持完全静止）
  const feelLerp = 1 - Math.exp(-dt * 24);
  const nextTension = thumbTension.value + (tensionTarget - thumbTension.value) * feelLerp;
  thumbTension.value = Math.abs(nextTension) < 0.004 && tensionTarget === 0 ? 0 : nextTension;

  const nextSquish = edgeSquish.value + (squishTarget - edgeSquish.value) * feelLerp;
  edgeSquish.value = Math.abs(nextSquish) < 0.004 && squishTarget === 0 ? 0 : nextSquish;

  const settled = !dragging.value
    && Math.abs(springTarget - springPos) < 0.0008
    && Math.abs(springVel) < 0.003
    && thumbTension.value === 0
    && edgeSquish.value === 0;

  if (settled) {
    dampedRatio.value = null;
    thumbTension.value = 0;
    edgeSquish.value = 0;
    springVel = 0;
    stopSpringLoop();
    return;
  }
  springRafId = requestAnimationFrame(springStep);
}

function ensureSpringRunning() {
  if (reducedMotion()) {
    dampedRatio.value = null;
    thumbTension.value = 0;
    edgeSquish.value = 0;
    return;
  }
  if (!springActive.value) {
    springPos = dampedRatio.value ?? snappedRatio.value;
    springVel = 0;
    springLastMs = 0;
    springActive.value = true;
  }
  if (!springRafId) {
    springRafId = requestAnimationFrame(springStep);
  }
}

function triggerChromaticPulse() {
  if (reducedMotion()) return;
  if (chromaticTimer !== undefined) clearTimeout(chromaticTimer);
  chromaticPulse.value = true;
  chromaticTimer = setTimeout(() => {
    chromaticPulse.value = false;
    chromaticTimer = undefined;
  }, 540);
}

function clearChromaticPulse() {
  if (chromaticTimer !== undefined) {
    clearTimeout(chromaticTimer);
    chromaticTimer = undefined;
  }
  chromaticPulse.value = false;
}

function applyIndex(index: number): string | undefined {
  const list = options.value;
  if (!list.length) return undefined;
  const clamped = Math.max(0, Math.min(list.length - 1, index));
  const nextValue = list[clamped]!.value;
  if (nextValue !== modelValue.value) {
    modelValue.value = nextValue;
  }
  return nextValue;
}

function updateFromPointer(clientX: number, initialPress = false) {
  const track = trackRef.value;
  const count = optionCount.value;
  const maxIdx = count - 1;
  if (!track || maxIdx <= 0) return;
  const rect = track.getBoundingClientRect();
  const pad = 3;
  const innerWidth = Math.max(1, rect.width - pad * 2);
  const slotWidth = innerWidth / count;
  const travel = Math.max(1, innerWidth - slotWidth);
  const raw = (clientX - rect.left - pad - slotWidth * 0.5) / travel;
  const rawStep = raw * maxIdx;

  // 1) 判断是否点击直达或拉过脱扣阈值切换档位
  let nextIdx = lockedDragIndex;
  if (initialPress) {
    nextIdx = Math.max(0, Math.min(maxIdx, Math.round(Math.max(0, Math.min(1, raw)) * maxIdx)));
  } else {
    const delta = rawStep - lockedDragIndex;
    if (Math.abs(delta) >= breakawayThreshold) {
      nextIdx = Math.max(0, Math.min(maxIdx, Math.round(Math.max(0, Math.min(1, raw)) * maxIdx)));
    }
  }

  const switched = nextIdx !== lockedDragIndex;
  if (switched) {
    lockedDragIndex = nextIdx;
    if (!reducedMotion()) snappingPulse = true;
    const nextVal = applyIndex(nextIdx);
    if (nextVal !== undefined) lastDraggedValue = nextVal;
  } else if (initialPress) {
    const nextVal = applyIndex(lockedDragIndex);
    if (nextVal !== undefined) lastDraggedValue = nextVal;
  }

  // 2) 卡在当前档位上：外框滑动条固定不动，仅滑块在槽内紧绷微拉蓄力，越界清脆脱扣落槽
  if (raw < 0 && lockedDragIndex === 0) {
    arrivalGuardDir = 0;
    const over = Math.tanh(-raw * 2.8);
    springTarget = -0.008 * over;
    tensionTarget = 0;
    squishTarget = over;
  } else if (raw > 1 && lockedDragIndex === maxIdx) {
    arrivalGuardDir = 0;
    const over = Math.tanh((raw - 1) * 2.8);
    springTarget = 1 + 0.008 * over;
    tensionTarget = 0;
    squishTarget = over;
  } else {
    squishTarget = 0;
    const rel = rawStep - lockedDragIndex;
    if (initialPress || switched) {
      arrivalGuardDir = Math.abs(rel) > 0.02 ? Math.sign(rel) : 0;
      arrivalEdgeStep = rawStep;
    } else if (arrivalGuardDir !== 0) {
      if (rel * arrivalGuardDir <= 0 || (rawStep - arrivalEdgeStep) * arrivalGuardDir > 0.04) {
        arrivalGuardDir = 0;
      } else {
        arrivalEdgeStep = rawStep;
      }
    }

    if (arrivalGuardDir !== 0) {
      springTarget = lockedDragIndex / maxIdx;
      tensionTarget = 0;
    } else {
      const norm = Math.min(1, Math.abs(rel) / breakawayThreshold);
      const stickyOffset = Math.sign(rel) * stickyYieldSteps * Math.pow(norm, 1.35);
      springTarget = (lockedDragIndex + stickyOffset) / maxIdx;
      tensionTarget = norm;
    }
  }

  ensureSpringRunning();
}

function onTrackPointerDown(event: PointerEvent) {
  if (triggerDisabled.value || event.button !== 0 || !trackRef.value) return;
  event.preventDefault();
  trackRef.value.focus({ preventScroll: true });
  activePointerId = event.pointerId;
  dragStartValue = modelValue.value;
  lastDraggedValue = dragStartValue;
  lockedDragIndex = activeIndex.value;
  dragging.value = true;
  trackRef.value.setPointerCapture(event.pointerId);
  updateFromPointer(event.clientX, true);
}

function onTrackPointerMove(event: PointerEvent) {
  if (!dragging.value || activePointerId !== event.pointerId) return;
  updateFromPointer(event.clientX, false);
}

function finishDrag(shouldCommit: boolean) {
  if (!dragging.value) return;
  dragging.value = false;
  activePointerId = null;
  arrivalGuardDir = 0;
  arrivalEdgeStep = 0;
  tensionTarget = 0;
  squishTarget = 0;

  springTarget = maxIndex.value > 0 ? lockedDragIndex / maxIndex.value : 0;

  if (reducedMotion()) {
    dampedRatio.value = null;
    thumbTension.value = 0;
    edgeSquish.value = 0;
    stopSpringLoop();
  } else {
    ensureSpringRunning();
  }

  if (shouldCommit && lastDraggedValue !== dragStartValue) {
    emit("commit", lastDraggedValue);
  }
}

function onTrackPointerUp(event: PointerEvent) {
  if (activePointerId !== event.pointerId) return;
  if (trackRef.value?.hasPointerCapture(event.pointerId)) {
    trackRef.value.releasePointerCapture(event.pointerId);
  }
  finishDrag(true);
}

function onTrackPointerCancel(event: PointerEvent) {
  if (activePointerId !== event.pointerId) return;
  finishDrag(true);
}

function onTrackLostCapture(event: PointerEvent) {
  if (activePointerId !== event.pointerId) return;
  finishDrag(true);
}

function selectStep(index: number) {
  if (triggerDisabled.value) return;
  const clamped = Math.max(0, Math.min(maxIndex.value, index));
  const dir = clamped - activeIndex.value;
  const prev = modelValue.value;
  const next = applyIndex(clamped);
  if (dir !== 0 && !reducedMotion()) {
    lockedDragIndex = clamped;
    springTarget = maxIndex.value > 0 ? clamped / maxIndex.value : 0;
    tensionTarget = 0;
    squishTarget = 0;
    snappingPulse = true;
    ensureSpringRunning();
  }
  if (next !== undefined && next !== prev) emit("commit", next);
}

function onTrackKeydown(event: KeyboardEvent) {
  if (triggerDisabled.value || !options.value.length) return;
  let target: number | null = null;
  if (event.key === "ArrowRight" || event.key === "ArrowUp") target = activeIndex.value + 1;
  else if (event.key === "ArrowLeft" || event.key === "ArrowDown") target = activeIndex.value - 1;
  else if (event.key === "Home") target = 0;
  else if (event.key === "End") target = maxIndex.value;
  if (target === null) return;
  event.preventDefault();
  selectStep(target);
}

// ---------- 最高档视频同款：4×4 有序 Bayer 像素矩阵虹彩扫光 + 胶囊边缘脉冲动画 ----------
const bayer4 = [
  [0, 8, 2, 10],
  [12, 4, 14, 6],
  [3, 11, 1, 9],
  [15, 7, 13, 5],
] as const;

// 采样自参考视频的冷色虹彩光谱：紫兰 → 电靛 → 钴蓝 → 湖青 → 薄荷翠绿（循环衔接）。
const darkPaletteStops: readonly (readonly [number, number, number, number])[] = [
  [0.0, 158, 92, 234],
  [0.22, 104, 86, 224],
  [0.46, 78, 122, 224],
  [0.7, 68, 192, 218],
  [0.88, 82, 216, 166],
  [1.0, 158, 92, 234],
];

// 浅色瓷白底专用高饱和同色相虹彩光谱，确保浅底上每个 Bayer 像素同样清脆通透。
const lightPaletteStops: readonly (readonly [number, number, number, number])[] = [
  [0.0, 126, 56, 214],
  [0.22, 74, 62, 210],
  [0.46, 38, 102, 216],
  [0.7, 18, 158, 192],
  [0.88, 22, 174, 128],
  [1.0, 126, 56, 214],
];

function isDarkTheme() {
  if (typeof document === "undefined") return false;
  const root = document.documentElement;
  return root.classList.contains("dark") || root.getAttribute("data-theme") === "dark";
}

function clamp01(value: number) {
  return value < 0 ? 0 : value > 1 ? 1 : value;
}

function smoothstep(edge0: number, edge1: number, x: number) {
  if (edge0 === edge1) return x < edge0 ? 0 : 1;
  const t = clamp01((x - edge0) / (edge1 - edge0));
  return t * t * (3 - 2 * t);
}

function sampleIridescentRgb(t: number, dark: boolean): [number, number, number] {
  const stops = dark ? darkPaletteStops : lightPaletteStops;
  const wrapped = ((t % 1) + 1) % 1;
  for (let i = 0; i < stops.length - 1; i++) {
    const a = stops[i]!;
    const b = stops[i + 1]!;
    if (wrapped >= a[0] && wrapped <= b[0]) {
      const f = (wrapped - a[0]) / Math.max(1e-6, b[0] - a[0]);
      return [
        a[1] + (b[1] - a[1]) * f,
        a[2] + (b[2] - a[2]) * f,
        a[3] + (b[3] - a[3]) * f,
      ];
    }
  }
  return dark ? [82, 216, 166] : [22, 174, 128];
}

let rafId = 0;
let fadeOutTimer: ReturnType<typeof setTimeout> | undefined;
let canvasResizeObserver: ResizeObserver | undefined;
let themeObserver: MutationObserver | undefined;
let igniteAtMs = 0;
let loopOriginMs = 0;
let lastFrameMs = 0;
let canvasWidth = 0;
let canvasHeight = 0;
let canvasDpr = 1;
const minFrameIntervalMs = 24;

function syncCanvasSize() {
  const canvas = pixelCanvasRef.value;
  if (!canvas) return false;
  const rect = canvas.getBoundingClientRect();
  const width = Math.max(1, Math.round(rect.width));
  const height = Math.max(1, Math.round(rect.height));
  const dpr = Math.min(window.devicePixelRatio || 1, 2);
  if (width !== canvasWidth || height !== canvasHeight || dpr !== canvasDpr) {
    canvasWidth = width;
    canvasHeight = height;
    canvasDpr = dpr;
    canvas.width = Math.round(width * dpr);
    canvas.height = Math.round(height * dpr);
  }
  return width > 1 && height > 1;
}

function renderPixelFrame(nowMs: number, staticFallback = false) {
  const canvas = pixelCanvasRef.value;
  if (!canvas || !syncCanvasSize()) return;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;

  const w = canvasWidth;
  const h = canvasHeight;
  const dpr = canvasDpr;
  const dark = isDarkTheme();

  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.clearRect(0, 0, canvas.width, canvas.height);

  const pitchCss = 2.8;
  const pitchPx = Math.max(3, Math.round(pitchCss * dpr));
  const gapPx = Math.max(1, Math.round(0.8 * dpr));
  const dotPx = Math.max(2, pitchPx - gapPx);
  const cols = Math.floor(canvas.width / pitchPx);
  const rows = Math.floor(canvas.height / pitchPx);
  const padX = Math.floor((canvas.width - cols * pitchPx) / 2);
  const padY = Math.floor((canvas.height - rows * pitchPx) / 2);
  const radius = h * 0.5;

  const elapsedSec = staticFallback ? 2.4 : Math.max(0, (nowMs - igniteAtMs) / 1000);
  const sec = staticFallback ? 1.8 : Math.max(0, (nowMs - loopOriginMs) / 1000);

  const sparkP = elapsedSec < 0.22 ? 1 - elapsedSec / 0.22 : 0;
  const sweepActive = !staticFallback && elapsedSec >= 0.04 && elapsedSec <= 1.16;
  const sweepP = sweepActive ? clamp01((elapsedSec - 0.04) / 1.06) : elapsedSec > 1.16 ? 1 : 0;
  const sweepEased = 1 - Math.pow(1 - sweepP, 2.05);
  const waveX = 1.14 - sweepEased * 1.42;
  const sweepEnv = sweepActive ? smoothstep(0, 0.08, sweepP) * (1 - smoothstep(0.74, 1, sweepP)) : 0;

  let rippleActive = false;
  let rippleX = 1.2;
  let rippleEnv = 0;
  if (!staticFallback && elapsedSec > 1.85) {
    const cycle = (elapsedSec - 1.85) % 4.2;
    if (cycle < 1.35) {
      rippleActive = true;
      const rp = cycle / 1.35;
      rippleX = 1.16 - (1 - Math.pow(1 - rp, 1.9)) * 1.44;
      rippleEnv = Math.sin(rp * Math.PI);
    }
  }

  for (let row = 0; row < rows; row++) {
    const py = padY + row * pitchPx;
    const cy = (py + dotPx * 0.5) / dpr;
    const yNorm = cy / h;
    const bow = Math.sin(yNorm * Math.PI) * 0.055 + Math.sin(yNorm * 9 + elapsedSec * 5) * 0.014;
    const bayerRow = bayer4[row & 3]!;

    for (let col = 0; col < cols; col++) {
      const px = padX + col * pitchPx;
      const cx = (px + dotPx * 0.5) / dpr;

      const qx = cx < radius ? radius : cx > w - radius ? w - radius : cx;
      const distFromEdge = radius - Math.hypot(cx - qx, cy - radius);
      if (distFromEdge < 0.25) continue;

      const xNorm = cx / w;
      const bayer = (bayerRow[col & 3]! + 0.5) / 16;

      let sparkIntensity = 0;
      if (sparkP > 0 && xNorm > 0.64) {
        sparkIntensity = sparkP * sparkP * smoothstep(0.64, 0.96, xNorm) * 1.18;
      }

      let sweepIntensity = 0;
      if (sweepEnv > 0) {
        const dx = xNorm + bow - waveX;
        const sigma = dx < 0 ? 0.088 : 0.215;
        const band = Math.exp(-((dx / sigma) ** 2));
        sweepIntensity = band * sweepEnv * 1.22;
      }

      const rimWake = staticFallback || elapsedSec >= 1.24
        ? 1
        : smoothstep(waveX - 0.06, waveX + 0.16, xNorm + bow);

      let rimIntensity = 0;
      let rimShimmer = 0;
      if (rimWake > 0.001 && distFromEdge < 16) {
        const w1 = 0.5 + 0.5 * Math.sin(xNorm * 5.6 - sec * 1.65 + yNorm * 2.1);
        const w2 = 0.5 + 0.5 * Math.sin(xNorm * 10.2 + sec * 1.25 - yNorm * 3.5);
        rimShimmer = w2;
        const endCapBoost = cx < radius * 1.3 || cx > w - radius * 1.3 ? 3.2 : 0;
        const rimDepth = 5.0 + w1 * 6.0 + w2 * 2.4 + endCapBoost;
        const profile = Math.pow(clamp01(1 - distFromEdge / rimDepth), 1.3);
        const outerSparkle = distFromEdge < 2.2 ? 0.34 + 0.3 * w2 : 0;
        rimIntensity = (profile * (0.64 + 0.42 * w1) + outerSparkle) * rimWake;
      }

      let rippleIntensity = 0;
      if (rippleActive) {
        const rdx = xNorm + Math.sin(yNorm * Math.PI) * 0.04 - rippleX;
        const rSigma = rdx < 0 ? 0.07 : 0.16;
        rippleIntensity = Math.exp(-((rdx / rSigma) ** 2)) * rippleEnv * 0.54;
      }

      const intensity = Math.max(sparkIntensity, sweepIntensity, rimIntensity, rippleIntensity);
      if (intensity <= bayer) continue;

      const excess = clamp01((intensity - bayer) / 0.5);

      const colorPhase = xNorm * 0.88 + (yNorm - 0.5) * 0.16 + Math.sin(sec * 0.65 + xNorm * 3.2) * 0.07;
      const [baseR, baseG, baseB] = sampleIridescentRgb(colorPhase, dark);

      const crestBoost = sweepIntensity > 0.78 ? (sweepIntensity - 0.78) * 1.45 : 0;
      const edgeWhite = distFromEdge < 2.05 ? 0.28 + rimShimmer * 0.34 : 0;
      const sparkWhite = sparkIntensity > 0.35 ? clamp01((sparkIntensity - 0.35) * 1.2) : 0;
      const peak = Math.max(crestBoost, edgeWhite, sparkWhite);

      const mix = clamp01(peak * (dark ? 0.86 : 0.42));
      const targetR = dark ? 236 : 48;
      const targetG = dark ? 248 : 96;
      const targetB = dark ? 252 : 232;

      const r = Math.round(baseR + (targetR - baseR) * mix);
      const g = Math.round(baseG + (targetG - baseG) * mix);
      const b = Math.round(baseB + (targetB - baseB) * mix);
      const alpha = (dark ? 0.84 + excess * 0.16 : 0.74 + excess * 0.22).toFixed(2);

      ctx.fillStyle = `rgba(${r},${g},${b},${alpha})`;
      ctx.fillRect(px, py, dotPx, dotPx);
    }
  }
}

function stopPixelLoop() {
  if (fadeOutTimer !== undefined) {
    clearTimeout(fadeOutTimer);
    fadeOutTimer = undefined;
  }
  if (rafId) {
    cancelAnimationFrame(rafId);
    rafId = 0;
  }
}

function disconnectCanvasObserver() {
  canvasResizeObserver?.disconnect();
  canvasResizeObserver = undefined;
}

function pixelTick(now: number) {
  if (!open.value || document.hidden || reducedMotion()) {
    rafId = 0;
    return;
  }
  if (!loopOriginMs) loopOriginMs = now;
  if (!igniteAtMs) igniteAtMs = now;
  if (now - lastFrameMs >= minFrameIntervalMs) {
    lastFrameMs = now;
    renderPixelFrame(now, false);
  }
  rafId = requestAnimationFrame(pixelTick);
}

function startPixelAnimation(reignite: boolean) {
  if (fadeOutTimer !== undefined) {
    clearTimeout(fadeOutTimer);
    fadeOutTimer = undefined;
  }
  if (!open.value || !isMaxLevel.value) return;
  const now = performance.now();
  if (reignite || !igniteAtMs) igniteAtMs = now;
  if (!loopOriginMs) loopOriginMs = now;
  lastFrameMs = 0;

  if (reducedMotion()) {
    stopPixelLoop();
    renderPixelFrame(now, true);
    return;
  }
  if (document.hidden) return;
  renderPixelFrame(now, false);
  if (!rafId) {
    rafId = requestAnimationFrame(pixelTick);
  }
}

function bindCanvasObserver() {
  disconnectCanvasObserver();
  const canvas = pixelCanvasRef.value;
  if (!canvas || typeof ResizeObserver === "undefined") return;
  canvasResizeObserver = new ResizeObserver(() => {
    if (open.value && isMaxLevel.value) {
      renderPixelFrame(performance.now(), reducedMotion());
    }
  });
  canvasResizeObserver.observe(canvas);
}

watch(open, async visible => {
  if (!visible) {
    finishDrag(true);
    stopSpringLoop();
    dampedRatio.value = null;
    thumbTension.value = 0;
    edgeSquish.value = 0;
    arrivalGuardDir = 0;
    arrivalEdgeStep = 0;
    tensionTarget = 0;
    squishTarget = 0;
    clearChromaticPulse();
    stopPixelLoop();
    disconnectCanvasObserver();
    return;
  }
  await nextTick();
  if (!open.value) return;
  bindCanvasObserver();
  if (isMaxLevel.value) {
    startPixelAnimation(true);
  }
});

watch(isMaxLevel, (max, prev) => {
  if (!open.value) return;
  if (max) {
    if (!prev) triggerChromaticPulse();
    void nextTick(() => startPixelAnimation(true));
  } else {
    clearChromaticPulse();
    if (fadeOutTimer !== undefined) clearTimeout(fadeOutTimer);
    fadeOutTimer = setTimeout(() => {
      fadeOutTimer = undefined;
      if (!isMaxLevel.value) stopPixelLoop();
    }, 220);
  }
});

watch(() => !props.active || triggerDisabled.value || !options.value.length, shouldClose => {
  if (shouldClose && open.value) open.value = false;
});

function handleVisibilityChange() {
  if (document.hidden) {
    stopPixelLoop();
  } else if (open.value && isMaxLevel.value) {
    startPixelAnimation(false);
  }
}

function syncPopperPosition() {
  if (open.value) popoverRef.value?.updatePosition();
}

onMounted(() => {
  document.addEventListener("visibilitychange", handleVisibilityChange);
  window.addEventListener("coda:viewport-resize", syncPopperPosition);
  if (typeof MutationObserver !== "undefined") {
    themeObserver = new MutationObserver(() => {
      if (open.value && isMaxLevel.value) {
        renderPixelFrame(performance.now(), reducedMotion());
      }
    });
    themeObserver.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["class", "data-theme"],
    });
  }
});

onBeforeUnmount(() => {
  finishDrag(true);
  stopSpringLoop();
  clearChromaticPulse();
  stopPixelLoop();
  disconnectCanvasObserver();
  themeObserver?.disconnect();
  themeObserver = undefined;
  document.removeEventListener("visibilitychange", handleVisibilityChange);
  window.removeEventListener("coda:viewport-resize", syncPopperPosition);
});
</script>

<style scoped lang="scss">
@keyframes maxTriggerRimFlow {
  0% { background-position: 0% 50%; }
  50% { background-position: 100% 50%; }
  100% { background-position: 0% 50%; }
}

@keyframes chromaticTextPulse {
  0% { text-shadow: -2px 0 rgba(68, 192, 218, 0.9), 2px 0 rgba(214, 82, 132, 0.85); }
  45% { text-shadow: -1.4px 0 rgba(82, 216, 166, 0.78), 1.4px 0 rgba(158, 92, 234, 0.78); }
  100% { text-shadow: none; }
}

.thinkingTrigger {
  position: relative;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
  height: 24px;
  padding: 0 var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font-family: inherit;
  font-size: var(--uiFontCaption);
  line-height: 1;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
  user-select: none;
  transition:
    background-color var(--uiDurationFast) var(--uiEaseStandard),
    color var(--uiDurationFast) var(--uiEaseStandard),
    transform var(--uiDurationInstant) var(--uiEaseStandard),
    box-shadow var(--uiDurationBase) var(--uiEaseStandard);

  &:hover:not(:disabled) {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &:active:not(:disabled) {
    transform: scale(0.96);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandContainer);
    color: var(--uiTextPrimary);
  }

  &:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  &.isExplicit {
    background: var(--uiBrandTint);
    color: var(--uiBrandText);

    &:hover:not(:disabled),
    &.isOpen:not(:disabled) {
      background: var(--uiBrandContainer);
      color: var(--uiBrandText);
    }
  }

  &.isOff {
    background: var(--uiFillSubtle);
    color: var(--uiTextTertiary);

    &:hover:not(:disabled) {
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
    }
  }

  &.isOpen:not(.isExplicit):not(.isMax) {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &.isMax {
    --maxTriggerBg: rgba(255, 255, 255, 0.94);
    --maxTriggerColor: #1b2230;
    --maxTriggerShadow:
      inset 0 0 0 1px rgba(74, 148, 214, 0.28),
      0 1px 6px rgba(78, 122, 224, 0.16);
    --maxTriggerHoverBg: #ffffff;
    --maxTriggerHoverColor: #111622;
    --maxTriggerHoverShadow:
      inset 0 0 0 1px rgba(74, 152, 222, 0.44),
      0 2px 10px rgba(84, 114, 228, 0.24);
    --maxTriggerFocusBg: #f3f7fc;

    isolation: isolate;
    overflow: hidden;
    background: var(--maxTriggerBg);
    color: var(--maxTriggerColor);
    box-shadow: var(--maxTriggerShadow);

    &::before {
      content: "";
      position: absolute;
      inset: 0;
      z-index: 0;
      border-radius: inherit;
      padding: 1px;
      background: linear-gradient(
        105deg,
        rgba(32, 186, 138, 0.9),
        rgba(28, 166, 204, 0.88),
        rgba(56, 108, 224, 0.9),
        rgba(136, 68, 224, 0.9),
        rgba(32, 186, 138, 0.9)
      );
      background-size: 240% 100%;
      mask:
        linear-gradient(#000 0 0) content-box,
        linear-gradient(#000 0 0);
      -webkit-mask:
        linear-gradient(#000 0 0) content-box,
        linear-gradient(#000 0 0);
      mask-composite: exclude;
      -webkit-mask-composite: xor;
      pointer-events: none;
      animation: maxTriggerRimFlow 4.2s linear infinite;
    }

    &:hover:not(:disabled),
    &.isOpen:not(:disabled) {
      background: var(--maxTriggerHoverBg);
      color: var(--maxTriggerHoverColor);
      box-shadow: var(--maxTriggerHoverShadow);
    }

    &:focus-visible {
      background: var(--maxTriggerFocusBg);
      color: var(--maxTriggerHoverColor);
    }

    .triggerLabel {
      position: relative;
      z-index: 1;
    }
  }
}

:global(html.dark .thinkingTrigger.isMax),
:global(html[data-theme="dark"] .thinkingTrigger.isMax) {
  --maxTriggerBg: #17171a;
  --maxTriggerColor: #eef6f8;
  --maxTriggerShadow:
    inset 0 0 0 1px rgba(104, 198, 214, 0.36),
    0 1px 6px rgba(78, 122, 224, 0.22);
  --maxTriggerHoverBg: #1d1d22;
  --maxTriggerHoverColor: #ffffff;
  --maxTriggerHoverShadow:
    inset 0 0 0 1px rgba(130, 224, 216, 0.5),
    0 2px 10px rgba(96, 108, 228, 0.32);
  --maxTriggerFocusBg: #23232a;
}

// 无多余外层底板：点击直接浮出单一横向胶囊滑块本体，默认居中对齐触发按钮。
:global(.popoverSurface.thinkingSliderPopper) {
  padding: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  box-shadow: none;
  -webkit-backdrop-filter: none;
  backdrop-filter: none;
}

.sliderCapsule {
  --capHeight: 38px;
  --trackPad: 3px;
  --fillInset: 6px;
  --thumbW: calc((100% - var(--trackPad) * 2) / var(--stepCount, 4));
  --sliderExplicitFill: linear-gradient(
    90deg,
    rgba(175, 48, 41, 0.08) 0%,
    rgba(192, 62, 53, 0.17) 52%,
    rgba(220, 88, 72, 0.34) 100%
  );
  --sliderThumbBg: rgba(255, 255, 255, 0.64);
  --sliderThumbRefractTop: rgba(255, 255, 255, 0.44);
  --sliderThumbRefractBottom: rgba(25, 24, 22, 0.03);
  --sliderThumbShadow:
    inset 0 1px 0 rgba(255, 255, 255, 0.92),
    inset 0 -0.75px 1px rgba(25, 24, 22, 0.06),
    inset 0 0 0 0.5px rgba(25, 24, 22, 0.07),
    0 1.5px 5px rgba(25, 24, 22, 0.09);
  --sliderThumbFilter: blur(4px) saturate(160%) brightness(1.03);
  --maxCapsuleBg: rgba(255, 255, 255, 0.94);
  --maxCapsuleFocusBg: #f7faff;
  --maxCapsuleShadow:
    inset 0 0.75px 0 rgba(255, 255, 255, 0.95),
    inset 0 0 0 0.75px rgba(72, 142, 218, 0.28),
    0 4px 18px rgba(42, 62, 118, 0.12),
    0 2px 14px -2px rgba(84, 118, 226, 0.22);
  --maxThumbBg: rgba(255, 255, 255, 0.76);
  --maxThumbShadow:
    inset 0 1px 0 rgba(255, 255, 255, 0.96),
    inset 0 -0.75px 1px rgba(68, 122, 216, 0.14),
    inset 0 0 0 0.6px rgba(72, 152, 214, 0.34),
    0 2px 8px rgba(42, 62, 118, 0.14);
  --maxThumbFilter: blur(5px) saturate(155%) brightness(1.03);
  --maxDimmedColor: rgba(25, 30, 42, 0.56);
  --maxDimmedShadow: 0 0 6px rgba(255, 255, 255, 0.92);
  --maxActiveColor: #141926;
  --maxActiveShadow: 0 0 6px rgba(255, 255, 255, 0.85);

  position: relative;
  isolation: isolate;
  width: 100%;
  height: var(--capHeight);
  overflow: hidden;
  border-radius: var(--uiRadiusFull);
  background: var(--uiGlassMenu);
  -webkit-backdrop-filter: blur(22px) saturate(160%);
  backdrop-filter: blur(22px) saturate(160%);
  box-shadow: var(--uiShadowFloat);
  cursor: pointer;
  touch-action: none;
  user-select: none;
  transition:
    background-color 220ms var(--uiEaseStandard),
    box-shadow 260ms var(--uiEaseStandard);

  &:focus-visible {
    outline: none;
    background: color-mix(in oklch, var(--uiBrandContainer) 35%, var(--uiGlassMenu));
  }

  &.isMax {
    background: var(--maxCapsuleBg);
    box-shadow: var(--maxCapsuleShadow);

    &:focus-visible {
      background: var(--maxCapsuleFocusBg);
    }

    .capsuleFill {
      opacity: 0;
    }
  }

  .capsuleFill {
    position: absolute;
    top: var(--fillInset);
    bottom: var(--fillInset);
    left: var(--fillInset);
    z-index: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--sliderExplicitFill);
    opacity: 1;
    pointer-events: none;
    transition:
      width var(--uiDurationSpringSnappy) var(--uiSpringSnappy),
      opacity 180ms var(--uiEaseStandard);

    &.isOff {
      opacity: 0;
    }
  }

  // 物理阻尼 RAF 驱动期间关闭 CSS width/left 过渡，由实时阻尼弹簧接管。
  &.isSpringing .capsuleFill {
    transition: opacity 180ms var(--uiEaseStandard);
  }

  .maxPixelCanvas {
    position: absolute;
    inset: 0;
    z-index: 1;
    display: block;
    width: 100%;
    height: 100%;
    opacity: 0;
    pointer-events: none;
    transition: opacity 200ms var(--uiEaseStandard);

    &.isVisible {
      opacity: 1;
    }
  }

  .capsuleThumb {
    position: absolute;
    top: var(--trackPad);
    bottom: var(--trackPad);
    z-index: 2;
    width: var(--thumbW);
    overflow: hidden;
    border-radius: var(--uiRadiusFull);
    background: var(--sliderThumbBg);
    box-shadow: var(--sliderThumbShadow);
    -webkit-backdrop-filter: var(--sliderThumbFilter);
    backdrop-filter: var(--sliderThumbFilter);
    transform: scale(1);
    pointer-events: none;
    transition:
      left var(--uiDurationSpringSnappy) var(--uiSpringSnappy),
      transform var(--uiDurationFast) var(--uiEaseStandard),
      background-color 200ms var(--uiEaseStandard),
      box-shadow 200ms var(--uiEaseStandard);

    &::before {
      content: "";
      position: absolute;
      inset: 0;
      border-radius: inherit;
      background: radial-gradient(
        115% 130% at 50% 0%,
        var(--sliderThumbRefractTop) 0%,
        transparent 48%,
        var(--sliderThumbRefractBottom) 100%
      );
      pointer-events: none;
    }

    &.isDragging {
      transform: scale(0.965);
    }

    &.isMax {
      background: var(--maxThumbBg);
      box-shadow: var(--maxThumbShadow);
      -webkit-backdrop-filter: var(--maxThumbFilter);
      backdrop-filter: var(--maxThumbFilter);
    }
  }

  &.isSpringing .capsuleThumb {
    transition:
      background-color 200ms var(--uiEaseStandard),
      box-shadow 200ms var(--uiEaseStandard);
  }

  .capsuleLabels {
    position: relative;
    z-index: 3;
    display: grid;
    grid-template-columns: repeat(var(--stepCount, 4), minmax(0, 1fr));
    align-items: center;
    height: 100%;
    padding-inline: var(--trackPad);
    pointer-events: none;

    .capsuleStepText {
      display: flex;
      align-items: center;
      justify-content: center;
      min-width: 0;
      height: 100%;
      padding: 0 2px;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      line-height: 1;
      font-weight: 500;
      white-space: nowrap;
      transition: color var(--uiDurationFast) var(--uiEaseStandard), opacity var(--uiDurationFast) var(--uiEaseStandard);

      .capsuleStepLabel {
        min-width: 0;
        overflow: hidden;
        text-overflow: ellipsis;
      }

      &.isActive {
        color: var(--uiTextPrimary);
        font-weight: 600;
      }

      &.isMaxDimmed {
        color: var(--maxDimmedColor);
        text-shadow: var(--maxDimmedShadow);
      }

      &.isMaxActive {
        color: var(--maxActiveColor);
        font-weight: 600;
        text-shadow: var(--maxActiveShadow);
      }

      &.isChromatic {
        animation: chromaticTextPulse 540ms var(--uiEaseOutExpo);
      }
    }
  }
}

:global(html.dark .thinkingSliderPopper .sliderCapsule),
:global(html[data-theme="dark"] .thinkingSliderPopper .sliderCapsule) {
  --sliderExplicitFill: linear-gradient(
    90deg,
    rgba(165, 56, 48, 0.14) 0%,
    rgba(209, 77, 65, 0.28) 54%,
    rgba(236, 114, 96, 0.5) 100%
  );
  --sliderThumbBg: rgba(58, 57, 55, 0.54);
  --sliderThumbRefractTop: rgba(255, 252, 245, 0.08);
  --sliderThumbRefractBottom: rgba(255, 252, 245, 0.05);
  --sliderThumbShadow:
    inset 0 0.75px 0 rgba(255, 252, 245, 0.22),
    inset 0 -0.75px 1px rgba(255, 252, 245, 0.08),
    inset 0 0 0 0.5px rgba(255, 252, 245, 0.1),
    0 1.5px 5px rgba(0, 0, 0, 0.34);
  --sliderThumbFilter: blur(4px) saturate(165%) brightness(1.09);
  --maxCapsuleBg: #141416;
  --maxCapsuleFocusBg: #18181c;
  --maxCapsuleShadow:
    inset 0 0.5px 0 rgba(255, 255, 255, 0.16),
    inset 0 0 0 0.5px rgba(105, 212, 192, 0.24),
    0 8px 26px rgba(0, 0, 0, 0.42),
    0 2px 18px -2px rgba(78, 122, 224, 0.34);
  --maxThumbBg: rgba(44, 44, 50, 0.74);
  --maxThumbShadow:
    inset 0 0.75px 0 rgba(255, 255, 255, 0.24),
    inset 0 -0.75px 1px rgba(124, 218, 206, 0.1),
    inset 0 0 0 0.5px rgba(124, 218, 206, 0.34),
    0 2px 10px rgba(0, 0, 0, 0.45);
  --maxThumbFilter: blur(5px) saturate(145%) brightness(1.06);
  --maxDimmedColor: rgba(226, 232, 242, 0.44);
  --maxDimmedShadow: 0 1px 6px rgba(0, 0, 0, 0.88);
  --maxActiveColor: #ffffff;
  --maxActiveShadow: 0 1px 6px rgba(0, 0, 0, 0.55);
}

@media (max-width: 640px), (pointer: coarse) {
  .sliderCapsule {
    --capHeight: 42px;
  }
}

@media (prefers-reduced-motion: reduce) {
  .thinkingTrigger,
  .sliderCapsule,
  .sliderCapsule .capsuleFill,
  .sliderCapsule .capsuleThumb,
  .sliderCapsule .maxPixelCanvas {
    transition: none;
  }

  .thinkingTrigger.isMax::before,
  .sliderCapsule .capsuleLabels .capsuleStepText.isChromatic {
    animation: none;
  }
}
</style>
