<template>
  <div
    ref="rootEl"
    class="imageGenCard"
    :style="rootStyle"
    role="status"
    :aria-label="status || '正在生成图片'"
    aria-busy="true">
    <div v-if="status" class="statusRow">
      <svg class="dotLoader" viewBox="0 0 24 24" aria-hidden="true">
        <circle ref="dot0" cx="6.8" cy="12" r="2.05" fill="currentColor" />
        <circle ref="dot1" cx="12" cy="12" r="2.05" fill="currentColor" />
        <circle ref="dot2" cx="17.2" cy="12" r="2.05" fill="currentColor" />
      </svg>
      <div class="statusTextWrap">
        <span
          ref="statusTextEl"
          class="statusText"
          :class="{ wipingOut: statusWipingOut }"
          :title="displayedStatus">
          {{ displayedStatus }}
        </span>
      </div>
    </div>

    <div
      ref="frameEl"
      class="cardFrame"
      :class="{ fallbackMode: useFallback }"
      :style="frameStyle"
      aria-hidden="true">
      <canvas v-if="!useFallback" ref="canvasEl" class="cardCanvas" />
      <div v-else class="fallbackSurface" />
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { parseAspectRatioValue } from "./imageGenMeta";

// 跨产品共用的会话图片生成占位动效（Coda Bot / Coda Harness / Coda for Science）：
// - WebGL2 渲染 5.0 秒无缝循环的三段斜向液态折射光带 + 约 10.5° 旋转的六边形 RGB 三色色散圆点阵；
// - 通过预乘透明羽化边缘自然融入不同底板（画布、卡片或 macOS 毛玻璃），自动响应浅 / 深双模式；
// - 顶部可选附带三点形变加载图标与左向右渐变擦除状态文案；
// - 遵循 prefers-reduced-motion（渲染单帧静图、零 rAF）、离屏 / 后台 / macLiveResizing 自动停帧，WebGL2 不可用时降级 CSS 材质。
const props = withDefaults(defineProps<{
  status?: string;
  aspectRatio?: string | number;
  active?: boolean;
  maxWidth?: string;
}>(), {
  status: "",
  aspectRatio: 1,
  active: true,
  maxWidth: "320px",
});

const periodSeconds = 5.0;
const staticReducedTime = 1.45;
const targetDotPitchPx = 6.4;

const rootEl = ref<HTMLElement>();
const frameEl = ref<HTMLElement>();
const canvasEl = ref<HTMLCanvasElement>();
const statusTextEl = ref<HTMLElement>();
const dot0 = ref<SVGCircleElement>();
const dot1 = ref<SVGCircleElement>();
const dot2 = ref<SVGCircleElement>();

const useFallback = ref(false);
const displayedStatus = ref(props.status);
const statusWipingOut = ref(false);

const resolvedAspect = computed(() => parseAspectRatioValue(props.aspectRatio) ?? 1);
const rootStyle = computed(() => ({
  "--cardMaxWidth": props.maxWidth || "320px",
}));
const frameStyle = computed(() => ({
  aspectRatio: `${resolvedAspect.value.toFixed(4)}`,
}));

// ---------- 状态文案左向右渐变遮罩切换 ----------
let wipeRaf = 0;

function cancelStatusWipe() {
  if (wipeRaf) {
    cancelAnimationFrame(wipeRaf);
    wipeRaf = 0;
  }
}

function setStatusMask(percent: number) {
  const el = statusTextEl.value;
  if (!el) return;
  const value = `${percent.toFixed(2)}% 0%`;
  el.style.webkitMaskPosition = value;
  el.style.maskPosition = value;
}

function prefersReducedMotion(): boolean {
  return typeof window !== "undefined" && Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches);
}

watch(() => props.status, nextStatus => {
  cancelStatusWipe();
  if (!nextStatus || !displayedStatus.value || prefersReducedMotion()) {
    displayedStatus.value = nextStatus;
    statusWipingOut.value = false;
    setStatusMask(0);
    return;
  }
  if (nextStatus === displayedStatus.value) return;

  const startAt = performance.now();
  const outMs = 300;
  const holdMs = 80;
  const inMs = 340;
  let swapped = false;

  statusWipingOut.value = true;
  setStatusMask(100);

  const step = (now: number) => {
    const dt = now - startAt;
    if (dt < outMs) {
      const p = dt / outMs;
      const eased = p * p * (3 - 2 * p);
      setStatusMask(100 * (1 - eased));
      wipeRaf = requestAnimationFrame(step);
    } else if (dt < outMs + holdMs) {
      setStatusMask(0);
      if (!swapped) {
        swapped = true;
        displayedStatus.value = nextStatus;
        statusWipingOut.value = false;
        setStatusMask(100);
      }
      wipeRaf = requestAnimationFrame(step);
    } else if (dt < outMs + holdMs + inMs) {
      if (!swapped) {
        swapped = true;
        displayedStatus.value = nextStatus;
        statusWipingOut.value = false;
      }
      const p = (dt - outMs - holdMs) / inMs;
      const eased = 1 - Math.pow(1 - p, 2.2);
      setStatusMask(100 * (1 - eased));
      wipeRaf = requestAnimationFrame(step);
    } else {
      statusWipingOut.value = false;
      setStatusMask(0);
      wipeRaf = 0;
    }
  };

  wipeRaf = requestAnimationFrame(step);
});

// ---------- 三点形变加载图标（波浪 <-> 旋转脉冲等边三角形） ----------
function smoothstep(edge0: number, edge1: number, x: number): number {
  const t = Math.max(0, Math.min(1, (x - edge0) / (edge1 - edge0)));
  return t * t * (3 - 2 * t);
}

function updateDotLoader(t: number) {
  const circles = [dot0.value, dot1.value, dot2.value];
  if (!circles[0] || !circles[1] || !circles[2]) return;

  const cycle = 7.2;
  const u = ((t % cycle) + cycle) % cycle;
  let morph = 0;
  if (u >= 2.8 && u < 3.25) morph = smoothstep(2.8, 3.25, u);
  else if (u >= 3.25 && u < 6.75) morph = 1;
  else if (u >= 6.75) morph = 1 - smoothstep(6.75, 7.2, u);

  const triT = Math.max(0, u - 2.8);
  const pulsePhase = (triT / 0.85) % 1.0;
  const dip = Math.exp(-Math.pow((pulsePhase - 0.55) / 0.14, 2));
  const radius = 5.2 - 3.95 * dip;
  const rot = -Math.PI * 0.5 + triT * 1.65;

  for (let i = 0; i < 3; i++) {
    const waveX = 12 + (i - 1) * 5.1;
    const waveY = 12 + Math.sin(t * 5.2 - i * 1.15) * 3.0;
    const ang = rot + i * ((Math.PI * 2) / 3);
    const triX = 12 + Math.cos(ang) * radius;
    const triY = 12 + Math.sin(ang) * radius;
    const cx = waveX * (1 - morph) + triX * morph;
    const cy = waveY * (1 - morph) + triY * morph;
    circles[i]!.setAttribute("cx", cx.toFixed(2));
    circles[i]!.setAttribute("cy", cy.toFixed(2));
  }
}

// ---------- WebGL2 色散六边形点阵波纹着色器 ----------
const vsSource = `#version 300 es
  const vec2 verts[3] = vec2[](
    vec2(-1.0, -1.0),
    vec2( 3.0, -1.0),
    vec2(-1.0,  3.0)
  );
  out vec2 vUv;
  void main() {
    vec2 p = verts[gl_VertexID];
    vUv = p * 0.5 + 0.5;
    gl_Position = vec4(p, 0.0, 1.0);
  }
`;

const fsSource = `#version 300 es
  precision highp float;

  in vec2 vUv;
  out vec4 fragColor;

  uniform float uTime;
  uniform float uDensity;
  uniform float uAspect;
  uniform float uLightMode;

  const float TAU = 6.28318530718;
  const float PERIOD = 5.0;

  float sdRoundedBox(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + r;
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r;
  }

  float cyclicDist(float u, float u0) {
    float d = u - u0;
    d -= floor(d + 0.5);
    return d;
  }

  vec2 waveSweep(
    vec2 p,
    float u,
    float centerU,
    float halfDur,
    vec2 dir,
    float startPos,
    float endPos,
    float width,
    float bendAmp,
    float bendFreq,
    float bendPhase,
    float secondaryBend
  ) {
    float dt = cyclicDist(u, centerU);
    float normT = dt / halfDur;
    if (abs(normT) > 1.32) return vec2(0.0);

    float travel = clamp(normT * 0.5 + 0.5, 0.0, 1.0);
    float pos = mix(startPos, endPos, travel);

    vec2 perp = vec2(-dir.y, dir.x);
    float along = dot(p, dir);
    float across = dot(p, perp);

    float curve =
      bendAmp * sin(across * bendFreq + bendPhase + travel * 1.8) +
      secondaryBend * cos(across * (bendFreq * 1.45) - bendPhase * 1.1 - travel * 1.3);

    float dist = along - pos + curve;
    float w = width * (1.0 + 0.08 * sin(across * 1.4 + travel * 2.2));
    float ridge = exp(-(dist * dist) / (2.0 * w * w));
    float env = smoothstep(1.28, 0.54, abs(normT));
    float h = ridge * env;
    float lum = smoothstep(0.05, 0.90, h);
    return vec2(h, lum);
  }

  vec2 evalSurface(vec2 p, float t) {
    float u = fract(t / PERIOD);
    float phase = u * TAU;

    vec2 flowP = p + 0.055 * vec2(
      sin(p.y * 1.45 + phase + 0.35),
      cos(p.x * 1.40 - phase + 0.85)
    );

    vec2 s1 = waveSweep(
      flowP, u,
      0.285, 0.185,
      normalize(vec2(0.95, 1.00)),
      -1.45, 1.48,
      0.40,
      0.14, 1.45, 0.35, 0.05
    );

    vec2 s2 = waveSweep(
      flowP, u,
      0.630, 0.180,
      normalize(vec2(1.00, 0.78)),
      -1.46, 1.48,
      0.38,
      0.18, 1.65, 2.05, -0.065
    );

    vec2 s3 = waveSweep(
      flowP, u,
      0.960, 0.185,
      normalize(vec2(0.56, -1.00)),
      -1.40, 1.45,
      0.39,
      0.15, 1.55, -1.15, 0.055
    );

    float cornerWave = 0.0;
    {
      float dt2 = cyclicDist(u, 0.72);
      float env2 = smoothstep(0.18, 0.03, abs(dt2));
      float rimArc = exp(-pow((dot(flowP, normalize(vec2(0.42, 1.0))) - 0.96 + 0.14 * sin(flowP.x * 2.0)) / 0.25, 2.0));
      cornerWave = rimArc * env2 * 0.70;
    }

    float h = 1.0 - (1.0 - s1.x) * (1.0 - s2.x) * (1.0 - s3.x) * (1.0 - cornerWave);
    float lum = 1.0 - (1.0 - s1.y) * (1.0 - s2.y) * (1.0 - s3.y) * (1.0 - smoothstep(0.10, 0.88, cornerWave));

    float cloth = 0.06 * sin(p.x * 1.7 + p.y * 1.4 - phase) * cos(p.x * 1.3 - p.y * 1.8 + phase);
    h += cloth * (0.20 + 0.80 * h);

    return vec2(h, lum);
  }

  float hexDotGrid(vec2 metricP, float density) {
    const float c = 0.983255;
    const float s = 0.182236;
    vec2 rp = mat2(c, -s, s, c) * metricP;
    vec2 uv = rp * (density * 0.5);

    const vec2 r = vec2(1.0, 1.7320508);
    const vec2 h = r * 0.5;
    vec2 a = mod(uv, r) - h;
    vec2 b = mod(uv - h, r) - h;
    vec2 gv = dot(a, a) < dot(b, b) ? a : b;
    float d = length(gv);

    float fw = fwidth(d);
    float outerR = 0.275 + max(0.052, fw * 1.05);
    float innerR = 0.140 - min(0.050, fw * 0.35);
    float dotBody = smoothstep(outerR, innerR, d);
    return dotBody * dotBody * (3.0 - 2.0 * dotBody);
  }

  vec2 softClampLen(vec2 v, float maxLen) {
    float l = length(v);
    if (l < 1e-5) return v;
    return v * (maxLen * tanh(l / maxLen) / l);
  }

  // 返回 vec2(smoothGlow, dotContrib) 供深浅双模式合成
  vec2 evalChannel(vec2 p, vec2 aspectScale, vec2 baseRefract, vec2 chromaDot, vec2 chromaEnv, float t) {
    vec2 dotMetric = (p + baseRefract) * aspectScale + chromaDot;
    float dotMask = hexDotGrid(dotMetric, uDensity);

    vec2 envUv = p + baseRefract * 0.30 + chromaEnv;
    float lum = clamp(evalSurface(envUv, t).y, 0.0, 1.0);

    float smoothGlow = pow(lum, 1.52);
    float dotContrib = pow(lum, 0.90) * dotMask;
    return vec2(smoothGlow, dotContrib);
  }

  void main() {
    vec2 p = vUv * 2.0 - 1.0;
    float aspect = max(uAspect, 0.25);
    // 保持圆点在任意画幅下都是正圆、圆角在横竖边等距
    vec2 aspectScale = aspect >= 1.0 ? vec2(aspect, 1.0) : vec2(1.0, 1.0 / aspect);

    const float eps = 0.008;
    vec2 sC = evalSurface(p, uTime);
    float hL = evalSurface(p - vec2(eps, 0.0), uTime).x;
    float hR = evalSurface(p + vec2(eps, 0.0), uTime).x;
    float hD = evalSurface(p - vec2(0.0, eps), uTime).x;
    float hU = evalSurface(p + vec2(0.0, eps), uTime).x;
    vec2 grad = vec2(hR - hL, hU - hD) / (2.0 * eps);

    float phase = fract(uTime / PERIOD) * TAU;
    vec2 slopeRefract = softClampLen(grad * 0.044, 0.075);
    vec2 clothCurve = 0.052 * vec2(
      sin(p.y * 1.35 + p.x * 0.55 + phase),
      cos(p.x * 1.30 - p.y * 0.55 - phase)
    ) * (0.25 + 0.75 * sC.x);
    vec2 domeDisp = -p * dot(p, p) * 0.025;
    vec2 baseRefract = slopeRefract + clothCurve + domeDisp;

    float pitch = 2.0 / uDensity;
    vec2 bodyShift = vec2(
      sin(p.x * 1.55 - p.y * 1.25 + phase + 0.55),
      cos(p.x * 1.20 + p.y * 1.65 - phase - 0.35)
    );
    vec2 rawChroma =
      grad * (pitch * 0.32) +
      bodyShift * (pitch * 0.44) * (0.50 + 0.50 * sC.y) +
      domeDisp * 0.18;
    vec2 chromaDot = softClampLen(rawChroma, pitch * 0.48);

    const mat2 triadRot = mat2(0.92718, -0.37461, 0.37461, 0.92718);
    vec2 chromaDotR = chromaDot;
    vec2 chromaDotB = -(triadRot * chromaDot) * 1.06;

    vec2 envFlow = vec2(cos(phase - 0.8), sin(phase - 0.8)) * 0.016;
    vec2 chromaEnvR = softClampLen( grad * 0.020 + envFlow * 0.40, 0.040);
    vec2 chromaEnvB = softClampLen(-grad * 0.015 - envFlow * 0.60, 0.040);

    vec2 rPair = evalChannel(p, aspectScale, baseRefract, chromaDotR, chromaEnvR, uTime);
    vec2 gPair = evalChannel(p, aspectScale, baseRefract, vec2(0.0),  vec2(0.0),  uTime);
    vec2 bPair = evalChannel(p, aspectScale, baseRefract, chromaDotB, chromaEnvB, uTime);

    vec3 glowVec = vec3(rPair.x, gPair.x, bPair.x);
    vec3 dotVec = vec3(rPair.y, gPair.y, bPair.y);

    // 深色模式：深石墨卡面 (#1A1B20) + 珠光银灰波带 + 高亮 RGB 六边形色散圆点
    vec3 darkBase = vec3(26.0 / 255.0, 27.0 / 255.0, 32.0 / 255.0);
    vec3 darkCol = darkBase + glowVec * 0.258 + dotVec * 0.445;

    // 浅色模式：冷银瓷雾底面 (#E7ECF2) + 亮白珠光波带 + 棱镜减色 CMY/RGB 微色散圆点
    vec3 lightBase = vec3(231.0 / 255.0, 236.0 / 255.0, 242.0 / 255.0);
    vec3 lightSheen = vec3(1.0) - lightBase;
    vec3 prismInk = vec3(
      dotVec.g * 0.30 + dotVec.b * 0.38,
      dotVec.r * 0.32 + dotVec.b * 0.26,
      dotVec.r * 0.36 + dotVec.g * 0.22
    );
    vec3 lightCol = lightBase + lightSheen * (glowVec * 0.72) - prismInk * 0.72;

    vec3 baseCol = mix(darkBase, lightBase, uLightMode);
    vec3 cardCol = clamp(mix(darkCol, lightCol, uLightMode), 0.0, 1.0);

    // 等距圆角矩形 SDF + 边缘柔和羽化（预乘透明输出，无底色接缝）
    vec2 metricP = p * aspectScale;
    vec2 boxHalf = aspectScale - vec2(0.046);
    float minHalf = min(boxHalf.x, boxHalf.y);
    float cornerR = minHalf * 0.268;
    float dCard = sdRoundedBox(metricP, boxHalf, cornerR);

    float outerMask = smoothstep(0.036, -0.036, dCard);
    float innerVelvet = smoothstep(0.020, -0.068, dCard);
    vec3 finalCard = mix(baseCol, cardCol, mix(0.28, 1.0, innerVelvet));

    fragColor = vec4(finalCard * outerMask, outerMask);
  }
`;

let gl: WebGL2RenderingContext | null = null;
let program: WebGLProgram | null = null;
let vao: WebGLVertexArrayObject | null = null;
let uTimeLoc: WebGLUniformLocation | null = null;
let uDensityLoc: WebGLUniformLocation | null = null;
let uAspectLoc: WebGLUniformLocation | null = null;
let uLightModeLoc: WebGLUniformLocation | null = null;

let rafId = 0;
let lastNowMs = 0;
let elapsedSec = 0;
let currentDensity = 48.0;
let isLightMode = false;
let isVisible = true;
let isReduced = false;
let contextLost = false;
let boundCanvas: HTMLCanvasElement | undefined;
let resizeObserver: ResizeObserver | undefined;
let intersectionObserver: IntersectionObserver | undefined;
let classObserver: MutationObserver | undefined;
let motionMedia: MediaQueryList | undefined;

function readDocumentFlags() {
  if (typeof document === "undefined") return;
  const cls = document.documentElement.classList;
  isLightMode = !cls.contains("dark");
}

function isLiveResizing(): boolean {
  if (typeof document === "undefined") return false;
  const cls = document.documentElement.classList;
  return cls.contains("macLiveResizing") || cls.contains("panelResizing");
}

function shouldRunLoop(): boolean {
  if (useFallback.value || contextLost || !gl || !program) return false;
  if (!props.active || isReduced || !isVisible) return false;
  if (typeof document !== "undefined" && document.hidden) return false;
  if (isLiveResizing()) return false;
  return true;
}

function compileShader(context: WebGL2RenderingContext, type: number, source: string): WebGLShader {
  const shader = context.createShader(type);
  if (!shader) throw new Error("Failed to allocate WebGL shader");
  context.shaderSource(shader, source);
  context.compileShader(shader);
  if (!context.getShaderParameter(shader, context.COMPILE_STATUS)) {
    const log = context.getShaderInfoLog(shader) || "Shader compile error";
    context.deleteShader(shader);
    throw new Error(log);
  }
  return shader;
}

function syncCanvasSize() {
  const canvas = canvasEl.value;
  const frame = frameEl.value;
  if (!canvas || !frame || !gl) return;
  const rect = frame.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return;
  const dpr = Math.min(window.devicePixelRatio || 1, 2);
  const width = Math.max(1, Math.round(rect.width * dpr));
  const height = Math.max(1, Math.round(rect.height * dpr));
  if (canvas.width !== width || canvas.height !== height) {
    canvas.width = width;
    canvas.height = height;
  }
  const minDim = Math.min(rect.width, rect.height);
  currentDensity = Math.max(24, Math.min(72, minDim / targetDotPitchPx));
  gl.viewport(0, 0, width, height);
}

function drawFrame(timeSec: number) {
  if (!gl || !program || !vao || contextLost) return;
  gl.useProgram(program);
  gl.bindVertexArray(vao);
  gl.uniform1f(uTimeLoc, timeSec);
  gl.uniform1f(uDensityLoc, currentDensity);
  gl.uniform1f(uAspectLoc, resolvedAspect.value);
  gl.uniform1f(uLightModeLoc, isLightMode ? 1.0 : 0.0);
  gl.clearColor(0, 0, 0, 0);
  gl.clear(gl.COLOR_BUFFER_BIT);
  gl.drawArrays(gl.TRIANGLES, 0, 3);
  if (props.status) updateDotLoader(timeSec);
}

function stopLoop() {
  if (rafId) {
    cancelAnimationFrame(rafId);
    rafId = 0;
  }
  lastNowMs = 0;
}

function tick(nowMs: number) {
  rafId = 0;
  if (!shouldRunLoop()) return;
  const dt = lastNowMs > 0 ? Math.min(0.05, Math.max(0, (nowMs - lastNowMs) / 1000)) : 0;
  lastNowMs = nowMs;
  elapsedSec = (elapsedSec + dt) % (periodSeconds * 36);
  drawFrame(elapsedSec);
  rafId = requestAnimationFrame(tick);
}

function syncLoop() {
  if (shouldRunLoop()) {
    if (!rafId) {
      lastNowMs = performance.now();
      rafId = requestAnimationFrame(tick);
    }
    return;
  }
  stopLoop();
  // 减弱动效或暂停时补画一帧静图，保证换主题 / 改比例时画面及时同步。
  if (!useFallback.value && !contextLost && gl && program) {
    drawFrame(isReduced ? staticReducedTime : elapsedSec);
  }
}

function disposeGl(releaseContext: boolean) {
  stopLoop();
  if (!gl) return;
  if (vao) {
    gl.deleteVertexArray(vao);
    vao = null;
  }
  if (program) {
    gl.deleteProgram(program);
    program = null;
  }
  uTimeLoc = null;
  uDensityLoc = null;
  uAspectLoc = null;
  uLightModeLoc = null;
  if (releaseContext) {
    gl.getExtension("WEBGL_lose_context")?.loseContext();
  }
  gl = null;
}

function initWebGl(): boolean {
  const canvas = canvasEl.value;
  if (!canvas) return false;
  const context = canvas.getContext("webgl2", {
    alpha: true,
    premultipliedAlpha: true,
    antialias: false,
    depth: false,
    stencil: false,
    powerPreference: "high-performance",
  });
  if (!context) return false;

  let vs: WebGLShader | null = null;
  let fs: WebGLShader | null = null;
  try {
    vs = compileShader(context, context.VERTEX_SHADER, vsSource);
    fs = compileShader(context, context.FRAGMENT_SHADER, fsSource);
    const prog = context.createProgram();
    if (!prog) throw new Error("Failed to create WebGL program");
    context.attachShader(prog, vs);
    context.attachShader(prog, fs);
    context.linkProgram(prog);
    if (!context.getProgramParameter(prog, context.LINK_STATUS)) {
      const log = context.getProgramInfoLog(prog) || "Program link error";
      context.deleteProgram(prog);
      throw new Error(log);
    }
    context.deleteShader(vs);
    context.deleteShader(fs);
    vs = null;
    fs = null;

    const vertexArray = context.createVertexArray();
    if (!vertexArray) {
      context.deleteProgram(prog);
      return false;
    }

    gl = context;
    program = prog;
    vao = vertexArray;
    uTimeLoc = context.getUniformLocation(prog, "uTime");
    uDensityLoc = context.getUniformLocation(prog, "uDensity");
    uAspectLoc = context.getUniformLocation(prog, "uAspect");
    uLightModeLoc = context.getUniformLocation(prog, "uLightMode");
    syncCanvasSize();
    return true;
  } catch {
    if (vs) context.deleteShader(vs);
    if (fs) context.deleteShader(fs);
    return false;
  }
}

function onContextLost(event: Event) {
  event.preventDefault();
  contextLost = true;
  stopLoop();
}

function onContextRestored() {
  contextLost = false;
  disposeGl(false);
  if (initWebGl()) {
    useFallback.value = false;
    syncLoop();
  } else {
    useFallback.value = true;
  }
}

function onVisibilityChange() {
  syncLoop();
}

function onMotionChange() {
  isReduced = Boolean(motionMedia?.matches);
  if (isReduced) updateDotLoader(staticReducedTime);
  syncLoop();
}

function onRootClassMutation() {
  const prevLight = isLightMode;
  readDocumentFlags();
  if (prevLight !== isLightMode && !useFallback.value && gl && program) {
    drawFrame(isReduced ? staticReducedTime : elapsedSec);
  }
  syncLoop();
}

watch(() => props.active, syncLoop);
watch(resolvedAspect, () => {
  syncCanvasSize();
  if (!useFallback.value && gl && program) {
    drawFrame(isReduced ? staticReducedTime : elapsedSec);
  }
});

onMounted(() => {
  readDocumentFlags();
  if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
    motionMedia = window.matchMedia("(prefers-reduced-motion: reduce)");
    isReduced = motionMedia.matches;
    motionMedia.addEventListener("change", onMotionChange);
  }
  setStatusMask(0);

  if (!initWebGl()) {
    useFallback.value = true;
  } else {
    boundCanvas = canvasEl.value;
    boundCanvas?.addEventListener("webglcontextlost", onContextLost);
    boundCanvas?.addEventListener("webglcontextrestored", onContextRestored);
    drawFrame(isReduced ? staticReducedTime : elapsedSec);
  }

  if (frameEl.value && typeof ResizeObserver === "function") {
    resizeObserver = new ResizeObserver(() => {
      syncCanvasSize();
      if (!useFallback.value && gl && program) {
        drawFrame(isReduced ? staticReducedTime : elapsedSec);
      }
    });
    resizeObserver.observe(frameEl.value);
  }

  if (rootEl.value && typeof IntersectionObserver === "function") {
    intersectionObserver = new IntersectionObserver(entries => {
      isVisible = entries.some(entry => entry.isIntersecting);
      syncLoop();
    });
    intersectionObserver.observe(rootEl.value);
  }

  if (typeof document !== "undefined") {
    document.addEventListener("visibilitychange", onVisibilityChange);
    if (typeof MutationObserver === "function") {
      classObserver = new MutationObserver(onRootClassMutation);
      classObserver.observe(document.documentElement, { attributes: true, attributeFilter: ["class"] });
    }
  }

  syncLoop();
});

onBeforeUnmount(() => {
  cancelStatusWipe();
  resizeObserver?.disconnect();
  intersectionObserver?.disconnect();
  classObserver?.disconnect();
  motionMedia?.removeEventListener("change", onMotionChange);
  if (typeof document !== "undefined") {
    document.removeEventListener("visibilitychange", onVisibilityChange);
  }
  boundCanvas?.removeEventListener("webglcontextlost", onContextLost);
  boundCanvas?.removeEventListener("webglcontextrestored", onContextRestored);
  boundCanvas = undefined;
  disposeGl(true);
});
</script>

<style scoped lang="scss">
.imageGenCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace10);
  width: min(100%, var(--cardMaxWidth, 320px));
  max-width: 100%;
  min-width: 0;
  animation: imageGenReveal var(--uiDurationSlow) var(--uiEaseOutExpo) both;

  .statusRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;
    height: 22px;
    padding-left: 2px;
    color: var(--uiTextSecondary);

    .dotLoader {
      flex: 0 0 20px;
      width: 20px;
      height: 20px;
      display: block;
    }

    .statusTextWrap {
      position: relative;
      flex: 1;
      min-width: 0;
      height: 20px;
      overflow: hidden;
      display: flex;
      align-items: center;
    }

    .statusText {
      display: block;
      max-width: 100%;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      font-weight: 400;
      color: var(--uiTextSecondary);
      will-change: mask-position, -webkit-mask-position;
      -webkit-mask-image: linear-gradient(
        90deg,
        rgba(0, 0, 0, 1) 0%,
        rgba(0, 0, 0, 1) 36%,
        rgba(0, 0, 0, 0) 50%,
        rgba(0, 0, 0, 0) 100%
      );
      mask-image: linear-gradient(
        90deg,
        rgba(0, 0, 0, 1) 0%,
        rgba(0, 0, 0, 1) 36%,
        rgba(0, 0, 0, 0) 50%,
        rgba(0, 0, 0, 0) 100%
      );
      -webkit-mask-size: 280% 100%;
      mask-size: 280% 100%;
      -webkit-mask-repeat: no-repeat;
      mask-repeat: no-repeat;
      -webkit-mask-position: 0% 0%;
      mask-position: 0% 0%;

      &.wipingOut {
        -webkit-mask-image: linear-gradient(
          90deg,
          rgba(0, 0, 0, 0) 0%,
          rgba(0, 0, 0, 0) 36%,
          rgba(0, 0, 0, 1) 50%,
          rgba(0, 0, 0, 1) 100%
        );
        mask-image: linear-gradient(
          90deg,
          rgba(0, 0, 0, 0) 0%,
          rgba(0, 0, 0, 0) 36%,
          rgba(0, 0, 0, 1) 50%,
          rgba(0, 0, 0, 1) 100%
        );
      }
    }
  }

  .cardFrame {
    position: relative;
    width: 100%;

    .cardCanvas {
      display: block;
      width: 100%;
      height: 100%;
    }

    &.fallbackMode {
      overflow: hidden;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);

      .fallbackSurface {
        position: absolute;
        inset: 0;
        background:
          radial-gradient(circle at 1px 1px, color-mix(in srgb, var(--uiTextTertiary) 32%, transparent) 1px, transparent 0) 0 0 / 8px 8px,
          linear-gradient(125deg, transparent 22%, color-mix(in srgb, var(--uiBrand) 18%, transparent) 50%, transparent 78%) 0 0 / 240% 240%;
        animation: imageGenFallbackWave 4.2s ease-in-out infinite;
      }
    }
  }
}

@keyframes imageGenReveal {
  from {
    opacity: 0;
    transform: translateY(6px) scale(0.985);
  }
  to {
    opacity: 1;
    transform: none;
  }
}

@keyframes imageGenFallbackWave {
  0% { background-position: 0 0, 0% 0%; }
  50% { background-position: 0 0, 100% 100%; }
  100% { background-position: 0 0, 0% 0%; }
}

@media (prefers-reduced-motion: reduce) {
  .imageGenCard {
    animation: none;

    .cardFrame.fallbackMode .fallbackSurface {
      animation: none;
    }
  }
}
</style>
