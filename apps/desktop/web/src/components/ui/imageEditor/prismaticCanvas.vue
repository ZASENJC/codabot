<template>
  <div ref="containerRef" class="prismaticCanvas">
    <img
      ref="fallbackImgRef"
      class="prismaticFallbackImg"
      :src="src"
      :alt="alt"
      draggable="false"
      @load="onImgLoad"
      @error="emit('error', $event)" />
    <canvas
      v-if="webglSupported && scanning"
      ref="canvasRef"
      class="prismaticWebgl"
      aria-hidden="true" />
    <div v-if="!webglSupported && scanning" class="prismaticCssWave" aria-hidden="true" />
  </div>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from "vue";

const props = withDefaults(defineProps<{
  src: string;
  alt?: string;
  scanning?: boolean;
}>(), {
  alt: "",
  scanning: false,
});

const emit = defineEmits<{
  load: [image: HTMLImageElement];
  error: [event: Event];
}>();

const containerRef = ref<HTMLElement>();
const fallbackImgRef = ref<HTMLImageElement>();
const canvasRef = ref<HTMLCanvasElement>();
const webglSupported = ref(true);

let gl: WebGLRenderingContext | null = null;
let program: WebGLProgram | null = null;
let texture: WebGLTexture | null = null;
let posBuffer: WebGLBuffer | null = null;
let uAspectLoc: WebGLUniformLocation | null = null;
let uProgressLoc: WebGLUniformLocation | null = null;
let uStrengthLoc: WebGLUniformLocation | null = null;
let rafId = 0;
let scanStartMs = 0;
let texReady = false;
let imgAspect = 0.75;
let resizeObserver: ResizeObserver | undefined;

const reducedMotion = typeof window !== "undefined"
  ? window.matchMedia("(prefers-reduced-motion: reduce)")
  : undefined;

const vertSrc = `
  attribute vec2 aPos;
  varying vec2 vUv;
  void main() {
    vUv = vec2(aPos.x * 0.5 + 0.5, 0.5 - aPos.y * 0.5);
    gl_Position = vec4(aPos, 0.0, 1.0);
  }
`;

const fragSrc = `
  precision highp float;
  varying vec2 vUv;
  uniform sampler2D uTex;
  uniform float uAspect;
  uniform float uWaveProgress;
  uniform float uWaveStrength;

  void main() {
    vec2 uv = vUv;
    vec3 color = texture2D(uTex, uv).rgb;
    if (uWaveStrength > 0.002 && uWaveProgress >= 0.0 && uWaveProgress <= 1.0) {
      float aspectScale = clamp(uAspect, 0.55, 1.5);
      vec2 p = vec2((uv.x - 0.5) * aspectScale, uv.y);
      vec2 center = vec2(0.0, 1.65);
      vec2 delta = p - center;
      float dist = length(delta);
      vec2 dir = delta / max(dist, 0.0001);

      float maxR = length(vec2(0.5 * aspectScale, 1.65)) + 0.16;
      float radius = mix(0.60, maxR, uWaveProgress);
      float sd = dist - radius;

      float wake = smoothstep(-0.135, -0.014, sd) * smoothstep(0.032, -0.002, sd);
      float refractAmp = wake * 0.021 * uWaveStrength;

      vec2 uvDir = vec2(dir.x / max(aspectScale, 0.01), dir.y);
      float ripple = sin(sd * 64.0) * 0.0038 * wake * uWaveStrength;
      vec2 baseShift = uvDir * (refractAmp * 0.42 + ripple);

      vec2 uvR = clamp(uv + baseShift + uvDir * (refractAmp * 1.25), 0.001, 0.999);
      vec2 uvG = clamp(uv + baseShift, 0.001, 0.999);
      vec2 uvB = clamp(uv + baseShift - uvDir * (refractAmp * 1.25), 0.001, 0.999);

      float r = texture2D(uTex, uvR).r;
      float g = texture2D(uTex, uvG).g;
      float b = texture2D(uTex, uvB).b;
      color = vec3(r, g, b);

      float prismPhase = clamp((-sd) / 0.12, 0.0, 1.0);
      vec3 rainbow = vec3(
        0.52 + 0.48 * cos(6.2831 * (prismPhase * 1.15 + 0.00)),
        0.52 + 0.48 * cos(6.2831 * (prismPhase * 1.15 + 0.33)),
        0.52 + 0.48 * cos(6.2831 * (prismPhase * 1.15 + 0.67))
      );
      float prismBand = exp(-pow((sd + 0.026) / 0.032, 2.0)) * uWaveStrength;
      float lumLocal = dot(color, vec3(0.3, 0.59, 0.11));
      color += rainbow * prismBand * (0.12 + 0.36 * lumLocal);

      float coreLine = exp(-pow(sd / 0.0072, 2.0)) * uWaveStrength;
      float softGlow = exp(-pow(sd / 0.026, 2.0)) * uWaveStrength;
      vec3 arcColor = mix(vec3(0.76, 0.93, 1.0), vec3(1.0, 1.0, 1.0), coreLine);
      color += arcColor * (coreLine * 0.98 + softGlow * 0.26);

      float leadHalo = exp(-pow((sd - 0.012) / 0.016, 2.0)) * uWaveStrength;
      color += vec3(0.86, 0.96, 1.0) * leadHalo * 0.12;
    }
    gl_FragColor = vec4(clamp(color, 0.0, 1.0), 1.0);
  }
`;

function disposeGl() {
  stopLoop();
  if (gl) {
    if (texture) gl.deleteTexture(texture);
    if (posBuffer) gl.deleteBuffer(posBuffer);
    if (program) gl.deleteProgram(program);
  }
  gl = null;
  program = null;
  texture = null;
  posBuffer = null;
  texReady = false;
}

function initGl(): boolean {
  const canvas = canvasRef.value;
  if (!canvas) return false;
  if (gl && program) return true;
  const ctx = canvas.getContext("webgl", {
    alpha: true,
    antialias: true,
    premultipliedAlpha: false,
    preserveDrawingBuffer: true,
  });
  if (!ctx) {
    webglSupported.value = false;
    return false;
  }
  const compile = (type: number, source: string) => {
    const shader = ctx.createShader(type);
    if (!shader) return null;
    ctx.shaderSource(shader, source);
    ctx.compileShader(shader);
    if (!ctx.getShaderParameter(shader, ctx.COMPILE_STATUS)) {
      ctx.deleteShader(shader);
      return null;
    }
    return shader;
  };
  const vs = compile(ctx.VERTEX_SHADER, vertSrc);
  const fs = compile(ctx.FRAGMENT_SHADER, fragSrc);
  const prog = ctx.createProgram();
  if (!vs || !fs || !prog) {
    webglSupported.value = false;
    return false;
  }
  ctx.attachShader(prog, vs);
  ctx.attachShader(prog, fs);
  ctx.linkProgram(prog);
  ctx.deleteShader(vs);
  ctx.deleteShader(fs);
  if (!ctx.getProgramParameter(prog, ctx.LINK_STATUS)) {
    ctx.deleteProgram(prog);
    webglSupported.value = false;
    return false;
  }
  ctx.useProgram(prog);
  const buffer = ctx.createBuffer();
  ctx.bindBuffer(ctx.ARRAY_BUFFER, buffer);
  ctx.bufferData(ctx.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), ctx.STATIC_DRAW);
  const aPos = ctx.getAttribLocation(prog, "aPos");
  ctx.enableVertexAttribArray(aPos);
  ctx.vertexAttribPointer(aPos, 2, ctx.FLOAT, false, 0, 0);

  gl = ctx;
  program = prog;
  posBuffer = buffer;
  uAspectLoc = ctx.getUniformLocation(prog, "uAspect");
  uProgressLoc = ctx.getUniformLocation(prog, "uWaveProgress");
  uStrengthLoc = ctx.getUniformLocation(prog, "uWaveStrength");
  syncSize();
  return true;
}

function uploadTexture(image: HTMLImageElement) {
  if (!gl || !image.complete || !image.naturalWidth) return;
  try {
    if (!texture) texture = gl.createTexture();
    if (!texture) return;
    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, image);
    imgAspect = image.naturalWidth / Math.max(1, image.naturalHeight);
    texReady = true;
  } catch {
    // 跨域图片无法读取像素时回退 CSS 波纹层
    texReady = false;
    webglSupported.value = false;
  }
}

function syncSize() {
  const container = containerRef.value;
  const canvas = canvasRef.value;
  if (!container || !canvas || !gl) return;
  const dpr = Math.min(window.devicePixelRatio || 1, 2);
  const w = Math.max(1, Math.round((container.offsetWidth || 596) * dpr));
  const h = Math.max(1, Math.round((container.offsetHeight || 795) * dpr));
  if (canvas.width !== w || canvas.height !== h) {
    canvas.width = w;
    canvas.height = h;
    gl.viewport(0, 0, w, h);
  }
}

function drawFrame(progress: number, strength: number) {
  if (!gl || !program || !texReady) return;
  syncSize();
  gl.useProgram(program);
  gl.uniform1f(uAspectLoc, imgAspect);
  gl.uniform1f(uProgressLoc, progress);
  gl.uniform1f(uStrengthLoc, strength);
  gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
}

function stopLoop() {
  if (rafId) {
    cancelAnimationFrame(rafId);
    rafId = 0;
  }
}

function tick(now: number) {
  if (!props.scanning) {
    stopLoop();
    return;
  }
  rafId = requestAnimationFrame(tick);
  if (document.hidden) return;
  const elapsed = (now - scanStartMs) / 1000;
  const cycle = 2.4;
  const sweepDur = 1.45;
  const t = elapsed % cycle;
  if (t < sweepDur) {
    const raw = t / sweepDur;
    const progress = raw * raw * (3 - 2 * raw);
    const strength = Math.min(1, raw / 0.14) * Math.min(1, (1 - raw) / 0.18);
    drawFrame(progress, strength);
  } else {
    drawFrame(-1, 0);
  }
}

function startScanning() {
  if (!props.scanning || !webglSupported.value) return;
  if (!initGl()) return;
  if (fallbackImgRef.value?.complete && fallbackImgRef.value.naturalWidth) {
    uploadTexture(fallbackImgRef.value);
  }
  if (!texReady) return;
  if (reducedMotion?.matches) {
    drawFrame(0.42, 0.85);
    return;
  }
  scanStartMs = performance.now() - 120;
  stopLoop();
  rafId = requestAnimationFrame(tick);
}

function onImgLoad(event: Event) {
  const image = event.currentTarget as HTMLImageElement;
  if (image.naturalWidth && image.naturalHeight) {
    imgAspect = image.naturalWidth / image.naturalHeight;
  }
  emit("load", image);
  if (props.scanning) startScanning();
}

watch(() => props.scanning, active => {
  if (active) {
    requestAnimationFrame(() => startScanning());
  } else {
    disposeGl();
  }
});

watch(() => props.src, () => {
  texReady = false;
  if (props.scanning && fallbackImgRef.value?.complete && fallbackImgRef.value.naturalWidth) {
    uploadTexture(fallbackImgRef.value);
  }
});

onMounted(() => {
  if (containerRef.value && typeof ResizeObserver !== "undefined") {
    resizeObserver = new ResizeObserver(() => syncSize());
    resizeObserver.observe(containerRef.value);
  }
  if (props.scanning) startScanning();
});

onBeforeUnmount(() => {
  resizeObserver?.disconnect();
  disposeGl();
});

defineExpose({
  getImageElement: () => fallbackImgRef.value,
});
</script>

<style scoped lang="scss">
.prismaticCanvas {
  position: relative;
  width: 100%;
  height: 100%;
  overflow: hidden;
  background: #141214;

  .prismaticFallbackImg,
  .prismaticWebgl {
    position: absolute;
    inset: 0;
    display: block;
    width: 100%;
    height: 100%;
    object-fit: contain;
    user-select: none;
    pointer-events: none;
  }

  .prismaticWebgl {
    z-index: 2;
  }

  .prismaticCssWave {
    position: absolute;
    inset: -20%;
    z-index: 2;
    pointer-events: none;
    background: linear-gradient(
      to top,
      transparent 32%,
      rgba(134, 197, 250, 0.28) 46%,
      rgba(255, 255, 255, 0.85) 50%,
      rgba(196, 165, 255, 0.25) 54%,
      transparent 68%
    );
    animation: prismaticFallbackSweep 2.4s var(--uiEaseInOut) infinite;
  }
}

@keyframes prismaticFallbackSweep {
  0% { transform: translateY(65%); opacity: 0; }
  12% { opacity: 1; }
  56% { transform: translateY(-65%); opacity: 1; }
  66%, 100% { transform: translateY(-65%); opacity: 0; }
}

@media (prefers-reduced-motion: reduce) {
  .prismaticCanvas .prismaticCssWave {
    animation: none;
    transform: translateY(0);
    opacity: 0.45;
  }
}
</style>
