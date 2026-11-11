<template>
  <section
    class="mobileAbout"
    :class="{ isGlitching: glitching }"
    aria-label="关于 Coda"
    @pointerdown="pressStart"
    @pointermove="pressMove"
    @click.capture="swallowClick">
    <!-- 字符画、标题与标语作为一组，在页眉与页脚之间居中。 -->
    <div class="aboutStage">
      <canvas ref="art" class="aboutArt" aria-hidden="true" />
      <header class="aboutHero">
        <h2 class="aboutTitle"><span class="srText">{{ texts.title }}</span><span aria-hidden="true">{{ shown.title }}</span></h2>
        <p class="aboutLine"><span class="srText">{{ texts.line }}。</span><span aria-hidden="true">{{ shown.line }}<em>。</em></span></p>
      </header>
    </div>
    <footer class="aboutFooter">
      <p class="aboutVersion"><span class="srText">{{ texts.version }}</span><span aria-hidden="true">{{ shown.version }}</span></p>
      <p class="aboutContact">
        <a :href="qqLink" target="_blank" rel="noopener noreferrer"><span class="srText">{{ texts.qq }}</span><span aria-hidden="true">{{ shown.qq }}</span></a>
        <span class="aboutDot" aria-hidden="true">·</span>
        <el-popover trigger="click" placement="top" title="QQ 扫码加入交流群" :width="240">
          <template #reference><button type="button" class="aboutQrButton">二维码</button></template>
          <img class="aboutQr" :src="qqCommunityQr" width="597" height="685" alt="Coda Bot QQ 交流群二维码，群号 1131025199" />
        </el-popover>
      </p>
      <p class="aboutContact">
        <a :href="siteLink" target="_blank" rel="noopener noreferrer"><span class="srText">官网 {{ texts.site }}</span><span aria-hidden="true">{{ shown.site }}</span></a>
      </p>
    </footer>
  </section>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import qqCommunityQr from "@/assets/qqCommunity.png";
import { haptic } from "@/lib/haptics";
import { getVersionStageLabel } from "@/lib/versionStage";
import { darkTheme } from "@/stores/settings";

// 手机「关于 Coda」：官网首屏同款的 Coda 线稿字符画（沿用 apps/site 的 glyphTide figure 采样规则；手机不挂 WebGL 潮汐，用 2D 画布静态绘制），
// 下面是名字与标语，页脚是版本与联系方式。按住页面时字符画与文字持续乱码，松开后逐字归位；减弱动效时不播放。
const version = String(import.meta.env.appVersion ?? "");
const qqLink = "https://qm.qq.com/q/HK5GbsHDaK";
const siteLink = "https://codabot.app";
const texts = {
  title: "Coda Bot",
  line: "和它说，或者自己来",
  version: `v${version} · ${getVersionStageLabel(version)}`,
  qq: "QQ 交流群 1131025199",
  site: "codabot.app",
};
type TextKey = keyof typeof texts;
const textKeys = Object.keys(texts) as TextKey[];
const shown = reactive({ ...texts });
const glitching = ref(false);
const art = ref<HTMLCanvasElement>();

// 与官网同一套规则（行高两倍、线条按浓淡从 figureRamp 取字符）；手机画幅小，格宽从官网的 6.5px 缩到 5px 才留得住五官，
// 字号 8px 让字符铺满格子，线条才连得起来。乱码时混入经典的“锟斤拷”“烫”“屯”。
const cellWidth = 5;
const cellHeight = 10;
const fontSize = 8;
const ramp = [...".:-=+*#%@"];
const artNoise = [..."#%@*+=-:.<>/\\|░▒▓"];
const textNoise = [..."锟斤拷烫屯▓▒░#%@*+=<>/\\"];
const pick = (chars: string[]) => chars[Math.floor(Math.random() * chars.length)]!;
const easeOut = (progress: number) => 1 - (1 - progress) ** 3;
const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)");

type Cell = { x: number; y: number; cover: number };
let cells: Cell[] = [];
let figure: HTMLImageElement | undefined;
let resizeObserver: ResizeObserver | undefined;

// 把线稿按格重采样（每格 4×4 取平均），只留深色线条的覆盖率；剖影的白底与线稿外不画。
function sample() {
  const canvas = art.value;
  if (!canvas || !figure) return;
  const cols = Math.floor(canvas.clientWidth / cellWidth);
  const rows = Math.floor(canvas.clientHeight / cellHeight);
  if (cols < 8 || rows < 8) { cells = []; return; }
  const left = (canvas.clientWidth - cols * cellWidth) / 2;
  const top = (canvas.clientHeight - rows * cellHeight) / 2;
  const scale = 4;
  const source = document.createElement("canvas");
  source.width = cols * scale;
  source.height = rows * scale;
  const context = source.getContext("2d", { willReadFrequently: true });
  if (!context) return;
  context.imageSmoothingQuality = "high";
  context.drawImage(figure, 0, 0, source.width, source.height);
  const pixels = context.getImageData(0, 0, source.width, source.height).data;
  const next: Cell[] = [];
  for (let row = 0; row < rows; row++) {
    for (let col = 0; col < cols; col++) {
      let line = 0;
      for (let sy = 0; sy < scale; sy++) {
        for (let sx = 0; sx < scale; sx++) {
          const index = ((row * scale + sy) * source.width + col * scale + sx) * 4;
          const alpha = pixels[index + 3]! / 255;
          const luminance = (0.2126 * pixels[index]! + 0.7152 * pixels[index + 1]! + 0.0722 * pixels[index + 2]!) / 255;
          line += alpha * (1 - luminance);
        }
      }
      const cover = Math.min(1, Math.max(0, (line / (scale * scale) - 0.06) / 0.5));
      if (cover >= 0.08) next.push({ x: left + (col + 0.5) * cellWidth, y: top + (row + 0.5) * cellHeight, cover });
    }
  }
  cells = next;
}

// settle 为 1 时是静止的字符画；小于 1 时按比例把字符换成乱码，并让几条横带错位，模拟信号干扰。
function draw(settle = 1) {
  const canvas = art.value;
  if (!canvas) return;
  const ratio = Math.min(window.devicePixelRatio || 1, 2);
  const width = canvas.clientWidth;
  const height = canvas.clientHeight;
  if (canvas.width !== Math.round(width * ratio) || canvas.height !== Math.round(height * ratio)) {
    canvas.width = Math.round(width * ratio);
    canvas.height = Math.round(height * ratio);
  }
  const context = canvas.getContext("2d");
  if (!context) return;
  const style = getComputedStyle(canvas);
  const brand = style.getPropertyValue("--uiBrand").trim();
  context.setTransform(ratio, 0, 0, ratio, 0, 0);
  context.clearRect(0, 0, width, height);
  context.font = `${fontSize}px ${style.fontFamily}`;
  context.textAlign = "center";
  context.textBaseline = "middle";
  const noise = 1 - settle;
  const bands = noise > 0 ? Array.from({ length: 3 }, () => ({ y: Math.random() * height, span: 12 + Math.random() * 40, shift: (Math.random() - 0.5) * 24 * noise })) : [];
  for (const cell of cells) {
    const scrambled = noise > 0 && Math.random() < noise * 0.85;
    const band = bands.find(item => Math.abs(cell.y - item.y) < item.span / 2);
    context.globalAlpha = 0.16 + cell.cover * 0.5;
    context.fillStyle = scrambled && brand && Math.random() < 0.18 ? brand : style.color;
    const char = scrambled ? pick(artNoise) : ramp[Math.min(ramp.length - 1, Math.floor(cell.cover * ramp.length))]!;
    context.fillText(char, cell.x + (band?.shift ?? 0), cell.y);
  }
  context.globalAlpha = 1;
}

function redraw() {
  sample();
  draw();
}

// 文字乱码：settled 是从左到右已归位的比例，0 为全乱。
function garble(source: string, settled: number) {
  const chars = [...source];
  const count = Math.floor(chars.length * settled);
  return chars.map((char, index) => char === " " || index < count ? char : pick(textNoise)).join("");
}
function scramble(settled: number) {
  for (const key of textKeys) shown[key] = settled >= 1 ? texts[key] : garble(texts[key], settled);
  draw(settled);
}

// 按住期间一直乱码（约每 60ms 换一次字，看得清）；松开后 640ms 内按缓出曲线逐字归位。
let glitchFrame = 0;
let holding = false;
function startGlitch() {
  holding = true;
  if (reducedMotion.matches) return;
  cancelAnimationFrame(glitchFrame);
  glitching.value = true;
  let last = -Infinity;
  const loop = (now: number) => {
    if (now - last >= 60) { last = now; scramble(0); }
    glitchFrame = requestAnimationFrame(loop);
  };
  glitchFrame = requestAnimationFrame(loop);
}
function settleGlitch() {
  cancelAnimationFrame(glitchFrame);
  if (!glitching.value) return;
  const start = performance.now();
  let last = -Infinity;
  const step = (now: number) => {
    const progress = Math.min(1, (now - start) / 640);
    if (now - last >= 60 || progress >= 1) { last = now; scramble(easeOut(progress)); }
    if (progress < 1) glitchFrame = requestAnimationFrame(step);
    else glitching.value = false;
  };
  glitchFrame = requestAnimationFrame(step);
}

// 长按：按住 480ms 且没有明显移动才开始；在窗口上监听松开，手指移到页面外松开也能结束。
// 触发后吞掉这次松手可能带出的点击，避免误开链接。
let pressTimer: ReturnType<typeof setTimeout> | undefined;
let pressOrigin = { x: 0, y: 0 };
let swallowNext = false;
function pressStart(event: PointerEvent) {
  if (!event.isPrimary) return;
  release();
  swallowNext = false;
  pressOrigin = { x: event.clientX, y: event.clientY };
  window.addEventListener("pointerup", release);
  window.addEventListener("pointercancel", release);
  pressTimer = setTimeout(() => {
    pressTimer = undefined;
    swallowNext = true;
    haptic("long");
    startGlitch();
  }, 480);
}
function pressMove(event: PointerEvent) {
  if (pressTimer && Math.hypot(event.clientX - pressOrigin.x, event.clientY - pressOrigin.y) > 10) release();
}
function release() {
  window.removeEventListener("pointerup", release);
  window.removeEventListener("pointercancel", release);
  clearTimeout(pressTimer);
  pressTimer = undefined;
  if (!holding) return;
  holding = false;
  settleGlitch();
}
function swallowClick(event: MouseEvent) {
  if (!swallowNext) return;
  swallowNext = false;
  event.preventDefault();
  event.stopPropagation();
}
// 按住时切到后台收不到松开事件，回来时不能还在乱码。
function onVisibility() {
  if (document.hidden) release();
}

onMounted(async () => {
  document.addEventListener("visibilitychange", onVisibility);
  const image = new Image();
  image.src = `${import.meta.env.BASE_URL}logoMark.svg`;
  try { await image.decode(); }
  catch { return; }
  if (!art.value) return;
  figure = image;
  redraw();
  resizeObserver = new ResizeObserver(redraw);
  resizeObserver.observe(art.value);
});
// 深浅色切换后按新的文字色重画。
watch(darkTheme, () => requestAnimationFrame(() => draw()));
onBeforeUnmount(() => {
  release();
  cancelAnimationFrame(glitchFrame);
  resizeObserver?.disconnect();
  document.removeEventListener("visibilitychange", onVisibility);
});
</script>

<style scoped lang="scss">
// 关于页用系统衬线字体，显得文艺安静；设备没有中文衬线字体时中文退回系统黑体（规范 D10：不打包 Web 字体）。
$serif: "Noto Serif SC", "Noto Serif CJK SC", "Source Han Serif SC", "Songti SC", "STSong", "Noto Serif", Georgia, serif;

.mobileAbout {
  display: flex;
  flex-direction: column;
  align-items: center;
  box-sizing: border-box;
  min-height: 100%;
  padding: var(--uiSpace24) var(--uiSpace24) max(var(--uiSpace24), env(safe-area-inset-bottom));
  overflow: hidden;
  font-family: $serif;
  text-align: center;
  -webkit-touch-callout: none;
  -webkit-user-select: none;
  user-select: none;

  .srText {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  .aboutStage {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace24);
    width: 100%;
  }

  // 线稿约为正方形；宽度同时受页面宽与可见高度约束，给标题与页脚留出位置。
  .aboutArt {
    display: block;
    width: min(100%, calc(var(--appHeight, 100vh) * 0.42));
    aspect-ratio: 1169 / 1161;
    color: var(--uiTextPrimary);
    font-family: var(--uiFontMono);
    pointer-events: none;
  }

  .aboutHero {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--uiSpace12);
  }

  .aboutTitle {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: calc(var(--uiFontDisplay) * 1.25);
    font-weight: 400;
    line-height: var(--uiLineDisplay);
    letter-spacing: 0.08em;
    white-space: nowrap;
    transition: text-shadow var(--uiDurationFast) var(--uiEaseStandard);
  }

  .aboutLine {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBody);
    line-height: var(--uiLineBody);
    letter-spacing: 0.32em;
    white-space: nowrap;

    em { color: var(--uiBrand); font-style: normal; }
  }

  .aboutFooter {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--uiSpace4);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    letter-spacing: 0.06em;

    &::before {
      content: "";
      width: 24px;
      height: 1px;
      margin-bottom: var(--uiSpace12);
      background: var(--uiBorderSubtle);
    }

    p { margin: 0; white-space: nowrap; }
  }

  .aboutVersion { font-variant-numeric: tabular-nums; }

  .aboutContact {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);

    a, .aboutQrButton {
      display: inline-flex;
      align-items: center;
      min-height: 32px;
      padding: 0 var(--uiSpace4);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextSecondary);
      font: inherit;
      text-decoration: none;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
      &:active { background: var(--uiFillSubtle); }
    }
  }

  // 乱码时标题带一点品牌红与信息蓝的错位描边，像信号串扰。
  &.isGlitching .aboutTitle { text-shadow: -1px 0 var(--uiBrand), 1px 0 var(--uiInfoIcon); }
}

.aboutQr { display: block; width: 100%; height: auto; }
</style>
