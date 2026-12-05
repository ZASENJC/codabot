<template>
  <div
    class="archiveToastPill"
    :class="[phase, { hasMeasured, isWarm: isWarmPhase, isReduced: reducedMotion }]"
    :style="pillStyle"
    role="status"
    aria-live="polite"
    @mouseenter="setPaused('hover', true)"
    @mouseleave="setPaused('hover', false)"
    @focusin="setPaused('focus', true)"
    @focusout="onFocusOut">
    <div ref="trackRef" class="archiveTrack">
      <span class="iconStage" :class="{ withRing: phase === 'countdown' || phase === 'undoing' }" aria-hidden="true">
        <svg class="archiveSvg" viewBox="0 0 32 32" overflow="visible">
          <defs>
            <clipPath :id="clipId">
              <rect x="-12" y="-22" width="56" height="36.3" />
            </clipPath>
          </defs>

          <!-- 倒计时圆环（12 点起顺时针消退，与外胶囊同心） -->
          <g class="ringGroup" :class="{ visible: showRing }">
            <circle class="ringTrack" cx="16" cy="16" :r="ringRadius" fill="none" stroke-width="2" />
            <circle
              class="ringProgress"
              cx="16"
              cy="16"
              :r="ringRadius"
              fill="none"
              stroke-width="2"
              stroke-linecap="round"
              transform="rotate(-90 16 16)"
              :stroke-dasharray="ringDashArray"
              :stroke-dashoffset="ringDashOffset"
              :style="{ opacity: ringProgress > 0.004 ? 1 : 0 }" />
          </g>

          <!-- 三张错峰落入 / 弹出的迷你文档（箱口上方裁剪 + 胶囊顶部 overflow: hidden 裁剪） -->
          <g v-if="!reducedMotion" :clip-path="`url(#${clipId})`">
            <g v-if="phase === 'entering'" class="docsGroup isDropping">
              <g v-for="doc in dropDocs" :key="doc.id" class="docItem" :class="doc.cls">
                <rect x="-3.1" y="-3.8" width="6.2" height="7.6" rx="1.15" class="docPaper" />
                <line x1="-1.65" y1="-1.25" x2="1.65" y2="-1.25" class="docLine" stroke-width="1.05" stroke-linecap="round" />
                <line x1="-1.65" y1="1.0" x2="0.75" y2="1.0" class="docLine" stroke-width="1.05" stroke-linecap="round" />
              </g>
            </g>
            <g v-else-if="phase === 'undoing'" class="docsGroup isEjecting">
              <g v-for="doc in ejectDocs" :key="doc.id" class="docItem" :class="doc.cls">
                <rect x="-3.1" y="-3.8" width="6.2" height="7.6" rx="1.15" class="docPaper" />
                <line x1="-1.65" y1="-1.25" x2="1.65" y2="-1.25" class="docLine" stroke-width="1.05" stroke-linecap="round" />
                <line x1="-1.65" y1="1.0" x2="0.75" y2="1.0" class="docLine" stroke-width="1.05" stroke-linecap="round" />
              </g>
            </g>
          </g>

          <!-- 归档箱体 -->
          <path
            class="boxBody"
            d="M 9.4 14.9 Q 9.4 14.3 10.0 14.3 L 22.0 14.3 Q 22.6 14.3 22.6 14.9 L 22.6 19.8 Q 22.6 22.1 20.3 22.1 L 11.7 22.1 Q 9.4 22.1 9.4 19.8 Z" />

          <!-- 箱体居中横杠提手（完成态收缩并切换为对勾） -->
          <line
            class="boxHandle"
            :class="{ hidden: phase === 'done' }"
            x1="14.1"
            y1="18.1"
            x2="17.9"
            y2="18.1"
            stroke-width="1.65"
            stroke-linecap="round" />

          <!-- 完成态箱内对勾 -->
          <path
            class="boxCheck"
            :class="{ drawn: phase === 'done' }"
            d="M 13.1 18.25 L 15.15 20.15 L 19.05 16.2"
            fill="none"
            stroke-width="1.85"
            stroke-linecap="round"
            stroke-linejoin="round" />

          <!-- 铰链箱盖（以左下角为枢轴逆时针掀起 / 回弹闭合） -->
          <g class="lidPivot" :class="lidClass">
            <rect class="boxLid" x="8.4" y="10.0" width="15.2" height="3.3" rx="1.1" />
          </g>
        </svg>
      </span>

      <div class="textReel">
        <Transition name="archiveRoll">
          <span v-if="phase === 'entering'" key="entering" class="reelRow isNeutral">
            <span class="labelText">{{ archivingLabel }}</span>
          </span>
          <span v-else-if="phase === 'countdown' || phase === 'undoing'" key="countdown" class="reelRow isCountdown">
            <span class="labelMuted">{{ archivedLabel }}</span>
            <span class="sepDot" aria-hidden="true" />
            <button
              type="button"
              class="undoButton"
              :disabled="undoBusy || phase === 'undoing'"
              @click="handleUndo">
              {{ undoLabel }}
            </button>
          </span>
          <span v-else-if="phase === 'done'" key="done" class="reelRow isDone">
            <span class="labelStrong">{{ archivedLabel }}</span>
          </span>
          <span v-else key="undone" class="reelRow isNeutral">
            <span class="labelText">{{ undoneLabel }}</span>
          </span>
        </Transition>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import type { ArchiveToastConfig } from "./toast";

type ArchivePhase = "entering" | "countdown" | "undoing" | "undone" | "done";

const props = defineProps<{
  id: number;
  config: ArchiveToastConfig;
  onClose: (id: number) => void;
}>();

const ringRadius = 14.2;
const ringCircumference = 2 * Math.PI * ringRadius;
const ringDashArray = `${ringCircumference.toFixed(3)} ${ringCircumference.toFixed(3)}`;

const dropDocs = [
  { id: "d1", cls: "drop1" },
  { id: "d2", cls: "drop2" },
  { id: "d3", cls: "drop3" },
] as const;

const ejectDocs = [
  { id: "e1", cls: "eject1" },
  { id: "e2", cls: "eject2" },
  { id: "e3", cls: "eject3" },
] as const;

const reducedMotion = typeof window !== "undefined"
  && typeof window.matchMedia === "function"
  && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

const clipId = `archiveSlotClip-${props.id}`;
const archivingLabel = computed(() => props.config.archivingLabel || "归档");
const archivedLabel = computed(() => props.config.archivedLabel || "已归档");
const undoLabel = computed(() => props.config.undoLabel || "撤销");
const undoneLabel = computed(() => props.config.undoneLabel || "已撤销");
const countdownTotalMs = computed(() => Math.max(1200, props.config.countdownMs ?? 4000));

const phase = ref<ArchivePhase>(reducedMotion ? "countdown" : "entering");
const lidSettle = ref(false);
const undoBusy = ref(false);
const ringProgress = ref(1);

const trackRef = ref<HTMLElement>();
const pillWidth = ref<number>();
const hasMeasured = ref(false);

const isWarmPhase = computed(() =>
  phase.value === "countdown" || phase.value === "undoing" || phase.value === "done",
);
const showRing = computed(() => phase.value === "countdown");

const lidClass = computed(() => {
  if (reducedMotion) return "";
  if (phase.value === "entering") return "lidEnter";
  if (phase.value === "undoing") return "lidEject";
  if (lidSettle.value) return "lidSettle";
  return "";
});

// 12 点起顺时针消退：dashoffset 为负值使有效弧从 (1 - progress) 顺时针延伸回 12 点。
const ringDashOffset = computed(() => {
  const consumed = Math.min(1, Math.max(0, 1 - ringProgress.value));
  return (-consumed * ringCircumference).toFixed(3);
});

const pillStyle = computed(() => (
  pillWidth.value !== undefined
    ? { width: `${pillWidth.value}px` }
    : undefined
));

let hovered = false;
let focused = false;
let remainingMs = countdownTotalMs.value;
let lastTickAt = 0;
let rafId = 0;
let disposed = false;
const timers = new Set<ReturnType<typeof setTimeout>>();
let resizeObserver: ResizeObserver | undefined;

function schedule(fn: () => void, ms: number) {
  const handle = setTimeout(() => {
    timers.delete(handle);
    if (!disposed) fn();
  }, ms);
  timers.add(handle);
  return handle;
}

function clearAllTimers() {
  for (const handle of timers) clearTimeout(handle);
  timers.clear();
  if (rafId) {
    cancelAnimationFrame(rafId);
    rafId = 0;
  }
}

function measureWidth() {
  const el = trackRef.value;
  if (!el) return;
  const isWide = phase.value === "countdown" || phase.value === "undoing";
  const horizontalPadding = isWide ? 5 + 10 : 13 + 15;
  const next = Math.ceil(el.getBoundingClientRect().width) + horizontalPadding;
  if (next > 0) pillWidth.value = next;
}

function triggerLidSettle() {
  if (reducedMotion) return;
  lidSettle.value = true;
  schedule(() => {
    lidSettle.value = false;
  }, 280);
}

function stopCountdownLoop() {
  if (rafId) {
    cancelAnimationFrame(rafId);
    rafId = 0;
  }
}

function stepCountdown(now: number) {
  if (disposed || phase.value !== "countdown") {
    rafId = 0;
    return;
  }
  if (hovered || focused || undoBusy.value) {
    lastTickAt = now;
    rafId = 0;
    return;
  }
  const dt = Math.max(0, Math.min(100, now - lastTickAt));
  lastTickAt = now;
  remainingMs = Math.max(0, remainingMs - dt);
  ringProgress.value = remainingMs / countdownTotalMs.value;
  if (remainingMs <= 0) {
    rafId = 0;
    finishArchive();
    return;
  }
  rafId = requestAnimationFrame(stepCountdown);
}

function startCountdownLoop() {
  if (disposed || phase.value !== "countdown" || hovered || focused || undoBusy.value || rafId) return;
  lastTickAt = performance.now();
  rafId = requestAnimationFrame(stepCountdown);
}

function enterCountdown() {
  remainingMs = countdownTotalMs.value;
  ringProgress.value = 1;
  phase.value = "countdown";
  triggerLidSettle();
  startCountdownLoop();
}

function finishArchive() {
  if (phase.value !== "countdown") return;
  stopCountdownLoop();
  ringProgress.value = 0;
  phase.value = "done";
  try {
    props.config.onComplete?.();
  } catch {
    // 回调异常不阻塞通知收尾
  }
  schedule(() => {
    props.onClose(props.id);
  }, reducedMotion ? 900 : 1180);
}

async function handleUndo() {
  if (phase.value !== "countdown" || undoBusy.value) return;
  undoBusy.value = true;
  stopCountdownLoop();
  try {
    await props.config.onUndo();
  } catch {
    undoBusy.value = false;
    if (!disposed && phase.value === "countdown") startCountdownLoop();
    return;
  }
  if (disposed) return;

  if (reducedMotion) {
    phase.value = "undone";
    schedule(() => props.onClose(props.id), 450);
    return;
  }

  phase.value = "undoing";
  schedule(() => {
    phase.value = "undone";
    triggerLidSettle();
    schedule(() => {
      props.onClose(props.id);
    }, 520);
  }, 560);
}

function setPaused(source: "hover" | "focus", value: boolean) {
  if (source === "hover") hovered = value;
  else focused = value;
  if (hovered || focused) {
    stopCountdownLoop();
  } else {
    startCountdownLoop();
  }
}

function onFocusOut(event: FocusEvent) {
  const currentTarget = event.currentTarget as HTMLElement | null;
  const relatedTarget = event.relatedTarget as Node | null;
  if (currentTarget && relatedTarget && currentTarget.contains(relatedTarget)) return;
  setPaused("focus", false);
}

watch(phase, async () => {
  await nextTick();
  measureWidth();
  // 文字卷轴切换完后补测一次，确保胶囊宽度与新文案严丝合缝。
  schedule(measureWidth, 160);
});

onMounted(async () => {
  await nextTick();
  measureWidth();
  if (typeof ResizeObserver !== "undefined" && trackRef.value) {
    resizeObserver = new ResizeObserver(() => measureWidth());
    resizeObserver.observe(trackRef.value);
  }
  requestAnimationFrame(() => {
    if (!disposed) hasMeasured.value = true;
  });

  if (reducedMotion) {
    startCountdownLoop();
  } else {
    schedule(enterCountdown, 790);
  }
});

onBeforeUnmount(() => {
  disposed = true;
  clearAllTimers();
  resizeObserver?.disconnect();
});
</script>

<style scoped lang="scss">
.archiveToastPill {
  --pillBg: var(--uiBgElevated);
  --boxInk: var(--uiTextPrimary);
  --boxBody: color-mix(in oklch, var(--uiTextPrimary) 22%, var(--uiBgElevated));
  --docCutout: var(--uiBgElevated);
  --labelMuted: var(--uiTextSecondary);
  --labelStrong: var(--uiTextPrimary);
  --ringTrack: color-mix(in oklch, var(--uiWarningIcon) 22%, transparent);
  --sepDot: color-mix(in oklch, var(--uiWarningIcon) 44%, var(--uiWarningTint));

  position: relative;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  box-sizing: border-box;
  height: 42px;
  padding: 5px 15px 5px 13px;
  overflow: hidden;
  border-radius: var(--uiRadiusFull);
  background: var(--pillBg);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
  color: var(--labelStrong);
  font-family: var(--uiFontSans);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  pointer-events: auto;
  -webkit-user-select: none;
  user-select: none;
  transition:
    background-color 280ms var(--uiEaseOutExpo),
    padding 320ms var(--uiEaseOutExpo),
    color 240ms var(--uiEaseOutExpo);

  &.hasMeasured {
    transition:
      width 340ms var(--uiSpringSnappy, var(--uiEaseOutExpo)),
      background-color 280ms var(--uiEaseOutExpo),
      padding 320ms var(--uiEaseOutExpo),
      color 240ms var(--uiEaseOutExpo);
  }

  &.countdown,
  &.undoing {
    padding: 5px 10px 5px 5px;
  }

  &.isWarm {
    --pillBg: var(--uiWarningTint);
    --boxInk: var(--uiWarningIcon);
    --boxBody: color-mix(in oklch, var(--uiWarningIcon) 28%, var(--uiWarningTint));
    --docCutout: var(--uiWarningTint);
    --labelMuted: color-mix(in oklch, var(--uiWarningText) 80%, var(--uiWarningTint));
    --labelStrong: var(--uiWarningText);
  }

  .archiveTrack {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    width: max-content;
    white-space: nowrap;
  }

  .iconStage {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    width: 22px;
    height: 32px;
    transition: width 300ms var(--uiEaseOutExpo);

    &.withRing {
      width: 32px;
    }

    .archiveSvg {
      display: block;
      width: 32px;
      height: 32px;
      flex-shrink: 0;
    }

    .ringGroup {
      transform-box: view-box;
      transform-origin: 16px 16px;
      transform: scale(0.84);
      opacity: 0;
      transition:
        opacity 180ms var(--uiEaseOutExpo),
        transform 240ms var(--uiEaseOutExpo);

      &.visible {
        transform: scale(1);
        opacity: 1;
      }

      .ringTrack {
        stroke: var(--ringTrack);
      }

      .ringProgress {
        stroke: var(--uiWarningIcon);
      }
    }

    .boxBody {
      fill: var(--boxBody);
      transition: fill 260ms var(--uiEaseOutExpo);
    }

    .boxLid {
      fill: var(--boxInk);
      transition: fill 260ms var(--uiEaseOutExpo);
    }

    .boxHandle {
      stroke: var(--boxInk);
      transform-box: view-box;
      transform-origin: 16px 18.1px;
      transform: scaleX(1);
      opacity: 1;
      transition:
        stroke 260ms var(--uiEaseOutExpo),
        transform 140ms var(--uiEaseExit),
        opacity 120ms var(--uiEaseExit);

      &.hidden {
        transform: scaleX(0.15);
        opacity: 0;
      }
    }

    .boxCheck {
      stroke: var(--boxInk);
      stroke-dasharray: 11;
      stroke-dashoffset: 11;
      opacity: 0;
      transition:
        stroke-dashoffset 280ms var(--uiEaseOutExpo) 80ms,
        opacity 100ms var(--uiEaseOutExpo) 70ms;

      &.drawn {
        stroke-dashoffset: 0;
        opacity: 1;
      }
    }

    .lidPivot {
      transform-box: view-box;
      transform-origin: 8.8px 13.3px;

      &.lidEnter {
        animation: archiveLidEnter 780ms linear both;
      }

      &.lidEject {
        animation: archiveLidEject 560ms linear both;
      }

      &.lidSettle {
        animation: archiveLidSettle 260ms var(--uiEaseOutExpo) both;
      }
    }

    .docItem {
      transform-box: view-box;
      transform-origin: 0 0;
    }

    .docPaper {
      fill: var(--boxInk);
      transition: fill 240ms var(--uiEaseOutExpo);
    }

    .docLine {
      stroke: var(--docCutout);
      transition: stroke 240ms var(--uiEaseOutExpo);
    }

    .docsGroup.isDropping {
      .drop1 {
        animation: archiveDocDrop1 350ms cubic-bezier(0.32, 0.02, 0.68, 0.14) 115ms both;
      }

      .drop2 {
        animation: archiveDocDrop2 350ms cubic-bezier(0.32, 0.02, 0.68, 0.14) 220ms both;
      }

      .drop3 {
        animation: archiveDocDrop3 350ms cubic-bezier(0.32, 0.02, 0.68, 0.14) 325ms both;
      }
    }

    .docsGroup.isEjecting {
      .eject1 {
        animation: archiveDocEject1 360ms cubic-bezier(0.16, 1, 0.3, 1) 75ms both;
      }

      .eject2 {
        animation: archiveDocEject2 360ms cubic-bezier(0.16, 1, 0.3, 1) 170ms both;
      }

      .eject3 {
        animation: archiveDocEject3 360ms cubic-bezier(0.16, 1, 0.3, 1) 265ms both;
      }
    }
  }

  .textReel {
    position: relative;
    display: inline-flex;
    align-items: center;
    height: 26px;
    overflow: clip;

    .reelRow {
      display: inline-flex;
      align-items: center;
      gap: 6px;
      height: 26px;
      white-space: nowrap;

      .labelText {
        color: var(--labelStrong);
        font-weight: 500;
      }

      .labelMuted {
        color: var(--labelMuted);
        font-weight: 500;
      }

      .labelStrong {
        color: var(--labelStrong);
        font-weight: 600;
      }

      .sepDot {
        width: 3px;
        height: 3px;
        border-radius: 1px;
        background: var(--sepDot);
        flex-shrink: 0;
      }

      .undoButton {
        position: relative;
        display: inline-flex;
        align-items: center;
        justify-content: center;
        height: 24px;
        margin: 0;
        padding: 0 7px;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--labelStrong);
        font-family: inherit;
        font-size: inherit;
        font-weight: 600;
        line-height: 1;
        cursor: pointer;
        touch-action: manipulation;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationInstant) var(--uiEaseStandard),
          opacity var(--uiDurationFast) var(--uiEaseStandard);

        &:hover:not(:disabled) {
          background: color-mix(in oklch, var(--uiWarningIcon) 14%, transparent);
        }

        &:focus-visible {
          outline: none;
          background: color-mix(in oklch, var(--uiWarningIcon) 22%, transparent);
        }

        &:active:not(:disabled) {
          background: color-mix(in oklch, var(--uiWarningIcon) 22%, transparent);
          transform: scale(0.95);
        }

        &:disabled {
          opacity: 0.65;
          cursor: default;
        }

        @media (max-width: 640px), (hover: none) and (pointer: coarse) {
          &::before {
            position: absolute;
            top: 50%;
            left: 50%;
            width: max(100%, 44px);
            height: max(100%, 44px);
            transform: translate(-50%, -50%);
            content: "";
          }
        }
      }
    }
  }
}

.archiveRoll-enter-active {
  transition:
    transform 240ms var(--uiEaseOutExpo),
    opacity 200ms var(--uiEaseOutExpo);
}

.archiveRoll-leave-active {
  position: absolute;
  top: 0;
  left: 0;
  pointer-events: none;
  transition:
    transform 200ms var(--uiEaseOutExpo),
    opacity 160ms var(--uiEaseExit);
}

.archiveRoll-enter-from {
  transform: translate3d(0, 95%, 0);
  opacity: 0;
}

.archiveRoll-leave-to {
  transform: translate3d(0, -95%, 0);
  opacity: 0;
}

@keyframes archiveLidEnter {
  0% {
    transform: translate3d(0, 0, 0) rotate(0deg);
  }
  8% {
    transform: translate3d(0, 0, 0) rotate(0deg);
  }
  26% {
    transform: translate3d(-0.9px, -1.1px, 0) rotate(-112deg);
  }
  34% {
    transform: translate3d(-0.8px, -1.0px, 0) rotate(-104deg);
  }
  78% {
    transform: translate3d(-0.8px, -1.0px, 0) rotate(-105deg);
  }
  94% {
    transform: translate3d(0, 0, 0) rotate(3deg);
  }
  100% {
    transform: translate3d(0, 0, 0) rotate(0deg);
  }
}

@keyframes archiveLidEject {
  0% {
    transform: translate3d(0, 0, 0) rotate(0deg);
  }
  24% {
    transform: translate3d(-0.9px, -1.1px, 0) rotate(-112deg);
  }
  34% {
    transform: translate3d(-0.8px, -1.0px, 0) rotate(-105deg);
  }
  80% {
    transform: translate3d(-0.8px, -1.0px, 0) rotate(-105deg);
  }
  100% {
    transform: translate3d(0, 0, 0) rotate(0deg);
  }
}

@keyframes archiveLidSettle {
  0% {
    transform: rotate(0deg);
  }
  35% {
    transform: rotate(-11deg);
  }
  75% {
    transform: rotate(2deg);
  }
  100% {
    transform: rotate(0deg);
  }
}

@keyframes archiveDocDrop1 {
  0% {
    transform: translate3d(15.0px, -9.5px, 0) rotate(-14deg);
    opacity: 1;
  }
  100% {
    transform: translate3d(15.6px, 18.8px, 0) rotate(-4deg);
    opacity: 1;
  }
}

@keyframes archiveDocDrop2 {
  0% {
    transform: translate3d(17.3px, -9.5px, 0) rotate(13deg);
    opacity: 1;
  }
  100% {
    transform: translate3d(16.4px, 18.8px, 0) rotate(5deg);
    opacity: 1;
  }
}

@keyframes archiveDocDrop3 {
  0% {
    transform: translate3d(15.7px, -9.5px, 0) rotate(-9deg);
    opacity: 1;
  }
  100% {
    transform: translate3d(16.0px, 18.8px, 0) rotate(2deg);
    opacity: 1;
  }
}

@keyframes archiveDocEject1 {
  0% {
    transform: translate3d(15.6px, 18.2px, 0) rotate(-4deg);
    opacity: 1;
  }
  100% {
    transform: translate3d(14.4px, -10.5px, 0) rotate(-21deg);
    opacity: 1;
  }
}

@keyframes archiveDocEject2 {
  0% {
    transform: translate3d(16.5px, 18.2px, 0) rotate(8deg);
    opacity: 1;
  }
  100% {
    transform: translate3d(18.0px, -10.5px, 0) rotate(19deg);
    opacity: 1;
  }
}

@keyframes archiveDocEject3 {
  0% {
    transform: translate3d(15.8px, 18.2px, 0) rotate(-8deg);
    opacity: 1;
  }
  100% {
    transform: translate3d(16.0px, -10.5px, 0) rotate(-13deg);
    opacity: 1;
  }
}

@media (prefers-reduced-motion: reduce) {
  .archiveToastPill,
  .archiveToastPill.hasMeasured,
  .archiveToastPill .iconStage,
  .archiveToastPill .iconStage .ringGroup,
  .archiveToastPill .iconStage .boxBody,
  .archiveToastPill .iconStage .boxLid,
  .archiveToastPill .iconStage .boxHandle,
  .archiveToastPill .iconStage .boxCheck,
  .archiveToastPill .textReel .reelRow .undoButton,
  .archiveRoll-enter-active,
  .archiveRoll-leave-active {
    transition: none;
    animation: none;
  }

  .archiveRoll-enter-from,
  .archiveRoll-leave-to {
    transform: none;
  }
}
</style>
