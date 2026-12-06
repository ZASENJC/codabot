<template>
  <span
    ref="root"
    class="glowField"
    :class="{
      isOn: on,
      isLive: on && live,
      isRise: phase === 'rise',
      isEntering: phase === 'entering',
      isKeep: phase === 'entering' && keep,
      isPaused: paused,
      isDormant: dormant,
    }"
    aria-hidden="true">
    <span class="glowRest">
      <span class="glowLevel">
        <span ref="breath" class="glowBreath">
          <i v-for="cloud in clouds" :key="cloud.name" class="glowCloud" :style="cloud.style" />
        </span>
      </span>
    </span>
    <span v-if="phase === 'entering' && cometPath" :key="cometRun" class="glowComets">
      <i v-for="tail in cometTails" :key="tail.lag" class="glowComet isTail" :style="[tail.style, { offsetPath: cometPath }]" />
      <i class="glowComet isHead" :style="{ offsetPath: cometPath }" />
    </span>
  </span>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import { prefersReducedMotion, readDurationToken, startGlowBreath } from "./glowBreath";

// 设计规范 §9.4 G2 光云（D59、D66）：以 Harness 输入浮岛光云为起点改良的共享组件。
// 放在浮岛卡片下方（宿主让卡片实体层盖住它），宿主负责定位与层级，本组件铺满宿主（inset: 0）。
// - on：光云亮着；由暗转亮时从底边中点向两侧铺开，转暗时缓慢淡出。
// - live：AI 回复中，满档并以底边为原点外扩。
// - enter()：从其他一级入口切入时播放一次入场光晕：光藏在卡片下沿内侧绕行，只露出映在背景上的外圈。
const props = withDefaults(defineProps<{ on: boolean; live?: boolean; radius?: number }>(), { live: false, radius: undefined });

const root = ref<HTMLElement>();
const breath = ref<HTMLElement>();
const phase = ref<"idle" | "rise" | "entering">("idle");
const keep = ref(false);
const paused = ref(false);
const dormant = ref(!props.on);
const cometPath = ref("");
const cometRun = ref(0);
let phaseTimer: ReturnType<typeof setTimeout> | undefined;
let dormantTimer: ReturnType<typeof setTimeout> | undefined;
let stopBreath: (() => void) | undefined;

const supportsOffsetPath = typeof CSS !== "undefined" && Boolean(CSS.supports?.("offset-path", "path(\"M0 0H1\")"));

// 五团光云：宽为宿主宽度百分比、高为 px，中心贴着底边；每团的位移 / 缩放 / 透明度三条往复周期互不相同。
const cloudSpecs = [
  { name: "a", place: { left: "-18px" }, bottom: -34, width: "40%", height: 70, dx: 7, tx: 11.3, ts: 7.3, to: 5.9, o0: 0.72, o1: 1 },
  { name: "b", place: { left: "14%" }, bottom: -36, width: "36%", height: 66, dx: 12, tx: 13.7, ts: 8.9, to: 6.7, o0: 0.66, o1: 1 },
  { name: "c", place: { left: "44%" }, bottom: -37, width: "40%", height: 68, dx: 11, tx: 16.9, ts: 10.3, to: 7.1, o0: 0.68, o1: 0.98 },
  { name: "d", place: { right: "-18px" }, bottom: -33, width: "36%", height: 68, dx: 6, tx: 9.7, ts: 6.1, to: 8.3, o0: 0.72, o1: 0.98 },
  { name: "e", place: { left: "30%" }, bottom: -35, width: "36%", height: 64, dx: 20, tx: 19.3, ts: 11.9, to: 9.1, o0: 0.55, o1: 0.9 },
];

// 每次挂载随机相位：三条动画各取一个负延迟。
const clouds = cloudSpecs.map(spec => ({
  name: spec.name,
  style: {
    ...spec.place,
    bottom: `${spec.bottom}px`,
    width: spec.width,
    height: `${spec.height}px`,
    "--dx": `${spec.dx}px`,
    "--tx": `${spec.tx}s`,
    "--ts": `${spec.ts}s`,
    "--to": `${spec.to}s`,
    "--o0": spec.o0,
    "--o1": spec.o1,
    animationDelay: [spec.tx, spec.ts, spec.to].map(period => `${(-Math.random() * period).toFixed(2)}s`).join(", "),
  },
}));

// 入场光晕的四团余光：越靠后越大、越淡、出发越晚；彼此大幅重叠，连成一片拖影而不是一条光带。
const cometTailAlpha = [0.62, 0.44, 0.28, 0.16];
const cometTails = [4, 3, 2, 1].map(step => ({
  lag: step * 60,
  style: {
    "--lag": `${step * 60}ms`,
    "--alpha": cometTailAlpha[step - 1],
    width: `${104 + step * 16}px`,
    height: `${84 + step * 8}px`,
  },
}));

// 沿宿主真实圆角轮廓内缩 min(16px, 高度 × 25%)：光心藏在卡片实体层下，只有溢出卡片的外圈映在背景上，
// 转角处不会贴着边转出一道光条。从左侧中点出发，顺时针经过顶边与右侧，落到底边中点。
function measureCometPath() {
  const element = root.value;
  if (!element) return "";
  const width = element.offsetWidth;
  const height = element.offsetHeight;
  if (width <= 0 || height <= 0) return "";
  const hostRadius = props.radius ?? (parseFloat(getComputedStyle(element.parentElement ?? element).borderTopLeftRadius) || 28);
  const inset = Math.min(16, height * 0.25);
  const round = (value: number) => +value.toFixed(1);
  const left = inset;
  const top = inset;
  const right = width - inset;
  const bottom = height - inset;
  const radius = Math.max(0, Math.min(hostRadius - inset, (bottom - top) / 2, (right - left) / 2));
  return `path("M${round(left)} ${round(height / 2)} V${round(top + radius)} A${round(radius)} ${round(radius)} 0 0 1 ${round(left + radius)} ${round(top)} H${round(right - radius)} A${round(radius)} ${round(radius)} 0 0 1 ${round(right)} ${round(top + radius)} V${round(bottom - radius)} A${round(radius)} ${round(radius)} 0 0 1 ${round(right - radius)} ${round(bottom)} H${round(width / 2)}")`;
}

function settleLater(ms: number) {
  clearTimeout(phaseTimer);
  phaseTimer = setTimeout(() => {
    phaseTimer = undefined;
    phase.value = "idle";
    keep.value = false;
  }, ms);
}

function rise() {
  const element = root.value;
  if (!element || prefersReducedMotion()) return;
  phase.value = "rise";
  settleLater(readDurationToken(element, "--uiGlowSpread", 900) + 120);
}

// 入场光晕：光云原本亮着时绕行期间不熄灭，只在落地时鼓起一下；不支持 offset-path 时改为从底边铺开。
function enter() {
  const element = root.value;
  if (!element || prefersReducedMotion()) return;
  const wasOn = props.on && !dormant.value;
  dormant.value = false;
  const path = supportsOffsetPath ? measureCometPath() : "";
  if (!path) {
    if (!wasOn) rise();
    return;
  }
  cometPath.value = path;
  cometRun.value += 1;
  keep.value = wasOn;
  phase.value = "entering";
  const comet = readDurationToken(element, "--uiGlowComet", 1400);
  const spread = readDurationToken(element, "--uiGlowSpread", 900);
  settleLater(comet * 0.72 + spread + 160);
}

function syncBreath(on: boolean) {
  if (on) {
    if (!stopBreath && breath.value) stopBreath = startGlowBreath(breath.value, "layer", value => { paused.value = value; });
    return;
  }
  stopBreath?.();
  stopBreath = undefined;
}

watch(() => props.on, (on, was) => {
  clearTimeout(dormantTimer);
  dormantTimer = undefined;
  if (on && !was) {
    dormant.value = false;
    syncBreath(true);
    if (phase.value !== "entering") rise();
    return;
  }
  if (!on && was) {
    clearTimeout(phaseTimer);
    phaseTimer = undefined;
    phase.value = "idle";
    keep.value = false;
    // 等淡出走完再停呼吸与漂移，免得最后一段光突然定住。
    const fade = root.value ? readDurationToken(root.value, "--uiGlowFade", 900) : 900;
    dormantTimer = setTimeout(() => {
      dormantTimer = undefined;
      dormant.value = true;
      syncBreath(false);
    }, fade + 60);
  }
});

onMounted(() => {
  if (props.on) syncBreath(true);
});

onBeforeUnmount(() => {
  clearTimeout(phaseTimer);
  clearTimeout(dormantTimer);
  syncBreath(false);
});

defineExpose({ enter });
</script>

<style scoped lang="scss">
.glowField {
  position: absolute;
  inset: 0;
  z-index: 0;
  overflow: visible;
  pointer-events: none;
}

.glowRest,
.glowLevel,
.glowBreath,
.glowComets {
  position: absolute;
  inset: 0;
  pointer-events: none;
}

// 亮起与熄灭：转暗走 --uiGlowFade 慢慢淡出（像一次长呼气）；亮起的铺开由动画负责。
.glowRest {
  opacity: 0;
  transform-origin: 50% 100%;
  transition: opacity var(--uiGlowFade) cubic-bezier(0.4, 0, 0.2, 1);
}

.isOn .glowRest {
  opacity: 1;
  transition-duration: 400ms;
}

.isRise .glowRest {
  animation: glowSpread var(--uiGlowSpread) cubic-bezier(0.22, 1, 0.36, 1) both;
}

.isEntering .glowRest {
  animation: glowSpread var(--uiGlowSpread) cubic-bezier(0.22, 1, 0.36, 1) calc(var(--uiGlowComet) * 0.72) both;
}

.isEntering.isKeep .glowRest {
  animation-name: glowSwell;
}

// 强弱：静息整层 × --uiGlowRest；悬停与聚焦渐变到满档；AI 回复中满档并外扩。
.glowLevel {
  opacity: var(--uiGlowRest);
  transform-origin: 50% 100%;
  transition:
    opacity var(--uiGlowLevelDuration) var(--uiEaseStandard),
    transform 700ms var(--uiEaseStandard);
}

:hover > .glowField .glowLevel,
:focus-within > .glowField .glowLevel,
.isLive .glowLevel {
  opacity: 1;
}

.isLive .glowLevel {
  transform: var(--uiGlowLiveSpread);
}

.glowBreath {
  transform-origin: 50% 100%;
}

.glowCloud {
  position: absolute;
  border-radius: var(--uiRadiusFull);
  background: radial-gradient(
    ellipse 50% 50% at 50% 50%,
    var(--uiGlowCore) 0%,
    var(--uiGlowMid) 30%,
    var(--uiGlowSoft) 56%,
    transparent 76%
  );
  will-change: translate, scale, opacity;
  // 三条往复动画分别写在 translate / scale / opacity 三个独立属性上，互不覆盖。
  animation:
    glowDriftX var(--tx) ease-in-out infinite alternate,
    glowDriftScale var(--ts) ease-in-out infinite alternate,
    glowDriftOpacity var(--to) ease-in-out infinite alternate;
}

.isPaused .glowCloud,
.isDormant .glowCloud {
  animation-play-state: paused;
}

.isDormant .glowRest {
  visibility: hidden;
}

.glowComet {
  position: absolute;
  top: 0;
  left: 0;
  border-radius: var(--uiRadiusFull);
  opacity: 0;
  offset-anchor: 50% 50%;
  offset-distance: 0%;
  // 圆形柔光不随切线转向，转角处只是缓缓换个方向溢出。
  offset-rotate: 0deg;
  will-change: offset-distance, opacity, transform;
  animation:
    glowCometGlide var(--uiGlowComet) var(--uiGlowCometEase) var(--lag, 0ms) both,
    glowCometTail var(--uiGlowComet) linear var(--lag, 0ms) both;

  // 与光云同一组浓度：像光云里的一团光在卡片下绕了一圈。
  &.isHead {
    width: 104px;
    height: 84px;
    background: radial-gradient(
      ellipse 50% 50% at 50% 50%,
      var(--uiGlowCore) 0%,
      var(--uiGlowMid) 30%,
      var(--uiGlowSoft) 56%,
      transparent 76%
    );
  }

  &.isTail {
    background: radial-gradient(
      ellipse 50% 50% at 50% 50%,
      var(--uiGlowMid) 0%,
      var(--uiGlowSoft) 50%,
      transparent 76%
    );
  }
}

@keyframes glowDriftX {
  from { translate: calc(var(--dx) * -1) 0; }
  to { translate: var(--dx) 0; }
}

@keyframes glowDriftScale {
  from { scale: 0.95 1.04; }
  to { scale: 1.07 0.94; }
}

@keyframes glowDriftOpacity {
  from { opacity: var(--o0); }
  to { opacity: var(--o1); }
}

@keyframes glowSpread {
  from {
    opacity: 0;
    transform: scale(0.16, 0.55);
  }

  to {
    opacity: 1;
    transform: none;
  }
}

@keyframes glowSwell {
  0%,
  100% { transform: none; }
  40% { transform: scale(1.05, 1.3); }
}

@keyframes glowCometGlide {
  from { offset-distance: 0%; }
  to { offset-distance: 100%; }
}

// 落地时横向摊开到 1.7 倍并淡出。
@keyframes glowCometTail {
  0% {
    opacity: 0;
    transform: scale(0.5, 0.7);
  }

  12%,
  72% {
    opacity: var(--alpha, 1);
    transform: none;
  }

  100% {
    opacity: 0;
    transform: scale(1.7, 0.8);
  }
}

// 减弱动效：没有入场光晕，不漂移、不呼吸，直接停在静息强度。
@media (prefers-reduced-motion: reduce) {
  .glowRest,
  .glowLevel {
    transition: none;
  }

  .isRise .glowRest,
  .isEntering .glowRest,
  .glowCloud,
  .glowComet {
    animation: none;
  }

  .glowComets {
    display: none;
  }
}

// 减弱透明度与强制配色：关闭光云，宿主浮岛回到 Float 阴影。
@media (prefers-reduced-transparency: reduce), (forced-colors: active) {
  .glowField {
    display: none;
  }
}
</style>
